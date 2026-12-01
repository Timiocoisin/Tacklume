//! Win32 clipboard — CF_DIB / CF_DIBV5 / PNG registered format.

use std::time::{Duration, Instant};

use windows::core::{HRESULT, PCWSTR};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BITMAPV5HEADER, BI_BITFIELDS, BI_RGB};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardFormatNameW, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5};

use crate::encode::encode_png_bytes_only;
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

fn open_with_retry(
    owner: Option<HWND>,
    retries: u32,
    retry_ms: u64,
    stats: &mut ClipboardStats,
) -> Result<(), String> {
    let t0 = Instant::now();
    for attempt in 1..=retries.max(1) {
        stats.open_attempts = attempt;
        let ok = unsafe { OpenClipboard(owner) };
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
        dst[dst_off..dst_off + copy].copy_from_slice(&img.pixel_buffer[src_off..src_off + copy]);
    }
}

fn png_format_id() -> u32 {
    unsafe { RegisterClipboardFormatW(windows::core::w!("PNG")) }
}

pub fn copy_image(img: &OwnedImage, opts: ClipboardOptions) -> Result<ClipboardStats, String> {
    // Diagnostics also need a valid Win32 clipboard owner, even without a visible window.
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_STYLE,
    };
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            windows::core::w!("STATIC"),
            None,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
    }
    .map_err(|e| format!("无法创建剪贴板窗口：{e}"))?;
    let result = copy_image_for_window(hwnd, img, opts);
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    result
}

pub fn copy_image_for_window(
    owner: HWND,
    img: &OwnedImage,
    opts: ClipboardOptions,
) -> Result<ClipboardStats, String> {
    struct Pending(HGLOBAL);
    impl Drop for Pending {
        fn drop(&mut self) {
            if !self.0 .0.is_null() {
                unsafe {
                    let _ = GlobalFree(Some(self.0));
                }
            }
        }
    }
    let start = qpc();
    let mut entries = Vec::new();
    if opts.dib {
        entries.push((
            CF_DIB.0 as u32,
            "CF_DIB",
            Pending(alloc_moveable(&build_dib(img, false)?)?),
        ));
    }
    if opts.dibv5 {
        entries.push((
            CF_DIBV5.0 as u32,
            "CF_DIBV5",
            Pending(alloc_moveable(&build_dib(img, true)?)?),
        ));
    }
    if opts.png {
        let png = encode_png_bytes_only(img)?;
        let format = png_format_id();
        if format == 0 {
            return Err("无法注册 PNG 剪贴板格式".into());
        }
        entries.push((format, "PNG", Pending(alloc_moveable(&png)?)));
    }
    if entries.is_empty() {
        return Err("未启用图片剪贴板格式".into());
    }

    let mut stats = ClipboardStats::default();
    open_with_retry(Some(owner), opts.retries, opts.retry_ms, &mut stats)?;
    let _guard = ClipboardGuard;
    let publishing = qpc();
    unsafe {
        EmptyClipboard().map_err(|e| format!("无法更新剪贴板：{e}"))?;
    }
    let mut last_error = None;
    for (format, label, mut memory) in entries {
        match unsafe { SetClipboardData(format, Some(HANDLE(memory.0 .0))) } {
            Ok(_) => {
                memory.0 = HGLOBAL::default();
                stats.formats_set.push(label);
            }
            Err(error) => last_error = Some(format!("无法复制图像（{label}）：{error}")),
        }
    }
    if stats.formats_set.is_empty() {
        return Err(last_error.unwrap_or_else(|| "无法复制图像".into()));
    }
    stats.set_ms = qpc_ms(publishing, qpc(), qpc_freq());
    stats.total_ms = qpc_ms(start, qpc(), qpc_freq());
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

/// Read an image without modifying the clipboard. Large or unsupported formats fail cleanly.
pub fn read_image() -> Result<OwnedImage, String> {
    const MAX_BYTES: usize = 128 * 1024 * 1024;
    let formats = unsafe {
        OpenClipboard(None).map_err(|e| format!("无法读取剪贴板：{e}"))?;
        let png = RegisterClipboardFormatW(windows::core::w!("PNG"));
        let blobs = [png, CF_DIBV5.0 as u32, CF_DIB.0 as u32].map(|format| {
            if format == 0 || IsClipboardFormatAvailable(format).is_err() {
                return None;
            }
            let handle = HGLOBAL(GetClipboardData(format).ok()?.0);
            let len = GlobalSize(handle);
            if !(1..=MAX_BYTES).contains(&len) {
                return None;
            }
            let ptr = GlobalLock(handle);
            if ptr.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), len).to_vec();
            let _ = GlobalUnlock(handle);
            Some(bytes)
        });
        let _ = CloseClipboard();
        blobs
    };
    let [png, dibv5, dib] = formats;
    let decoded = png
        .as_deref()
        .and_then(|bytes| {
            if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                return None;
            }
            let w = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
            let h = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
            if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 32_000_000 {
                return None;
            }
            crate::encode::decode_png_wh_pixels(bytes).ok()
        })
        .or_else(|| dibv5.as_deref().and_then(decode_clipboard_dib))
        .or_else(|| dib.as_deref().and_then(decode_clipboard_dib));
    let (w, h, pixels) =
        decoded.ok_or("剪贴板中没有可贴出的图片。支持 PNG 和常见的 24/32 位位图。")?;
    OwnedImage::from_bgra(w, h, pixels, crate::image::SourceType::PinOwned)
}

fn decode_clipboard_dib(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let word = |at| {
        bytes
            .get(at..at + 4)
            .and_then(|b| b.try_into().ok())
            .map(u32::from_le_bytes)
    };
    let header = word(0)? as usize;
    let w = word(4)? as i32;
    let signed_h = word(8)? as i32;
    let h = signed_h.unsigned_abs();
    if header < 40
        || header > bytes.len()
        || w <= 0
        || h == 0
        || i64::from(w) * i64::from(h) > 32_000_000
    {
        return None;
    }
    let planes = u16::from_le_bytes(bytes.get(12..14)?.try_into().ok()?);
    let bits = u16::from_le_bytes(bytes.get(14..16)?.try_into().ok()?);
    let compression = word(16)?;
    let bitfields = compression == 3 && bits == 32;
    if planes != 1 || !matches!(bits, 24 | 32) || (compression != 0 && !bitfields) {
        return None;
    }
    if bitfields && [word(40)?, word(44)?, word(48)?] != [0x00ff0000, 0x0000ff00, 0x000000ff] {
        return None;
    }
    let alpha = bitfields && header >= 56 && word(52)? == 0xff000000;
    let stride = (w as usize * (bits as usize / 8) + 3) & !3;
    let offset = header
        + if bitfields && header == 40 { 12 } else { 0 }
        + (word(32)? as usize).checked_mul(4)?;
    let source = bytes.get(offset..offset.checked_add(stride.checked_mul(h as usize)?)?)?;
    let mut pixels = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h as usize {
        let row = if signed_h < 0 { y } else { h as usize - 1 - y };
        for pixel in source[row * stride..row * stride + w as usize * (bits as usize / 8)]
            .chunks_exact(bits as usize / 8)
        {
            pixels.extend_from_slice(&[
                pixel[0],
                pixel[1],
                pixel[2],
                if alpha { pixel[3] } else { 255 },
            ]);
        }
    }
    Some((w as u32, h, pixels))
}

#[cfg(test)]
#[test]
fn clipboard_dib_handles_padding_orientation_and_truncation() {
    let mut dib = vec![0; 40];
    dib[0..4].copy_from_slice(&40u32.to_le_bytes());
    dib[4..8].copy_from_slice(&1u32.to_le_bytes());
    dib[8..12].copy_from_slice(&2i32.to_le_bytes());
    dib[12..14].copy_from_slice(&1u16.to_le_bytes());
    dib[14..16].copy_from_slice(&24u16.to_le_bytes());
    dib.extend_from_slice(&[1, 2, 3, 0, 4, 5, 6, 0]);
    let (_, _, pixels) = decode_clipboard_dib(&dib).unwrap();
    assert_eq!(pixels, [4, 5, 6, 255, 1, 2, 3, 255]);
    dib[8..12].copy_from_slice(&(-2i32).to_le_bytes());
    assert_eq!(
        decode_clipboard_dib(&dib).unwrap().2,
        [1, 2, 3, 255, 4, 5, 6, 255]
    );
    dib.pop();
    assert!(decode_clipboard_dib(&dib).is_none());
}

pub fn read_clipboard_info() -> Result<ClipboardReadout, String> {
    let mut stats = ClipboardStats::default();
    open_with_retry(None, 8, 25, &mut stats)?;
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
