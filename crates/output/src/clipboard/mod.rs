//! Win32 clipboard — CF_DIB / CF_DIBV5 / PNG registered format.

use std::time::{Duration, Instant};

use windows::core::{HRESULT, PCWSTR};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BITMAPV5HEADER, BI_BITFIELDS, BI_RGB};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardFormatNameW,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5};

use crate::encode::{encode_png_bytes_only, ComGuard};
use crate::image::OwnedImage;
use crate::timing::{qpc, qpc_freq, qpc_ms};

#[derive(Clone, Copy, Debug)]
pub struct ClipboardOptions {
    pub dib: bool,
    pub dibv5: bool,
    pub png: bool,
    pub retries: u32,
    pub retry_ms: u64,
}

impl Default for ClipboardOptions {
    fn default() -> Self {
        Self {
            dib: true,
            dibv5: true,
            png: true,
            retries: 8,
            retry_ms: 25,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ClipboardStats {
    pub open_attempts: u32,
    pub wait_ms: f64,
    pub set_ms: f64,
    pub total_ms: f64,
    pub formats_set: Vec<&'static str>,
}

fn open_with_retry(retries: u32, retry_ms: u64, stats: &mut ClipboardStats) -> Result<(), String> {
    let t0 = Instant::now();
    for attempt in 1..=retries.max(1) {
        stats.open_attempts = attempt;
        let ok = unsafe { OpenClipboard(None) };
        if ok.is_ok() {
            stats.wait_ms = t0.elapsed().as_secs_f64() * 1000.0;
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(retry_ms));
    }
    stats.wait_ms = t0.elapsed().as_secs_f64() * 1000.0;
    Err(format!(
        "OpenClipboard failed after {} retries (~{:.1} ms)",
        retries, stats.wait_ms
    ))
}

struct ClipboardGuard;
impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn alloc_moveable(bytes: &[u8]) -> Result<HGLOBAL, String> {
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).map_err(|e| e.to_string())?;
        let ptr = GlobalLock(h);
        if ptr.is_null() {
            let _ = GlobalFree(Some(h));
            return Err("GlobalLock null".into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
        let _ = GlobalUnlock(h);
        Ok(h)
    }
}

/// Build CF_DIB payload: BITMAPINFOHEADER + bottom-up BGRA pixels.
fn build_dib(img: &OwnedImage, v5: bool) -> Result<Vec<u8>, String> {
    let w = img.width as i32;
    let h = img.height as i32;
    let row_bytes = ((w * 32 + 31) / 32) * 4;
    let image_size = (row_bytes * h) as usize;

    if v5 {
        let header_size = std::mem::size_of::<BITMAPV5HEADER>();
        let mut buf = vec![0u8; header_size + image_size];
        let hdr = BITMAPV5HEADER {
            bV5Size: header_size as u32,
            bV5Width: w,
            bV5Height: h, // bottom-up
            bV5Planes: 1,
            bV5BitCount: 32,
            bV5Compression: BI_BITFIELDS,
            bV5SizeImage: image_size as u32,
            bV5XPelsPerMeter: 0,
            bV5YPelsPerMeter: 0,
            bV5ClrUsed: 0,
            bV5ClrImportant: 0,
            bV5RedMask: 0x00FF0000,
            bV5GreenMask: 0x0000FF00,
            bV5BlueMask: 0x000000FF,
            bV5AlphaMask: 0xFF000000,
            bV5CSType: 0x73524742, // 'sRGB'
            bV5Endpoints: Default::default(),
            bV5GammaRed: 0,
            bV5GammaGreen: 0,
            bV5GammaBlue: 0,
            bV5Intent: 4, // LCS_GM_IMAGES
            bV5ProfileData: 0,
            bV5ProfileSize: 0,
            bV5Reserved: 0,
        };
        unsafe {
            std::ptr::copy_nonoverlapping(
                &hdr as *const _ as *const u8,
                buf.as_mut_ptr(),
                header_size,
            );
        }
        write_bottom_up(&mut buf[header_size..], img, row_bytes as usize);
        Ok(buf)
    } else {
        let header_size = std::mem::size_of::<BITMAPINFOHEADER>();
        let mut buf = vec![0u8; header_size + image_size];
        let hdr = BITMAPINFOHEADER {
            biSize: header_size as u32,
            biWidth: w,
            biHeight: h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0 as u32,
            biSizeImage: image_size as u32,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        unsafe {
            std::ptr::copy_nonoverlapping(
                &hdr as *const _ as *const u8,
                buf.as_mut_ptr(),
                header_size,
            );
        }
        write_bottom_up(&mut buf[header_size..], img, row_bytes as usize);
        Ok(buf)
    }
}

fn write_bottom_up(dst: &mut [u8], img: &OwnedImage, row_bytes: usize) {
    for y in 0..img.height {
        let src_y = img.height - 1 - y;
        let src_off = (src_y * img.stride) as usize;
        let dst_off = y as usize * row_bytes;
        let copy = (img.width * 4) as usize;
        dst[dst_off..dst_off + copy]
            .copy_from_slice(&img.pixel_buffer[src_off..src_off + copy]);
    }
}

fn png_format_id() -> u32 {
    unsafe { RegisterClipboardFormatW(windows::core::w!("PNG")) }
}

pub fn copy_image(img: &OwnedImage, opts: ClipboardOptions) -> Result<ClipboardStats, String> {
    let t_all = qpc();
    let mut stats = ClipboardStats::default();
    let _com = ComGuard::new()?;

    open_with_retry(opts.retries, opts.retry_ms, &mut stats)?;
    let _guard = ClipboardGuard;
    unsafe {
        EmptyClipboard().map_err(|e| e.to_string())?;
    }

    let t_set = qpc();
    // Ownership: on successful SetClipboardData, do NOT GlobalFree.
    if opts.dib {
        let bytes = build_dib(img, false)?;
        let h = alloc_moveable(&bytes)?;
        let res = unsafe { SetClipboardData(CF_DIB.0 as u32, Some(HANDLE(h.0 as _))) };
        match res {
            Ok(_) => stats.formats_set.push("CF_DIB"),
            Err(e) => {
                unsafe {
                    let _ = GlobalFree(Some(h));
                }
                return Err(format!("SetClipboardData CF_DIB: {e}"));
            }
        }
    }
    if opts.dibv5 {
        let bytes = build_dib(img, true)?;
        let h = alloc_moveable(&bytes)?;
        let res = unsafe { SetClipboardData(CF_DIBV5.0 as u32, Some(HANDLE(h.0 as _))) };
        match res {
            Ok(_) => stats.formats_set.push("CF_DIBV5"),
            Err(e) => {
                unsafe {
                    let _ = GlobalFree(Some(h));
                }
                return Err(format!("SetClipboardData CF_DIBV5: {e}"));
            }
        }
    }
    if opts.png {
        let png = encode_png_bytes_only(img)?;
        let h = alloc_moveable(&png)?;
        let fmt = png_format_id();
        let res = unsafe { SetClipboardData(fmt, Some(HANDLE(h.0 as _))) };
        match res {
            Ok(_) => stats.formats_set.push("PNG"),
            Err(e) => {
                unsafe {
                    let _ = GlobalFree(Some(h));
                }
                return Err(format!("SetClipboardData PNG: {e}"));
            }
        }
    }
    stats.set_ms = qpc_ms(t_set, qpc(), qpc_freq());
    stats.total_ms = qpc_ms(t_all, qpc(), qpc_freq());
    Ok(stats)
}

#[derive(Clone, Debug, Default)]
pub struct ClipboardReadout {
    pub formats: Vec<String>,
    pub dib_wh: Option<(u32, u32)>,
    pub png_wh: Option<(u32, u32)>,
    pub png_bytes: Option<Vec<u8>>,
    pub dib_pixels_topleft: Option<[u8; 4]>,
}

pub fn read_clipboard_info() -> Result<ClipboardReadout, String> {
    let mut stats = ClipboardStats::default();
    open_with_retry(8, 25, &mut stats)?;
    let _guard = ClipboardGuard;
    let mut out = ClipboardReadout::default();

    unsafe {
        let mut fmt = EnumClipboardFormats(0);
        while fmt != 0 {
            let mut name = [0u16; 128];
            let n = GetClipboardFormatNameW(fmt, &mut name);
            let label = if n > 0 {
                String::from_utf16_lossy(&name[..n as usize])
            } else {
                match fmt {
                    x if x == CF_DIB.0 as u32 => "CF_DIB".into(),
                    x if x == CF_DIBV5.0 as u32 => "CF_DIBV5".into(),
                    _ => format!("fmt_{fmt}"),
                }
            };
            out.formats.push(label);
            fmt = EnumClipboardFormats(fmt);
        }

        if IsClipboardFormatAvailable(CF_DIB.0 as u32).is_ok() {
            if let Ok(h) = GetClipboardData(CF_DIB.0 as u32) {
                let hg = HGLOBAL(h.0 as _);
                let ptr = GlobalLock(hg) as *const u8;
                if !ptr.is_null() {
                    let bi = &*(ptr as *const BITMAPINFOHEADER);
                    let w = bi.biWidth.unsigned_abs();
                    let hgt = bi.biHeight.unsigned_abs();
                    out.dib_wh = Some((w, hgt));
                    let header = bi.biSize as usize;
                    if header + 4 <= 1_000_000 {
                        let p = std::slice::from_raw_parts(ptr.add(header), 4);
                        out.dib_pixels_topleft = Some([p[0], p[1], p[2], p[3]]);
                    }
                    let _ = GlobalUnlock(hg);
                }
            }
        }

        let png_fmt = png_format_id();
        if IsClipboardFormatAvailable(png_fmt).is_ok() {
            if let Ok(h) = GetClipboardData(png_fmt) {
                let hg = HGLOBAL(h.0 as _);
                let ptr = GlobalLock(hg) as *const u8;
                if !ptr.is_null() {
                    let sz = GlobalSize(hg);
                    if sz > 8 && sz < 50_000_000 {
                        let bytes = std::slice::from_raw_parts(ptr, sz).to_vec();
                        if let Ok((w, h, _)) = crate::encode::decode_png_wh_pixels(&bytes) {
                            out.png_wh = Some((w, h));
                        }
                        out.png_bytes = Some(bytes);
                    }
                    let _ = GlobalUnlock(hg);
                }
            }
        }
    }
    let _ = HWND::default();
    let _ = HRESULT::default();
    let _ = PCWSTR::null();
    Ok(out)
}
