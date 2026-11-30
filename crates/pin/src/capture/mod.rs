//! DXGI freeze + independent crop into PinImage ownership. Delayed release of capture resources.

use windows::core::Interface;
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput, IDXGIOutput1,
    IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT,
    DXGI_OUTDUPL_FRAME_INFO,
};

use crate::lifecycle::{DelayedRelease, KeepSet};
use crate::metrics::StageTimings;
use crate::pin::PinImage;
use crate::timing::{qpc, qpc_freq, qpc_ms};

pub struct FrozenOutput {
    pub desktop: RECT,
    pub width: u32,
    pub height: u32,
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub texture: ID3D11Texture2D,
}

struct DupSlot {
    desktop: RECT,
    width: u32,
    height: u32,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
    last_freeze: Option<ID3D11Texture2D>,
}

struct CachedDevice {
    adapter_index: u32,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
}

pub struct CaptureEngine {
    factory: Option<IDXGIFactory1>,
    devices: Vec<CachedDevice>,
    slots: Vec<DupSlot>,
    pub delayed: DelayedRelease,
}

impl CaptureEngine {
    pub fn new(delayed: DelayedRelease) -> Self {
        Self {
            factory: None,
            devices: Vec::new(),
            slots: Vec::new(),
            delayed,
        }
    }

    pub fn drop_to_keep_set(&mut self) {
        match self.delayed.keep {
            KeepSet::Nothing => {
                self.slots.clear();
                self.devices.clear();
                self.factory = None;
            }
            KeepSet::DeviceOnly => {
                self.slots.clear();
            }
            KeepSet::DeviceAndDup | KeepSet::DeviceDupOverlay => {
                // keep slots + devices; freeze textures already dropped with FrozenOutput
            }
        }
        self.delayed.clear_armed();
    }

    pub fn force_l0(&mut self) {
        self.slots.clear();
        self.devices.clear();
        self.factory = None;
        self.delayed.clear_armed();
    }

    pub fn tick_delayed_release(&mut self) -> bool {
        if self.delayed.should_release_now() {
            // End of warm window → deep idle (L0). KeepSet only describes what stays *during* delay.
            self.force_l0();
            true
        } else {
            false
        }
    }

    pub fn arm_release_after_session(&mut self) {
        // Freeze textures are dropped with FrozenOutput at caller.
        // During the warm window, retain per KeepSet; when delay elapses, tick → L0.
        // Resident: never arm (keep until explicit force_l0).
        if self.delayed.profile == crate::lifecycle::DelayProfile::Resident {
            match self.delayed.keep {
                KeepSet::Nothing => self.force_l0(),
                KeepSet::DeviceOnly => self.slots.clear(),
                KeepSet::DeviceAndDup | KeepSet::DeviceDupOverlay => {}
            }
            return;
        }

        match self.delayed.keep {
            KeepSet::Nothing => {
                self.force_l0();
            }
            KeepSet::DeviceOnly => {
                self.slots.clear();
                self.delayed.arm_after_capture_end();
            }
            KeepSet::DeviceAndDup | KeepSet::DeviceDupOverlay => {
                self.delayed.arm_after_capture_end();
            }
        }
        if self.delayed.profile.duration() == Some(std::time::Duration::ZERO) {
            let _ = self.tick_delayed_release();
        }
    }

    fn ensure_slots(&mut self, st: &mut StageTimings) -> Result<(), String> {
        if !self.slots.is_empty() {
            return Ok(());
        }
        let t0 = qpc();
        let factory: IDXGIFactory1 = if let Some(f) = &self.factory {
            f.clone()
        } else {
            let f: IDXGIFactory1 =
                unsafe { CreateDXGIFactory1().map_err(|e| format!("factory: {e}"))? };
            self.factory = Some(f.clone());
            f
        };
        st.device_ms += qpc_ms(t0, qpc(), qpc_freq());

        let t_dup = qpc();
        let mut adapter_idx = 0u32;
        loop {
            let adapter: IDXGIAdapter1 = match unsafe { factory.EnumAdapters1(adapter_idx) } {
                Ok(a) => a,
                Err(_) => break,
            };
            let t_dev = qpc();
            let (device, context) = if let Some(c) =
                self.devices.iter().find(|d| d.adapter_index == adapter_idx)
            {
                (c.device.clone(), c.context.clone())
            } else {
                let pair = create_device(&adapter)?;
                self.devices.push(CachedDevice {
                    adapter_index: adapter_idx,
                    device: pair.0.clone(),
                    context: pair.1.clone(),
                });
                pair
            };
            st.device_ms += qpc_ms(t_dev, qpc(), qpc_freq());
            adapter_idx += 1;

            let mut oi = 0u32;
            loop {
                let output: IDXGIOutput = match unsafe { adapter.EnumOutputs(oi) } {
                    Ok(o) => o,
                    Err(_) => break,
                };
                oi += 1;
                let output1: IDXGIOutput1 = output.cast().map_err(|e| e.to_string())?;
                let desc = unsafe { output1.GetDesc().map_err(|e| e.to_string())? };
                let duplication = unsafe {
                    output1
                        .DuplicateOutput(&device)
                        .map_err(|e| format!("DuplicateOutput: {e}"))?
                };
                let w = (desc.DesktopCoordinates.right - desc.DesktopCoordinates.left) as u32;
                let h = (desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top) as u32;
                self.slots.push(DupSlot {
                    desktop: desc.DesktopCoordinates,
                    width: w,
                    height: h,
                    device: device.clone(),
                    context: context.clone(),
                    duplication,
                    last_freeze: None,
                });
            }
        }
        st.dup_ms += qpc_ms(t_dup, qpc(), qpc_freq());
        if self.slots.is_empty() {
            return Err("no outputs".into());
        }
        Ok(())
    }

    pub fn freeze_all(&mut self, st: &mut StageTimings) -> Result<Vec<FrozenOutput>, String> {
        self.delayed.cancel();
        self.ensure_slots(st)?;
        let n = self.slots.len();
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            out.push(self.freeze_one(i, st)?);
        }
        Ok(out)
    }

    pub fn freeze_single_at(
        &mut self,
        x: i32,
        y: i32,
        st: &mut StageTimings,
    ) -> Result<Vec<FrozenOutput>, String> {
        self.delayed.cancel();
        self.ensure_slots(st)?;
        let idx = self
            .slots
            .iter()
            .position(|s| {
                x >= s.desktop.left
                    && x < s.desktop.right
                    && y >= s.desktop.top
                    && y < s.desktop.bottom
            })
            .unwrap_or(0);
        Ok(vec![self.freeze_one(idx, st)?])
    }

    fn freeze_one(&mut self, idx: usize, st: &mut StageTimings) -> Result<FrozenOutput, String> {
        match self.freeze_one_inner(idx, st) {
            Err(e) if e.contains("ACCESS_LOST") => {
                self.slots.clear();
                self.ensure_slots(st)?;
                self.freeze_one_inner(idx, st)
            }
            other => other,
        }
    }

    fn freeze_one_inner(
        &mut self,
        idx: usize,
        st: &mut StageTimings,
    ) -> Result<FrozenOutput, String> {
        nudge();
        let slot = self.slots.get_mut(idx).ok_or("bad idx")?;
        let acquired = acquire_freeze(slot, 20)
            .or_else(|_| {
                nudge();
                acquire_freeze(slot, 80)
            })
            .or_else(|_| {
                nudge();
                acquire_freeze(slot, 200)
            });
        let (tex, wait_ms) = match acquired {
            Ok(v) => v,
            Err(e) if e.contains("WAIT_TIMEOUT") => {
                if let Some(prev) = slot.last_freeze.as_ref() {
                    let freeze = create_freeze(&slot.device, slot.width, slot.height)?;
                    unsafe {
                        slot.context.CopyResource(&freeze, prev);
                    }
                    (freeze, 200.0)
                } else {
                    return Err(e);
                }
            }
            Err(e) => return Err(e),
        };
        st.acquire_ms += wait_ms;
        slot.last_freeze = Some(tex.clone());
        Ok(FrozenOutput {
            desktop: slot.desktop,
            width: slot.width,
            height: slot.height,
            device: slot.device.clone(),
            context: slot.context.clone(),
            texture: tex,
        })
    }
}

/// Crop a virtual-desktop half-open rect into an owned PinImage (copies pixels; no desktop tex hold).
pub fn crop_to_pin(
    frozen: &[FrozenOutput],
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    st: &mut StageTimings,
) -> Result<PinImage, String> {
    let t0 = qpc();
    let w = (right - left).max(0) as u32;
    let h = (bottom - top).max(0) as u32;
    if w == 0 || h == 0 {
        return Err("empty crop".into());
    }
    let mut out = vec![0u8; (w * h * 4) as usize];
    let mut any = false;
    for fo in frozen {
        let il = left.max(fo.desktop.left);
        let it = top.max(fo.desktop.top);
        let ir = right.min(fo.desktop.right);
        let ib = bottom.min(fo.desktop.bottom);
        if ir <= il || ib <= it {
            continue;
        }
        any = true;
        let local_l = (il - fo.desktop.left) as u32;
        let local_t = (it - fo.desktop.top) as u32;
        let local_r = (ir - fo.desktop.left) as u32;
        let local_b = (ib - fo.desktop.top) as u32;
        let cw = local_r - local_l;
        let ch = local_b - local_t;
        let (pw, _ph, pixels, _) = readback(fo, local_l, local_t, local_r, local_b)?;
        let dst_x0 = (il - left) as u32;
        let dst_y0 = (it - top) as u32;
        for y in 0..ch {
            let src_off = (y * pw * 4) as usize;
            let dst_off = (((dst_y0 + y) * w + dst_x0) * 4) as usize;
            out[dst_off..dst_off + (cw * 4) as usize]
                .copy_from_slice(&pixels[src_off..src_off + (cw * 4) as usize]);
        }
    }
    if !any {
        return Err("crop outside frozen outputs".into());
    }
    st.crop_ms += qpc_ms(t0, qpc(), qpc_freq());
    Ok(PinImage::from_bgra(w, h, out, left, top))
}

fn readback(
    fo: &FrozenOutput,
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
) -> Result<(u32, u32, Vec<u8>, f64), String> {
    let w = right - left;
    let h = bottom - top;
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
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging = None;
    unsafe {
        fo.device
            .CreateTexture2D(&desc, None, Some(&mut staging))
            .map_err(|e| e.to_string())?;
    }
    let staging = staging.ok_or("null staging")?;
    let box_ = D3D11_BOX {
        left,
        top,
        front: 0,
        right,
        bottom,
        back: 1,
    };
    let t0 = qpc();
    unsafe {
        fo.context
            .CopySubresourceRegion(&staging, 0, 0, 0, 0, &fo.texture, 0, Some(&box_));
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        fo.context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|e| e.to_string())?;
        let stride = w * 4;
        let mut pixels = vec![0u8; (stride * h) as usize];
        for y in 0..h as usize {
            let src = (mapped.pData as *const u8).add(y * mapped.RowPitch as usize);
            std::ptr::copy_nonoverlapping(
                src,
                pixels.as_mut_ptr().add(y * stride as usize),
                stride as usize,
            );
        }
        fo.context.Unmap(&staging, 0);
        Ok((w, h, pixels, qpc_ms(t0, qpc(), qpc_freq())))
    }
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
    Ok((device.ok_or("null device")?, context.ok_or("null ctx")?))
}

fn create_freeze(device: &ID3D11Device, w: u32, h: u32) -> Result<ID3D11Texture2D, String> {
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
            .map_err(|e| e.to_string())?;
    }
    tex.ok_or_else(|| "null freeze".into())
}

fn acquire_freeze(slot: &mut DupSlot, timeout_ms: u32) -> Result<(ID3D11Texture2D, f64), String> {
    let freq = qpc_freq();
    let t_wait = qpc();
    let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
    let mut resource: Option<IDXGIResource> = None;
    let hr = unsafe {
        slot.duplication
            .AcquireNextFrame(timeout_ms, &mut info, &mut resource)
    };
    if let Err(e) = hr {
        let c = e.code().0;
        if c == DXGI_ERROR_WAIT_TIMEOUT.0 {
            return Err("WAIT_TIMEOUT".into());
        }
        if c == DXGI_ERROR_ACCESS_LOST.0 {
            return Err("ACCESS_LOST".into());
        }
        return Err(format!("Acquire: {e}"));
    }
    let wait_ms = qpc_ms(t_wait, qpc(), freq);
    let resource = resource.ok_or("null resource")?;
    let src: ID3D11Texture2D = resource.cast().map_err(|e| e.to_string())?;
    let freeze = create_freeze(&slot.device, slot.width, slot.height)?;
    unsafe {
        slot.context.CopyResource(&freeze, &src);
        slot.duplication
            .ReleaseFrame()
            .map_err(|e| format!("ReleaseFrame: {e}"))?;
    }
    let _ = info;
    Ok((freeze, wait_ms))
}

fn nudge() {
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
