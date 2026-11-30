//! Minimal DXGI freeze + crop for annotate→pin path + cold-stage timings.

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

use crate::timing::{qpc, qpc_freq, qpc_ms};

#[derive(Clone, Debug, Default)]
pub struct ColdStages {
    pub factory_ms: f64,
    pub device_ms: f64,
    pub dup_ms: f64,
    pub acquire_ms: f64,
    pub total_ms: f64,
}

pub struct Frozen {
    pub desktop: RECT,
    pub width: u32,
    pub height: u32,
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub texture: ID3D11Texture2D,
}

struct Slot {
    desktop: RECT,
    width: u32,
    height: u32,
    duplication: IDXGIOutputDuplication,
    last: Option<ID3D11Texture2D>,
}

pub struct CaptureEngine {
    factory: Option<IDXGIFactory1>,
    device: Option<ID3D11Device>,
    context: Option<ID3D11DeviceContext>,
    slots: Vec<Slot>,
    pub keep_device: bool,
}

impl CaptureEngine {
    pub fn new(keep_device: bool) -> Self {
        Self {
            factory: None,
            device: None,
            context: None,
            slots: Vec::new(),
            keep_device,
        }
    }

    pub fn force_l0(&mut self) {
        self.slots.clear();
        self.device = None;
        self.context = None;
        self.factory = None;
    }

    pub fn drop_dup_keep_device(&mut self) {
        self.slots.clear();
        if !self.keep_device {
            self.device = None;
            self.context = None;
            self.factory = None;
        }
    }

    pub fn freeze_single(
        &mut self,
        x: i32,
        y: i32,
        stages: &mut ColdStages,
    ) -> Result<Frozen, String> {
        let t_all = qpc();
        self.ensure(stages)?;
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
        let fr = self.freeze_idx(idx, stages)?;
        stages.total_ms = qpc_ms(t_all, qpc(), qpc_freq());
        Ok(fr)
    }

    pub fn freeze_all(&mut self, stages: &mut ColdStages) -> Result<Vec<Frozen>, String> {
        let t_all = qpc();
        self.ensure(stages)?;
        let n = self.slots.len();
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            out.push(self.freeze_idx(i, stages)?);
        }
        stages.total_ms = qpc_ms(t_all, qpc(), qpc_freq());
        Ok(out)
    }

    fn ensure(&mut self, stages: &mut ColdStages) -> Result<(), String> {
        if !self.slots.is_empty() {
            return Ok(());
        }
        let t_f = qpc();
        let factory: IDXGIFactory1 = if let Some(f) = &self.factory {
            f.clone()
        } else {
            let f: IDXGIFactory1 =
                unsafe { CreateDXGIFactory1().map_err(|e| format!("factory: {e}"))? };
            self.factory = Some(f.clone());
            f
        };
        stages.factory_ms += qpc_ms(t_f, qpc(), qpc_freq());

        let t_d = qpc();
        let adapter: IDXGIAdapter1 =
            unsafe { factory.EnumAdapters1(0) }.map_err(|e| e.to_string())?;
        if self.device.is_none() {
            let (d, c) = create_device(&adapter)?;
            self.device = Some(d);
            self.context = Some(c);
        }
        stages.device_ms += qpc_ms(t_d, qpc(), qpc_freq());
        let device = self.device.as_ref().unwrap().clone();

        let t_dup = qpc();
        let mut oi = 0u32;
        loop {
            let output: IDXGIOutput = match unsafe { adapter.EnumOutputs(oi) } {
                Ok(o) => o,
                Err(_) => break,
            };
            oi += 1;
            let o1: IDXGIOutput1 = output.cast().map_err(|e| e.to_string())?;
            let desc = unsafe { o1.GetDesc().map_err(|e| e.to_string())? };
            let dup = unsafe {
                o1.DuplicateOutput(&device)
                    .map_err(|e| format!("DuplicateOutput: {e}"))?
            };
            let w = (desc.DesktopCoordinates.right - desc.DesktopCoordinates.left) as u32;
            let h = (desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top) as u32;
            self.slots.push(Slot {
                desktop: desc.DesktopCoordinates,
                width: w,
                height: h,
                duplication: dup,
                last: None,
            });
        }
        stages.dup_ms += qpc_ms(t_dup, qpc(), qpc_freq());
        if self.slots.is_empty() {
            return Err("no outputs".into());
        }
        Ok(())
    }

    fn freeze_idx(&mut self, idx: usize, stages: &mut ColdStages) -> Result<Frozen, String> {
        nudge();
        let device = self.device.as_ref().ok_or("no device")?.clone();
        let context = self.context.as_ref().ok_or("no ctx")?.clone();
        let slot = self.slots.get_mut(idx).ok_or("bad idx")?;
        let acquired = acquire(
            &device,
            &context,
            &slot.duplication,
            slot.width,
            slot.height,
            20,
        )
        .or_else(|_| {
            nudge();
            acquire(
                &device,
                &context,
                &slot.duplication,
                slot.width,
                slot.height,
                80,
            )
        })
        .or_else(|_| {
            nudge();
            acquire(
                &device,
                &context,
                &slot.duplication,
                slot.width,
                slot.height,
                200,
            )
        });
        let (tex, wait) = match acquired {
            Ok(v) => v,
            Err(e) if e.contains("WAIT_TIMEOUT") => {
                if let Some(prev) = slot.last.as_ref() {
                    let freeze = create_tex(&device, slot.width, slot.height)?;
                    unsafe {
                        context.CopyResource(&freeze, prev);
                    }
                    (freeze, 200.0)
                } else {
                    return Err(e);
                }
            }
            Err(e) if e.contains("ACCESS_LOST") => {
                self.slots.clear();
                return Err(e);
            }
            Err(e) => return Err(e),
        };
        stages.acquire_ms += wait;
        slot.last = Some(tex.clone());
        Ok(Frozen {
            desktop: slot.desktop,
            width: slot.width,
            height: slot.height,
            device,
            context,
            texture: tex,
        })
    }
}

pub fn crop(
    frozen: &[Frozen],
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
) -> Result<(u32, u32, Vec<u8>), String> {
    let w = (right - left).max(0) as u32;
    let h = (bottom - top).max(0) as u32;
    if w == 0 || h == 0 {
        return Err("empty".into());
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
        let (pw, _ph, pixels) = readback(
            fo,
            (il - fo.desktop.left) as u32,
            (it - fo.desktop.top) as u32,
            (ir - fo.desktop.left) as u32,
            (ib - fo.desktop.top) as u32,
        )?;
        let cw = (ir - il) as u32;
        let ch = (ib - it) as u32;
        let dx0 = (il - left) as u32;
        let dy0 = (it - top) as u32;
        for y in 0..ch {
            let so = (y * pw * 4) as usize;
            let doff = (((dy0 + y) * w + dx0) * 4) as usize;
            out[doff..doff + (cw * 4) as usize]
                .copy_from_slice(&pixels[so..so + (cw * 4) as usize]);
        }
    }
    if !any {
        return Err("outside".into());
    }
    Ok((w, h, out))
}

fn readback(fo: &Frozen, l: u32, t: u32, r: u32, b: u32) -> Result<(u32, u32, Vec<u8>), String> {
    let w = r - l;
    let h = b - t;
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
    let staging = staging.ok_or("staging")?;
    let box_ = D3D11_BOX {
        left: l,
        top: t,
        front: 0,
        right: r,
        bottom: b,
        back: 1,
    };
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
        Ok((w, h, pixels))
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
        .map_err(|e| e.to_string())?;
    }
    Ok((device.ok_or("dev")?, context.ok_or("ctx")?))
}

fn create_tex(device: &ID3D11Device, w: u32, h: u32) -> Result<ID3D11Texture2D, String> {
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
    tex.ok_or_else(|| "tex".into())
}

fn acquire(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    dup: &IDXGIOutputDuplication,
    w: u32,
    h: u32,
    timeout: u32,
) -> Result<(ID3D11Texture2D, f64), String> {
    let t0 = qpc();
    let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
    let mut resource: Option<IDXGIResource> = None;
    let hr = unsafe { dup.AcquireNextFrame(timeout, &mut info, &mut resource) };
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
    let wait = qpc_ms(t0, qpc(), qpc_freq());
    let resource = resource.ok_or("res")?;
    let src: ID3D11Texture2D = resource.cast().map_err(|e| e.to_string())?;
    let freeze = create_tex(device, w, h)?;
    unsafe {
        context.CopyResource(&freeze, &src);
        dup.ReleaseFrame().map_err(|e| e.to_string())?;
    }
    let _ = info;
    Ok((freeze, wait))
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
