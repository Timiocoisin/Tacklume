//! DXGI Desktop Duplication → per-output frozen GPU textures (fresh each session).

use windows::core::Interface;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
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
    /// Warm device cache keyed by adapter index (lifecycle I2/I3).
    devices: Vec<(ID3D11Device, ID3D11DeviceContext)>,
    pub last_meta: Vec<SnapshotMeta>,
}

impl Default for DxgiCapture {
    fn default() -> Self {
        Self {
            factory: None,
            devices: Vec::new(),
            last_meta: Vec::new(),
        }
    }
}

impl DxgiCapture {
    pub fn ensure_factory(&mut self) -> Result<(), String> {
        if self.factory.is_none() {
            let f: IDXGIFactory1 = unsafe {
                CreateDXGIFactory1().map_err(|e| format!("CreateDXGIFactory1: {e}"))?
            };
            self.factory = Some(f);
        }
        Ok(())
    }

    pub fn drop_devices(&mut self) {
        self.devices.clear();
        self.factory = None;
    }

    /// Fresh freeze for overlay — NEVER returns PoC-03.1 CPU static-cache.
    pub fn freeze_all_fresh(&mut self) -> Result<Vec<FrozenOutput>, String> {
        self.freeze_fresh(false)
    }

    // Benchmark one captured output without changing the desktop topology.
    pub fn freeze_primary_fresh(&mut self) -> Result<Vec<FrozenOutput>, String> {
        self.freeze_fresh(true)
    }

    fn freeze_fresh(&mut self, primary_only: bool) -> Result<Vec<FrozenOutput>, String> {
        self.ensure_factory()?;
        let factory = self.factory.as_ref().unwrap();
        let mons = enumerate_monitors();
        self.last_meta.clear();

        let mut outputs = Vec::new();
        let mut adapter_idx = 0u32;
        let mut out_index = 0usize;
        let mut device_slot = 0usize;

        loop {
            let adapter: IDXGIAdapter1 = match unsafe { factory.EnumAdapters1(adapter_idx) } {
                Ok(a) => a,
                Err(_) => break,
            };
            adapter_idx += 1;

            let (device, context) = if let Some(d) = self.devices.get(device_slot) {
                (d.0.clone(), d.1.clone())
            } else {
                let pair = create_device(&adapter)?;
                self.devices.push(pair.clone());
                pair
            };
            device_slot += 1;

            let mut output_idx = 0u32;
            loop {
                let output: IDXGIOutput = match unsafe { adapter.EnumOutputs(output_idx) } {
                    Ok(o) => o,
                    Err(_) => break,
                };
                output_idx += 1;
                let output1: IDXGIOutput1 = output.cast().map_err(|e| e.to_string())?;
                let desc = unsafe { output1.GetDesc().map_err(|e| e.to_string())? };
                if primary_only && !mons.iter().any(|mon| mon.is_primary && mon.hmonitor == desc.Monitor) {
                    continue;
                }
                let mut meta = SnapshotMeta::begin_request();

                let duplication = unsafe {
                    output1
                        .DuplicateOutput(&device)
                        .map_err(|e| format!("DuplicateOutput: {e}"))?
                };

                nudge_desktop();
                let (tex, acq_qpc, copy_qpc, frame_info) =
                    match acquire_freeze(&duplication, &device, &context, 30) {
                        Ok(v) => v,
                        Err(e) if e.contains("WAIT_TIMEOUT") => {
                            nudge_desktop();
                            acquire_freeze(&duplication, &device, &context, 120)
                                .or_else(|_| {
                                    nudge_desktop();
                                    acquire_freeze(&duplication, &device, &context, 400)
                                })
                                .map_err(|e2| format!("freeze fail: {e2}"))?
                        }
                        Err(e) if e.contains("ACCESS_LOST") => {
                            meta.source = SnapshotSource::RecoveredAcquire;
                            let duplication = unsafe {
                                output1
                                    .DuplicateOutput(&device)
                                    .map_err(|e| format!("re-dup: {e}"))?
                            };
                            nudge_desktop();
                            acquire_freeze(&duplication, &device, &context, 400)?
                        }
                        Err(e) => return Err(e),
                    };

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
                meta.notes = format!("output={out_index}");
                let freq = qpc_freq();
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
            let ap = mons
                .iter()
                .any(|m| m.is_primary && m.rect.left == a.desktop.left && m.rect.top == a.desktop.top);
            let bp = mons
                .iter()
                .any(|m| m.is_primary && m.rect.left == b.desktop.left && m.rect.top == b.desktop.top);
            match (ap, bp) {
                (true, false) => std::cmp::Ordering::Less,
                (false, true) => std::cmp::Ordering::Greater,
                _ => (a.desktop.left, a.desktop.top).cmp(&(b.desktop.left, b.desktop.top)),
            }
        });
        for (i, o) in outputs.iter_mut().enumerate() {
            o.index = i;
        }
        Ok(outputs)
    }
}

fn create_device(
    adapter: &IDXGIAdapter1,
) -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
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
    Ok((
        device.ok_or("null device")?,
        context.ok_or("null context")?,
    ))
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
    let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
    let mut resource: Option<IDXGIResource> = None;
    let hr = unsafe { dup.AcquireNextFrame(timeout_ms, &mut info, &mut resource) };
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
    Ok((freeze, acq_qpc, copy_qpc, info))
}

fn nudge_desktop() {
    use windows::core::PCWSTR;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };
    unsafe {
        let hmod = GetModuleHandleW(None).ok();
        if let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            windows::core::w!("STATIC"),
            PCWSTR::null(),
            WS_POPUP,
            -32000,
            -32000,
            1,
            1,
            None,
            None,
            hmod.map(|h| h.into()),
            None,
        ) {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(hwnd, SW_HIDE);
            let _ = DestroyWindow(hwnd);
        }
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
