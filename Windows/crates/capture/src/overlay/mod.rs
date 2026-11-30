//! Per-monitor borderless overlay windows + Direct2D freeze rendering.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::Interface;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
    D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
    ID2D1SolidColorBrush, D2D1_BITMAP_OPTIONS, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_OPTIONS, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_MAP_OPTIONS_READ,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
// IDXGISurface still used for swapchain backbuffer → D2D target.
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowLongPtrW, LoadCursorW,
    RegisterClassW, SetCursor, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, IDC_CROSS,
    IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SW_SHOW, WDA_EXCLUDEFROMCAPTURE, WM_CANCELMODE, WM_CAPTURECHANGED, WM_DESTROY,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR,
    WNDCLASSW, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::capture::FrozenOutput;
use crate::coordinate::NormRect;
use crate::selection::{DragMode, HitZone, SelectionModel};
use crate::timing::qpc;

const CLASS: &str = "TacklumePoC04Overlay";
static GPU_PROBE: AtomicBool = AtomicBool::new(false);
static EVIDENCE_CAPTURE: AtomicBool = AtomicBool::new(false);

pub fn set_editor_diagnostics(gpu_probe: bool, evidence_capture: bool) {
    GPU_PROBE.store(gpu_probe, Ordering::Relaxed);
    EVIDENCE_CAPTURE.store(evidence_capture, Ordering::Relaxed);
}

pub struct OverlayHost {
    pub windows: Vec<OverlayWindow>,
    pub selection: Arc<Mutex<SelectionModel>>,
    pub desktop_bounds: RECT,
    pub done: Arc<Mutex<OverlayResult>>,
    pub frame_times_ms: Arc<Mutex<Vec<f64>>>,
    pub last_present_qpc: i64,
    pub uploads: Vec<FreezeUpload>,
}

#[derive(Clone, Debug, Default)]
pub struct OverlayResult {
    pub confirmed: bool,
    pub cancelled: bool,
    pub selection: Option<NormRect>,
}

#[derive(Debug)]
pub struct FreezeUpload {
    pub output: usize,
    pub bytes: usize,
    pub map_sync_ms: f64,
    pub upload_ms: f64,
    pub pixel_parameters: String,
}

pub struct OverlayWindow {
    pub hwnd: HWND,
    pub monitor_index: usize,
    pub desktop: RECT,
    pub swap: IDXGISwapChain1,
    pub dc: ID2D1DeviceContext,
    pub target: ID2D1Bitmap1,
    pub freeze_bmp: ID2D1Bitmap1,
    pub width: u32,
    pub height: u32,
    upload: FreezeUpload,
    interactive_editor: bool,
}

struct Shared {
    selection: Arc<Mutex<SelectionModel>>,
    done: Arc<Mutex<OverlayResult>>,
    bounds: RECT,
    interactive_editor: bool,
}

static mut HOST_PTR: usize = 0;

pub fn set_host_ptr(p: usize) {
    unsafe { HOST_PTR = p }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_SETCURSOR => {
            let sel = {
                let ud = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Shared;
                if ud.is_null() {
                    return DefWindowProcW(hwnd, msg, w, l);
                }
                (*ud).selection.lock().unwrap().clone()
            };
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let zone = sel.hit_test(pt.x, pt.y);
            let cursor = match (sel.mode, zone) {
                (DragMode::Creating, _) | (_, HitZone::None) if sel.rect.is_none() => IDC_CROSS,
                (_, HitZone::N) | (_, HitZone::S) => IDC_SIZENS,
                (_, HitZone::E) | (_, HitZone::W) => IDC_SIZEWE,
                (_, HitZone::NE) | (_, HitZone::SW) => IDC_SIZENESW,
                (_, HitZone::NW) | (_, HitZone::SE) => IDC_SIZENWSE,
                (_, HitZone::Inside) | (DragMode::Moving, _) => IDC_SIZEALL,
                _ => IDC_CROSS,
            };
            if let Ok(c) = LoadCursorW(None, cursor) {
                let _ = SetCursor(Some(c));
            }
            return LRESULT(1);
        }
        WM_LBUTTONDOWN => {
            let ud = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Shared;
            if ud.is_null() {
                return LRESULT(0);
            }
            let shared = &mut *ud;
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let mut sel = shared.selection.lock().unwrap();
            let zone = sel.hit_test(pt.x, pt.y);
            if sel.rect.is_some() && zone != HitZone::None {
                sel.begin_adjust(pt.x, pt.y, zone);
            } else if !shared.interactive_editor || sel.rect.is_none() {
                sel.begin_create(pt.x, pt.y);
            }
            let dragging = sel.dragging;
            drop(sel);
            if dragging && shared.interactive_editor {
                SetCapture(hwnd);
            }
            request_repaint_all();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let ud = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Shared;
            if ud.is_null() {
                return LRESULT(0);
            }
            let shared = &*ud;
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            {
                let mut sel = shared.selection.lock().unwrap();
                if sel.dragging {
                    sel.update_pointer(pt.x, pt.y, shared.bounds);
                    drop(sel);
                    request_repaint_all();
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let ud = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Shared;
            if !ud.is_null() {
                let shared = &*ud;
                let mut sel = shared.selection.lock().unwrap();
                if shared.interactive_editor && sel.dragging {
                    let mut pt = POINT::default();
                    if GetCursorPos(&mut pt).is_ok() {
                        sel.update_pointer(pt.x, pt.y, shared.bounds);
                    }
                    if sel.rect.is_some_and(|r| r.area() == 0) {
                        sel.rect = if sel.mode == DragMode::Creating {
                            None
                        } else {
                            Some(sel.start_rect)
                        };
                    }
                }
                sel.end_drag();
                drop(sel);
                if shared.interactive_editor && GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
                request_repaint_all();
            }
            LRESULT(0)
        }
        WM_CANCELMODE | WM_CAPTURECHANGED => {
            let ud = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Shared;
            if !ud.is_null() && (*ud).interactive_editor {
                let mut sel = (*ud).selection.lock().unwrap();
                if sel.dragging {
                    sel.rect = if sel.mode == DragMode::Creating {
                        None
                    } else {
                        Some(sel.start_rect)
                    };
                    sel.end_drag();
                }
                drop(sel);
                if msg == WM_CANCELMODE && GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_KEYDOWN => {
            let vk = w.0 as i32;
            let ud = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Shared;
            if ud.is_null() {
                return LRESULT(0);
            }
            if vk == VK_ESCAPE.0 as i32 {
                let mut d = (*ud).done.lock().unwrap();
                d.cancelled = true;
            } else if vk == VK_RETURN.0 as i32 && !(*ud).interactive_editor {
                let sel = (*ud).selection.lock().unwrap().rect;
                let mut d = (*ud).done.lock().unwrap();
                if let Some(r) = sel {
                    if r.area() > 0 {
                        d.selection = Some(r);
                        d.confirmed = true;
                    }
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            // Right-click cancel
            let ud = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Shared;
            if !ud.is_null() {
                (*ud).done.lock().unwrap().cancelled = true;
            }
            LRESULT(0)
        }
        WM_PAINT => {
            // Painting is driven explicitly via present_all; validate region only.
            let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
            let _ = windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps);
            let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

fn request_repaint_all() {
    let host = unsafe { HOST_PTR as *mut OverlayHost };
    if host.is_null() {
        return;
    }
    unsafe {
        let _ = (*host).present_all();
    }
}

impl OverlayHost {
    pub fn create(frozen: &[FrozenOutput], bounds: RECT) -> Result<Box<Self>, String> {
        Self::create_with_editor(frozen, bounds, false)
    }

    pub fn create_with_editor(
        frozen: &[FrozenOutput],
        bounds: RECT,
        interactive_editor: bool,
    ) -> Result<Box<Self>, String> {
        register_class()?;
        let selection = Arc::new(Mutex::new(SelectionModel::default()));
        let done = Arc::new(Mutex::new(OverlayResult::default()));
        let mut windows = Vec::new();

        let mut uploads = Vec::new();
        for fo in frozen {
            match OverlayWindow::create(
                fo,
                selection.clone(),
                done.clone(),
                bounds,
                interactive_editor,
            ) {
                Ok(win) => windows.push(win),
                Err(e) => {
                    drop(windows);
                    return Err(e);
                }
            }
        }
        uploads.extend(windows.iter().map(|w| FreezeUpload {
            output: w.upload.output,
            bytes: w.upload.bytes,
            map_sync_ms: w.upload.map_sync_ms,
            upload_ms: w.upload.upload_ms,
            pixel_parameters: w.upload.pixel_parameters.clone(),
        }));

        let host = Box::new(Self {
            windows,
            selection,
            desktop_bounds: bounds,
            done,
            frame_times_ms: Arc::new(Mutex::new(Vec::new())),
            last_present_qpc: 0,
            uploads,
        });
        for window in &host.windows {
            unsafe {
                SetWindowPos(
                    window.hwnd,
                    Some(HWND_TOPMOST),
                    window.desktop.left,
                    window.desktop.top,
                    window.width as i32,
                    window.height as i32,
                    SWP_SHOWWINDOW | SWP_NOACTIVATE,
                )
                .map_err(|e| format!("overlay show: {e}"))?;
                let _ = ShowWindow(window.hwnd, SW_SHOW);
            }
        }
        Ok(host)
    }

    pub fn present_all(&mut self) -> Result<f64, String> {
        let t0 = qpc();
        let sel = self.selection.lock().unwrap().clone();
        for w in &mut self.windows {
            w.draw(&sel)?;
        }
        let freq = crate::timing::qpc_freq();
        let dt = crate::timing::qpc_ms(t0, qpc(), freq);
        self.last_present_qpc = qpc();
        self.frame_times_ms.lock().unwrap().push(dt);
        Ok(dt)
    }

    pub fn destroy(self) {}

    pub fn is_finished(&self) -> bool {
        let d = self.done.lock().unwrap();
        d.confirmed || d.cancelled
    }

    pub fn take_result(&self) -> OverlayResult {
        self.done.lock().unwrap().clone()
    }
}

struct OverlayHwnd(HWND);

impl Drop for OverlayHwnd {
    fn drop(&mut self) {
        unsafe {
            let ud = GetWindowLongPtrW(self.0, GWLP_USERDATA) as *mut Shared;
            SetWindowLongPtrW(self.0, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.0);
            if !ud.is_null() {
                drop(Box::from_raw(ud));
            }
        }
    }
}

impl Drop for OverlayWindow {
    fn drop(&mut self) {
        drop(OverlayHwnd(self.hwnd));
    }
}

impl OverlayWindow {
    fn create(
        fo: &FrozenOutput,
        selection: Arc<Mutex<SelectionModel>>,
        done: Arc<Mutex<OverlayResult>>,
        bounds: RECT,
        interactive_editor: bool,
    ) -> Result<Self, String> {
        unsafe {
            let hmod = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let class_w: Vec<u16> = CLASS.encode_utf16().chain(std::iter::once(0)).collect();
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                windows::core::PCWSTR(class_w.as_ptr()),
                windows::core::w!("Tacklume Capture"),
                WS_POPUP,
                fo.desktop.left,
                fo.desktop.top,
                fo.desktop.right - fo.desktop.left,
                fo.desktop.bottom - fo.desktop.top,
                None,
                None,
                Some(hmod.into()),
                None,
            )
            .map_err(|e| format!("CreateWindowEx: {e}"))?;

            // Prevent overlay from appearing in captures (Win10 2004+).
            if !interactive_editor || !EVIDENCE_CAPTURE.load(Ordering::Relaxed) {
                let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            }

            let guard = OverlayHwnd(hwnd);

            let dxgi_device: IDXGIDevice = fo.device.cast().map_err(|e| e.to_string())?;
            let opts = D2D1_FACTORY_OPTIONS::default();
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, Some(&opts as *const _))
                    .map_err(|e| e.to_string())?;
            let d2d_device: ID2D1Device = factory
                .CreateDevice(&dxgi_device)
                .map_err(|e| format!("D2D CreateDevice: {e}"))?;
            let dc: ID2D1DeviceContext = d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .map_err(|e| e.to_string())?;

            let adapter = dxgi_device.GetAdapter().map_err(|e| e.to_string())?;
            let dxgi_factory: IDXGIFactory2 = adapter.GetParent().map_err(|e| e.to_string())?;
            let w = (fo.desktop.right - fo.desktop.left) as u32;
            let h = (fo.desktop.bottom - fo.desktop.top) as u32;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w,
                Height: h,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                Flags: 0,
            };
            let swap: IDXGISwapChain1 = dxgi_factory
                .CreateSwapChainForHwnd(&fo.device, hwnd, &desc, None, None)
                .map_err(|e| format!("swap: {e}"))?;
            let back: IDXGISurface = swap.GetBuffer(0).map_err(|e| e.to_string())?;
            let target_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS(
                    D2D1_BITMAP_OPTIONS_TARGET.0 | D2D1_BITMAP_OPTIONS_CANNOT_DRAW.0,
                ),
                ..Default::default()
            };
            let target: ID2D1Bitmap1 = dc
                .CreateBitmapFromDxgiSurface(&back, Some(&target_props))
                .map_err(|e| format!("target: {e}"))?;
            dc.SetTarget(&target);

            // CreateBitmapFromDxgiSurface often yields a black bitmap for Desktop
            // Duplication freeze textures on this stack. Use staging readback +
            // CreateBitmap so the overlay shows the real freeze.
            fo.context.Flush();
            let (mut cpu, readback) = crate::readback::readback_region(fo, 0, 0, w, h)
                .map_err(|e| format!("freeze readback: {e}"))?;
            let bmp_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: if interactive_editor {
                        D2D1_ALPHA_MODE_IGNORE
                    } else {
                        D2D1_ALPHA_MODE_PREMULTIPLIED
                    },
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS(0),
                ..Default::default()
            };
            let size = D2D_SIZE_U {
                width: w,
                height: h,
            };
            let mut source_notes = format!(
                " desktop_present_qpc={} protected_masked={}",
                fo.desktop_present_qpc, fo.protected_content_masked
            );
            if interactive_editor && GPU_PROBE.load(Ordering::Relaxed) {
                for alpha in [D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_ALPHA_MODE_IGNORE] {
                    let mut options = bmp_props.clone();
                    options.pixelFormat.alphaMode = alpha;
                    let result = probe_frozen_surface(&dc, fo, &cpu, &target, options);
                    source_notes.push_str(&format!(" probe_alpha_{}={result:?}", alpha.0));
                }
            }
            if interactive_editor
                && !fo.protected_content_masked
                && cpu.pixels.iter().all(|&byte| byte == 0)
            {
                let recovery_start = qpc();
                crate::readback::replace_empty_editor_frame(fo, &mut cpu)
                    .map_err(|e| format!("empty DXGI frame, GDI recovery failed: {e}"))?;
                source_notes.push_str(&format!(
                    " gdi_empty_frame_recovery_ms={:.3}",
                    crate::timing::qpc_ms(recovery_start, qpc(), crate::timing::qpc_freq())
                ));
            }
            let upload_start = qpc();
            let freeze_bmp: ID2D1Bitmap1 = dc
                .CreateBitmap(
                    size,
                    Some(cpu.pixels.as_ptr().cast()),
                    cpu.stride,
                    &bmp_props,
                )
                .map_err(|e| format!("freeze CreateBitmap: {e}"))?;
            let upload_ms = crate::timing::qpc_ms(upload_start, qpc(), crate::timing::qpc_freq());
            let mut texture = windows::Win32::Graphics::Direct3D11::D3D11_TEXTURE2D_DESC::default();
            fo.texture.GetDesc(&mut texture);
            let adapter_desc = adapter.GetDesc().map_err(|e| format!("GetDesc: {e}"))?;
            let upload = FreezeUpload {
                output: fo.index, bytes: cpu.pixels.len(), map_sync_ms: readback.map_sync_ms, upload_ms,
                pixel_parameters: format!(
                    "adapter={:08x}:{:08x} format={} bind=0x{:x} usage={} flags=0x{:x} source_alpha={} backbuffer_format={} source_options=0 target_options={}{}",
                    adapter_desc.AdapterLuid.HighPart, adapter_desc.AdapterLuid.LowPart, texture.Format.0,
                    texture.BindFlags, texture.Usage.0, texture.MiscFlags, bmp_props.pixelFormat.alphaMode.0,
                    desc.Format.0, target_props.bitmapOptions.0, source_notes,
                ),
            };
            let shared = Box::new(Shared {
                selection,
                done,
                bounds,
                interactive_editor,
            });
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(shared) as isize);

            std::mem::forget(guard);
            Ok(Self {
                hwnd,
                monitor_index: fo.index,
                desktop: fo.desktop,
                swap,
                dc,
                target,
                freeze_bmp,
                width: w,
                height: h,
                upload,
                interactive_editor,
            })
        }
    }

    fn draw(&mut self, sel: &SelectionModel) -> Result<(), String> {
        unsafe {
            self.dc.BeginDraw();
            // Freeze desktop
            let full = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: self.width as f32,
                bottom: self.height as f32,
            };
            self.dc.DrawBitmap(
                &self.freeze_bmp,
                Some(&full),
                1.0,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );

            // Dim mask with hole for selection
            let brush: ID2D1SolidColorBrush = self
                .dc
                .CreateSolidColorBrush(
                    &D2D1_COLOR_F {
                        r: 0.0,
                        g: if self.interactive_editor { 0.012 } else { 0.0 },
                        b: if self.interactive_editor { 0.035 } else { 0.0 },
                        a: if self.interactive_editor { 0.58 } else { 0.55 },
                    },
                    None,
                )
                .map_err(|e| e.to_string())?;

            if let Some(r) = sel.rect {
                // Draw dim as four rects around selection in local coords
                let lx0 = (r.left - self.desktop.left) as f32;
                let ly0 = (r.top - self.desktop.top) as f32;
                let lx1 = (r.right - self.desktop.left) as f32;
                let ly1 = (r.bottom - self.desktop.top) as f32;
                let w = self.width as f32;
                let h = self.height as f32;
                let fill = |l: f32, t: f32, ri: f32, b: f32| {
                    if ri > l && b > t {
                        self.dc.FillRectangle(
                            &D2D_RECT_F {
                                left: l,
                                top: t,
                                right: ri,
                                bottom: b,
                            },
                            &brush,
                        );
                    }
                };
                fill(0.0, 0.0, w, ly0.max(0.0));
                fill(0.0, ly1.min(h), w, h);
                fill(0.0, ly0.max(0.0), lx0.max(0.0), ly1.min(h));
                fill(lx1.min(w), ly0.max(0.0), w, ly1.min(h));

                // Border
                let border: ID2D1SolidColorBrush = self
                    .dc
                    .CreateSolidColorBrush(
                        &D2D1_COLOR_F {
                            r: if self.interactive_editor { 0.58 } else { 0.2 },
                            g: if self.interactive_editor { 0.62 } else { 0.75 },
                            b: 1.0,
                            a: 1.0,
                        },
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                self.dc.DrawRectangle(
                    &D2D_RECT_F {
                        left: lx0,
                        top: ly0,
                        right: lx1,
                        bottom: ly1,
                    },
                    &border,
                    if self.interactive_editor { 1.5 } else { 2.0 },
                    None,
                );
                // Handles
                let hs = if self.interactive_editor { 3.5 } else { 5.0 };
                let handle = if self.interactive_editor {
                    self.dc
                        .CreateSolidColorBrush(
                            &D2D1_COLOR_F {
                                r: 0.96,
                                g: 0.98,
                                b: 1.0,
                                a: 1.0,
                            },
                            None,
                        )
                        .map_err(|e| e.to_string())?
                } else {
                    border.clone()
                };
                let pts = [
                    (lx0, ly0),
                    ((lx0 + lx1) / 2.0, ly0),
                    (lx1, ly0),
                    (lx0, (ly0 + ly1) / 2.0),
                    (lx1, (ly0 + ly1) / 2.0),
                    (lx0, ly1),
                    ((lx0 + lx1) / 2.0, ly1),
                    (lx1, ly1),
                ];
                for (x, y) in pts {
                    self.dc.FillRectangle(
                        &D2D_RECT_F {
                            left: x - hs,
                            top: y - hs,
                            right: x + hs,
                            bottom: y + hs,
                        },
                        &handle,
                    );
                }

                // Anchor the size to the monitor containing the selection origin.
                if lx0 >= 0.0 && lx0 < w && ly0 >= 0.0 && ly0 < h {
                    if let Ok(txt) = make_text_format() {
                        let label = format!("{} × {}", r.width(), r.height());
                        let wide: Vec<u16> =
                            label.encode_utf16().chain(std::iter::once(0)).collect();
                        let white: ID2D1SolidColorBrush = self
                            .dc
                            .CreateSolidColorBrush(
                                &D2D1_COLOR_F {
                                    r: 1.0,
                                    g: 1.0,
                                    b: 1.0,
                                    a: 1.0,
                                },
                                None,
                            )
                            .map_err(|e| e.to_string())?;
                        let text_bounds = if self.interactive_editor {
                            let badge_width = (label.chars().count() as f32 * 9.0 + 18.0).min(w);
                            let left = lx0.clamp(0.0, w - badge_width);
                            let top = if ly0 >= 32.0 {
                                ly0 - 30.0
                            } else {
                                (ly0 + 9.0).min((h - 24.0).max(0.0))
                            };
                            let badge = self
                                .dc
                                .CreateSolidColorBrush(
                                    &D2D1_COLOR_F {
                                        r: 0.10,
                                        g: 0.075,
                                        b: 0.14,
                                        a: 0.95,
                                    },
                                    None,
                                )
                                .map_err(|e| e.to_string())?;
                            self.dc.FillRectangle(
                                &D2D_RECT_F {
                                    left,
                                    top,
                                    right: left + badge_width,
                                    bottom: top + 24.0,
                                },
                                &badge,
                            );
                            D2D_RECT_F {
                                left: left + 8.0,
                                top: top + 2.0,
                                right: left + badge_width,
                                bottom: top + 24.0,
                            }
                        } else {
                            D2D_RECT_F {
                                left: lx0,
                                top: (ly0 - 28.0).max(4.0),
                                right: lx0 + 200.0,
                                bottom: ly0,
                            }
                        };
                        self.dc.DrawText(
                            &wide[..wide.len() - 1],
                            &txt,
                            &text_bounds,
                            &white,
                            Default::default(),
                            Default::default(),
                        );
                        if !self.interactive_editor {
                            let hint = windows::core::w!("Esc=Cancel");
                            self.dc.DrawText(
                                hint.as_wide(),
                                &txt,
                                &D2D_RECT_F {
                                    left: 16.0,
                                    top: 16.0,
                                    right: 320.0,
                                    bottom: 40.0,
                                },
                                &white,
                                Default::default(),
                                Default::default(),
                            );
                        }
                    }
                }
            } else {
                self.dc.FillRectangle(&full, &brush);
                if !self.interactive_editor && self.monitor_index == 0 {
                    if let Ok(txt) = make_text_format() {
                        let white: ID2D1SolidColorBrush = self
                            .dc
                            .CreateSolidColorBrush(
                                &D2D1_COLOR_F {
                                    r: 1.0,
                                    g: 1.0,
                                    b: 1.0,
                                    a: 1.0,
                                },
                                None,
                            )
                            .map_err(|e| e.to_string())?;
                        let hint = windows::core::w!("Drag to select  Esc=Cancel");
                        self.dc.DrawText(
                            hint.as_wide(),
                            &txt,
                            &D2D_RECT_F {
                                left: 16.0,
                                top: 16.0,
                                right: 400.0,
                                bottom: 40.0,
                            },
                            &white,
                            Default::default(),
                            Default::default(),
                        );
                    }
                }
            }

            self.dc.EndDraw(None, None).map_err(|e| e.to_string())?;
            let hr = self.swap.Present(1, DXGI_PRESENT(0));
            if hr.is_err() {
                return Err(format!("Present {hr:?}"));
            }
        }
        Ok(())
    }
}

// Diagnostic only: compare the drawn GPU source with the independently mapped staging sample.
unsafe fn probe_frozen_surface(
    dc: &ID2D1DeviceContext,
    frozen: &FrozenOutput,
    cpu: &crate::readback::BgraImage,
    backbuffer: &ID2D1Bitmap1,
    source_properties: D2D1_BITMAP_PROPERTIES1,
) -> Result<String, String> {
    let error =
        |stage: &str, e: windows::core::Error| format!("{stage}:0x{:08x}", e.code().0 as u32);
    let surface: IDXGISurface = frozen.texture.cast().map_err(|e| error("surface", e))?;
    let source = dc
        .CreateBitmapFromDxgiSurface(&surface, Some(&source_properties))
        .map_err(|e| error("CreateBitmapFromDxgiSurface", e))?;
    let size = D2D_SIZE_U {
        width: 4,
        height: 4,
    };
    let mut props = source_properties;
    props.pixelFormat.alphaMode = D2D1_ALPHA_MODE_IGNORE;
    props.bitmapOptions = D2D1_BITMAP_OPTIONS_TARGET;
    let target = dc
        .CreateBitmap(size, None, 0, &props)
        .map_err(|e| error("target", e))?;
    props.bitmapOptions =
        D2D1_BITMAP_OPTIONS(D2D1_BITMAP_OPTIONS_CPU_READ.0 | D2D1_BITMAP_OPTIONS_CANNOT_DRAW.0);
    let reader = dc
        .CreateBitmap(size, None, 0, &props)
        .map_err(|e| error("reader", e))?;
    let (x, y) = (cpu.width / 2, cpu.height / 2);
    let dest = D2D_RECT_F {
        left: 0.0,
        top: 0.0,
        right: 4.0,
        bottom: 4.0,
    };
    let src = D2D_RECT_F {
        left: x as f32,
        top: y as f32,
        right: x as f32 + 4.0,
        bottom: y as f32 + 4.0,
    };
    dc.SetTarget(&target);
    dc.BeginDraw();
    dc.Clear(Some(&D2D1_COLOR_F {
        a: 1.0,
        ..Default::default()
    }));
    dc.DrawBitmap(
        &source,
        Some(&dest),
        1.0,
        D2D1_INTERPOLATION_MODE_LINEAR,
        Some(&src),
        None,
    );
    let end_draw = dc.EndDraw(None, None);
    dc.SetTarget(backbuffer);
    end_draw.map_err(|e| error("EndDraw", e))?;
    reader
        .CopyFromBitmap(None, &target, None)
        .map_err(|e| error("CopyFromBitmap", e))?;
    let mapped = reader
        .Map(D2D1_MAP_OPTIONS_READ)
        .map_err(|e| error("Map", e))?;
    let mut mismatches = 0;
    for row in 0..4 {
        let read = std::slice::from_raw_parts(mapped.bits.add(row * mapped.pitch as usize), 16);
        let start = (y as usize + row) * cpu.stride as usize + x as usize * 4;
        let reference = &cpu.pixels[start..start + 16];
        mismatches += read
            .chunks_exact(4)
            .zip(reference.chunks_exact(4))
            .filter(|(actual, expected)| actual[..3] != expected[..3])
            .count();
    }
    reader.Unmap().map_err(|e| error("Unmap", e))?;
    let start = y as usize * cpu.stride as usize + x as usize * 4;
    Ok(format!(
        "EndDraw=0x00000000 mismatch={mismatches}/16 reference_bgra={:?}",
        &cpu.pixels[start..start + 4]
    ))
}

fn make_text_format() -> Result<IDWriteTextFormat, String> {
    unsafe {
        let factory: IDWriteFactory =
            DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).map_err(|e| e.to_string())?;
        let fmt = factory
            .CreateTextFormat(
                windows::core::w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                16.0,
                windows::core::w!("en-us"),
            )
            .map_err(|e| e.to_string())?;
        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        Ok(fmt)
    }
}

fn register_class() -> Result<(), String> {
    unsafe {
        let hmod = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let class_w: Vec<u16> = CLASS.encode_utf16().chain(std::iter::once(0)).collect();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hmod.into(),
            lpszClassName: windows::core::PCWSTR(class_w.as_ptr()),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
    }
    Ok(())
}
