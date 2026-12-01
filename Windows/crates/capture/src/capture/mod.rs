//! DXGI Desktop Duplication → per-output frozen GPU textures (fresh each session).

use windows::core::Interface;
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput, IDXGIOutput1,
    IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT,
    DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTPUT_DESC,
};

use crate::coordinate::{enumerate_monitors, MonitorGeom};
use crate::snapshot::{SnapshotMeta, SnapshotSource};
use crate::timing::{qpc, qpc_freq, qpc_ms};

#[derive(Clone)]
pub struct FrozenOutput {
    pub index: usize,
    pub name: String,
    pub desktop: windows::Win32::Foundation::RECT,
    pub width: u32,
    pub height: u32,
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub texture: ID3D11Texture2D,
    pub acquired_qpc: i64,
    pub desktop_present_qpc: i64,
    pub protected_content_masked: bool,
    pub rotation: DXGI_MODE_ROTATION,
}

pub struct DxgiCapture {
    factory: Option<IDXGIFactory1>,
    /// Warm device cache indexed by adapter index (lifecycle I2/I3).
    devices: Vec<Option<(ID3D11Device, ID3D11DeviceContext)>>,
    pub last_meta: Vec<SnapshotMeta>,
    /// Wall time of the most recent freeze, including monitor enumeration.
    pub last_freeze_ms: f64,
}

impl Default for DxgiCapture {
    fn default() -> Self {
        Self {
            factory: None,
            devices: Vec::new(),
            last_meta: Vec::new(),
            last_freeze_ms: 0.0,
        }
    }
}

impl DxgiCapture {
    pub fn ensure_factory(&mut self) -> Result<(), String> {
        if self.factory.is_none() {
            let f: IDXGIFactory1 =
                unsafe { CreateDXGIFactory1().map_err(|e| format!("CreateDXGIFactory1: {e}"))? };
            self.factory = Some(f);
        }
        Ok(())
    }

    pub fn drop_devices(&mut self) {
        self.devices.clear();
        self.factory = None;
        crate::overlay::reset_device_cache();
    }

    /// Fresh freeze for overlay — NEVER returns PoC-03.1 CPU static-cache.
    pub fn freeze_all_fresh(&mut self) -> Result<Vec<FrozenOutput>, String> {
        self.fresh_with_recovery(false)
    }

    // Benchmark one captured output without changing the desktop topology.
    pub fn freeze_primary_fresh(&mut self) -> Result<Vec<FrozenOutput>, String> {
        self.fresh_with_recovery(true)
    }

    /// Release deferred GPU work so per-capture textures are freed even when the
    /// device itself stays warm for the next hotkey.
    pub fn flush(&self) {
        for pair in self.devices.iter().flatten() {
            let (device, context) = pair;
            unsafe {
                context.ClearState();
                context.Flush();
            }
            // Tell the driver the app is idle so per-device caches (often 4K
            // sized) are released while the device itself stays warm.
            if let Ok(dxgi) = device.cast::<windows::Win32::Graphics::Dxgi::IDXGIDevice>() {
                if let Ok(trim) =
                    dxgi.cast::<windows::Win32::Graphics::Dxgi::IDXGIDevice3>()
                {
                    unsafe { trim.Trim() };
                }
            }
        }
        // Direct2D caches allocations inside its device; dropping the cached
        // device after each session returns those chunks to the heap while the
        // (much more expensive) factories and D3D device stay warm.
        crate::overlay::reset_device_cache();
    }

    /// Whether a device is currently resident.
    pub fn is_warm(&self) -> bool {
        self.devices.iter().any(Option::is_some)
    }

    /// Create the DXGI factory and the first output-bearing adapter's device
    /// before the first hotkey, so a cold process does not pay that inside the
    /// capture. Adapters without outputs are skipped: creating their device was
    /// costing ~100 ms on every capture after an idle drop.
    pub fn prewarm(&mut self) {
        if self.ensure_factory().is_err() || self.is_warm() {
            return;
        }
        let Some(factory) = self.factory.as_ref() else {
            return;
        };
        for index in 0..8u32 {
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
                return;
            };
            if unsafe { adapter.EnumOutputs(0) }.is_err() {
                continue;
            }
            if let Ok(pair) = create_device(&adapter) {
                let slot = index as usize;
                if self.devices.len() <= slot {
                    self.devices.resize_with(slot + 1, || None);
                }
                self.devices[slot] = Some(pair);
            }
            return;
        }
    }

    /// A driver reset / sleep cycle invalidates the cached device; rebuild once
    /// instead of failing the first capture after a long idle.
    fn fresh_with_recovery(&mut self, primary_only: bool) -> Result<Vec<FrozenOutput>, String> {
        match self.freeze_fresh(primary_only) {
            Err(error) if device_lost(&error) => {
                self.drop_devices();
                self.prewarm();
                self.freeze_fresh(primary_only)
            }
            result => result,
        }
    }

    fn freeze_fresh(&mut self, primary_only: bool) -> Result<Vec<FrozenOutput>, String> {
        let freeze_start = qpc();
        self.ensure_factory()?;
        let factory = self.factory.as_ref().unwrap();
        let mons = enumerate_monitors();
        let prep_ms = qpc_ms(freeze_start, qpc(), qpc_freq());
        self.last_meta.clear();

        let mut outputs = Vec::new();
        let mut adapter_idx = 0u32;
        let mut out_index = 0usize;

        loop {
            let adapter: IDXGIAdapter1 = match unsafe { factory.EnumAdapters1(adapter_idx) } {
                Ok(a) => a,
                Err(_) => break,
            };
            adapter_idx += 1;

            // Create the device only when this adapter actually has a captured
            // output; otherwise an idle iGPU costs a full device creation.
            let mut adapter_device: Option<(ID3D11Device, ID3D11DeviceContext)> = None;
            let mut output_idx = 0u32;
            loop {
                let output: IDXGIOutput = match unsafe { adapter.EnumOutputs(output_idx) } {
                    Ok(o) => o,
                    Err(_) => break,
                };
                output_idx += 1;
                let output1: IDXGIOutput1 = output.cast().map_err(|e| e.to_string())?;
                let desc = unsafe { output1.GetDesc().map_err(|e| e.to_string())? };
                if primary_only
                    && !mons
                        .iter()
                        .any(|mon| mon.is_primary && mon.hmonitor == desc.Monitor)
                {
                    continue;
                }
                if adapter_device.is_none() {
                    let slot = adapter_idx as usize - 1;
                    if self.devices.len() <= slot {
                        self.devices.resize_with(slot + 1, || None);
                    }
                    let pair = match &self.devices[slot] {
                        Some(existing) => (existing.0.clone(), existing.1.clone()),
                        None => {
                            let pair = create_device(&adapter)?;
                            self.devices[slot] = Some(pair.clone());
                            pair
                        }
                    };
                    adapter_device = Some(pair);
                }
                let (device, context) = adapter_device.as_ref().expect("adapter device");
                let mut meta = SnapshotMeta::begin_request();
                let freq = qpc_freq();

                let dup_start = qpc();
                let duplication = unsafe {
                    output1
                        .DuplicateOutput(device)
                        .map_err(|e| format!("DuplicateOutput: {e}"))?
                };
                let dup_ms = qpc_ms(dup_start, qpc(), freq);

                let acquire_start = qpc();
                let mut first = acquire_freeze(&duplication, device, context, 0);
                if matches!(&first, Err(error) if error.contains("WAIT_TIMEOUT")) {
                    // Fresh duplication on a static desktop: force one composition
                    // and give the compositor a moment to deliver a real frame.
                    let _nudge = nudge_desktop();
                    first = acquire_freeze(&duplication, device, context, 120)
                        .or_else(|_| acquire_freeze(&duplication, device, context, 400));
                }
                let (tex, acq_qpc, copy_qpc, frame_info) = match first {
                    Ok(v) => v,
                    Err(e) if e.contains("ACCESS_LOST") => {
                        meta.source = SnapshotSource::RecoveredAcquire;
                        let duplication = unsafe {
                            output1
                                .DuplicateOutput(device)
                                .map_err(|e| format!("re-dup: {e}"))?
                        };
                        let _nudge = nudge_desktop();
                        acquire_freeze(&duplication, device, context, 400)?
                    }
                    Err(e) => return Err(e),
                };
                let acquire_ms = qpc_ms(acquire_start, qpc(), freq);

                // Frame already released inside acquire_freeze; drop session.
                drop(duplication);

                let dup_desc_w = {
                    // Use desktop coords size
                    let w = (desc.DesktopCoordinates.right - desc.DesktopCoordinates.left) as u32;
                    let h = (desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top) as u32;
                    (w, h)
                };

                meta.frame_acquired_qpc = acq_qpc;
                meta.copied_to_freeze_qpc = copy_qpc;
                meta.source = SnapshotSource::FreshAcquire;
                meta.notes = format!(
                    "output={out_index} prep_ms={prep_ms:.1} dup_ms={dup_ms:.1} acq_ms={acquire_ms:.1}"
                );
                meta.age_at_request_ms = qpc_ms(meta.request_qpc, acq_qpc, freq);
                self.last_meta.push(meta);

                let name = String::from_utf16_lossy(
                    &desc
                        .DeviceName
                        .iter()
                        .copied()
                        .take_while(|&c| c != 0)
                        .collect::<Vec<_>>(),
                );

                // Align index with Win32 monitor enum by origin.
                let aligned = mons.iter().find(|m| {
                    m.rect.left == desc.DesktopCoordinates.left
                        && m.rect.top == desc.DesktopCoordinates.top
                });

                outputs.push(FrozenOutput {
                    index: out_index,
                    name,
                    desktop: desc.DesktopCoordinates,
                    width: dup_desc_w.0,
                    height: dup_desc_w.1,
                    device: device.clone(),
                    context: context.clone(),
                    texture: tex,
                    acquired_qpc: acq_qpc,
                    desktop_present_qpc: frame_info.LastPresentTime,
                    protected_content_masked: frame_info.ProtectedContentMaskedOut.as_bool(),
                    rotation: DXGI_MODE_ROTATION(0),
                });
                let _ = aligned;
                out_index += 1;
            }
        }

        if outputs.is_empty() {
            return Err("no DXGI outputs".into());
        }

        // Sort primary-first like monitors.
        outputs.sort_by(|a, b| {
            let ap = mons.iter().any(|m| {
                m.is_primary && m.rect.left == a.desktop.left && m.rect.top == a.desktop.top
            });
            let bp = mons.iter().any(|m| {
                m.is_primary && m.rect.left == b.desktop.left && m.rect.top == b.desktop.top
            });
            match (ap, bp) {
                (true, false) => std::cmp::Ordering::Less,
                (false, true) => std::cmp::Ordering::Greater,
                _ => (a.desktop.left, a.desktop.top).cmp(&(b.desktop.left, b.desktop.top)),
            }
        });
        for (i, o) in outputs.iter_mut().enumerate() {
            o.index = i;
        }
        self.last_freeze_ms = qpc_ms(freeze_start, qpc(), qpc_freq());
        Ok(outputs)
    }
}

fn device_lost(error: &str) -> bool {
    error.contains("DEVICE_REMOVED")
        || error.contains("DEVICE_RESET")
        || error.contains("0x887A0005")
        || error.contains("0x887A0006")
}

fn create_device(adapter: &IDXGIAdapter1) -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    let mut device = None;
    let mut context = None;
    let mut level = D3D_FEATURE_LEVEL_11_0;
    unsafe {
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            Some(&mut level),
            Some(&mut context),
        )
        .map_err(|e| format!("D3D11CreateDevice: {e}"))?;
    }
    Ok((device.ok_or("null device")?, context.ok_or("null context")?))
}

fn create_freeze_tex(device: &ID3D11Device, w: u32, h: u32) -> Result<ID3D11Texture2D, String> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut tex = None;
    unsafe {
        device
            .CreateTexture2D(&desc, None, Some(&mut tex))
            .map_err(|e| format!("CreateTexture2D freeze: {e}"))?;
    }
    tex.ok_or_else(|| "null freeze tex".into())
}

fn acquire_freeze(
    dup: &IDXGIOutputDuplication,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    timeout_ms: u32,
) -> Result<(ID3D11Texture2D, i64, i64, DXGI_OUTDUPL_FRAME_INFO), String> {
    let mut timeout = timeout_ms;
    // A mouse-only update carries no desktop image (`AccumulatedFrames == 0`);
    // copying it yields a black texture and an expensive GDI fallback later.
    // Nudge the compositor and take the next frame instead. The guard stays
    // alive across the retry so the composed frame actually contains content.
    let mut _nudge: Option<Nudge> = None;
    for attempt in 0..3u32 {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        let hr = unsafe { dup.AcquireNextFrame(timeout, &mut info, &mut resource) };
        if let Err(e) = hr {
            let code = e.code().0;
            if code == DXGI_ERROR_WAIT_TIMEOUT.0 {
                return Err("WAIT_TIMEOUT".into());
            }
            if code == DXGI_ERROR_ACCESS_LOST.0 {
                return Err("ACCESS_LOST".into());
            }
            return Err(format!("AcquireNextFrame: {e}"));
        }
        if info.AccumulatedFrames == 0 && attempt < 2 {
            unsafe {
                let _ = dup.ReleaseFrame();
            }
            _nudge = Some(nudge_desktop());
            timeout = 120;
            continue;
        }
        let acq_qpc = qpc();
        let resource = resource.ok_or("null resource")?;
        let src: ID3D11Texture2D = resource.cast().map_err(|e| e.to_string())?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { src.GetDesc(&mut desc) };
        let freeze = create_freeze_tex(device, desc.Width, desc.Height)?;
        let t_copy = qpc();
        unsafe {
            context.CopyResource(&freeze, &src);
            // Submit the copy. Flush is not a completion fence; staging Map synchronizes reads.
            context.Flush();
            dup.ReleaseFrame()
                .map_err(|e| format!("ReleaseFrame: {e}"))?;
        }
        let copy_qpc = qpc();
        return Ok((freeze, acq_qpc, copy_qpc, info));
    }
    Err("no desktop frame with content".into())
}

/// Keeps the transparent nudge window alive until the frame is acquired.
struct Nudge(HWND);

impl Drop for Nudge {
    fn drop(&mut self) {
        if self.0.0.is_null() {
            return;
        }
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, ShowWindow, SW_HIDE};
            let _ = ShowWindow(self.0, SW_HIDE);
            let _ = DestroyWindow(self.0);
        }
    }
}

fn nudge_desktop() -> Nudge {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::Graphics::Dwm::DwmFlush;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, SetLayeredWindowAttributes, ShowWindow, LWA_ALPHA, SW_SHOWNOACTIVATE,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };
    unsafe {
        let hmod = GetModuleHandleW(None).ok();
        // A zero-alpha 1×1 topmost window changes the composition without
        // altering any visible pixel, so DXGI delivers a real frame instead of
        // a mouse-only one. One flush is enough; the guard hides it after use.
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            windows::core::w!("STATIC"),
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            hmod.map(|h| h.into()),
            None,
        ) else {
            return Nudge(HWND::default());
        };
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = DwmFlush();
        Nudge(hwnd)
    }
}

pub fn max_snapshot_skew_ms(outputs: &[FrozenOutput]) -> f64 {
    if outputs.len() < 2 {
        return 0.0;
    }
    let freq = qpc_freq();
    let min_q = outputs.iter().map(|o| o.acquired_qpc).min().unwrap();
    let max_q = outputs.iter().map(|o| o.acquired_qpc).max().unwrap();
    qpc_ms(min_q, max_q, freq)
}

pub type MonitorList = Vec<MonitorGeom>;
