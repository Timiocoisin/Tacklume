//! On-confirm GPU region readback + optional cross-monitor stitch (selection only).

use windows::core::Interface;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Texture2D, D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

use crate::capture::FrozenOutput;
use crate::coordinate::{intersect_rect, NormRect};
use crate::timing::{qpc, qpc_freq, qpc_ms};

#[derive(Clone, Debug)]
pub struct BgraImage {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub pixels: Vec<u8>,
    pub origin_x: i32,
    pub origin_y: i32,
}

#[derive(Clone, Debug, Default)]
pub struct ReadbackTimings {
    pub gpu_copy_ms: f64,
    pub map_sync_ms: f64,
    pub cpu_read_ms: f64,
    pub stitch_ms: f64,
    pub total_ms: f64,
    pub peak_bytes: usize,
}

pub fn readback_selection(
    outputs: &[FrozenOutput],
    sel: NormRect,
) -> Result<(BgraImage, ReadbackTimings), String> {
    let freq = qpc_freq();
    let t0 = qpc();
    let mut timings = ReadbackTimings::default();
    let sel_r = sel.to_rect();
    let out_w = sel.width() as u32;
    let out_h = sel.height() as u32;
    if out_w == 0 || out_h == 0 {
        return Err("empty selection".into());
    }
    let out_stride = out_w * 4;
    let mut pixels = vec![0u8; (out_stride as usize) * (out_h as usize)];
    timings.peak_bytes = pixels.len();

    let t_stitch0 = qpc();
    for fo in outputs {
        let Some(inter) = intersect_rect(sel_r, fo.desktop) else {
            continue;
        };
        let local_x = (inter.left - fo.desktop.left) as u32;
        let local_y = (inter.top - fo.desktop.top) as u32;
        let iw = (inter.right - inter.left) as u32;
        let ih = (inter.bottom - inter.top) as u32;
        let (tile, t) = readback_region(fo, local_x, local_y, iw, ih)?;
        timings.gpu_copy_ms += t.gpu_copy_ms;
        timings.map_sync_ms += t.map_sync_ms;
        timings.cpu_read_ms += t.cpu_read_ms;
        timings.peak_bytes = timings.peak_bytes.max(tile.pixels.len() + pixels.len());

        let dx = (inter.left - sel.left) as i32;
        let dy = (inter.top - sel.top) as i32;
        blit_rows(&mut pixels, out_stride, out_w, out_h, &tile, dx, dy);
    }
    timings.stitch_ms = qpc_ms(t_stitch0, qpc(), freq);
    timings.total_ms = qpc_ms(t0, qpc(), freq);

    Ok((
        BgraImage {
            width: out_w,
            height: out_h,
            stride: out_stride,
            pixels,
            origin_x: sel.left,
            origin_y: sel.top,
        },
        timings,
    ))
}

pub fn readback_region(
    fo: &FrozenOutput,
    local_x: u32,
    local_y: u32,
    w: u32,
    h: u32,
) -> Result<(BgraImage, ReadbackTimings), String> {
    let freq = qpc_freq();
    let mut timings = ReadbackTimings::default();
    let staging = create_staging(&fo.device, w, h)?;
    let box_ = D3D11_BOX {
        left: local_x,
        top: local_y,
        front: 0,
        right: local_x + w,
        bottom: local_y + h,
        back: 1,
    };
    let t_c = qpc();
    unsafe {
        fo.context
            .CopySubresourceRegion(&staging, 0, 0, 0, 0, &fo.texture, 0, Some(&box_));
    }
    timings.gpu_copy_ms = qpc_ms(t_c, qpc(), freq);

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    let t_m = qpc();
    unsafe {
        fo.context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|e| format!("Map: {e}"))?;
    }
    timings.map_sync_ms = qpc_ms(t_m, qpc(), freq);

    let stride = w * 4;
    let mut pixels = vec![0u8; (stride as usize) * (h as usize)];
    let t_r = qpc();
    unsafe {
        for y in 0..h as usize {
            let src = (mapped.pData as *const u8).add(y * mapped.RowPitch as usize);
            let dst = pixels.as_mut_ptr().add(y * stride as usize);
            std::ptr::copy_nonoverlapping(src, dst, stride as usize);
        }
        fo.context.Unmap(&staging, 0);
    }
    timings.cpu_read_ms = qpc_ms(t_r, qpc(), freq);
    timings.total_ms = timings.gpu_copy_ms + timings.map_sync_ms + timings.cpu_read_ms;
    timings.peak_bytes = pixels.len();

    Ok((
        BgraImage {
            width: w,
            height: h,
            stride,
            pixels,
            origin_x: fo.desktop.left + local_x as i32,
            origin_y: fo.desktop.top + local_y as i32,
        },
        timings,
    ))
}

fn create_staging(
    device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
    w: u32,
    h: u32,
) -> Result<ID3D11Texture2D, String> {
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
    let mut tex = None;
    unsafe {
        device
            .CreateTexture2D(&desc, None, Some(&mut tex))
            .map_err(|e| format!("staging: {e}"))?;
    }
    tex.ok_or_else(|| "null staging".into())
}

fn blit_rows(
    dst: &mut [u8],
    dst_stride: u32,
    dst_w: u32,
    dst_h: u32,
    src: &BgraImage,
    ox: i32,
    oy: i32,
) {
    for y in 0..src.height {
        let dy = oy + y as i32;
        if dy < 0 || dy >= dst_h as i32 {
            continue;
        }
        let mut sx0 = 0i32;
        let mut dx0 = ox;
        let mut count = src.width as i32;
        if dx0 < 0 {
            sx0 = -dx0;
            count += dx0;
            dx0 = 0;
        }
        if dx0 + count > dst_w as i32 {
            count = dst_w as i32 - dx0;
        }
        if count <= 0 {
            continue;
        }
        let bytes = (count as usize) * 4;
        let s = (y as usize) * (src.stride as usize) + (sx0 as usize) * 4;
        let d = (dy as usize) * (dst_stride as usize) + (dx0 as usize) * 4;
        dst[d..d + bytes].copy_from_slice(&src.pixels[s..s + bytes]);
    }
}

pub fn write_bgra_bmp(path: &std::path::Path, img: &BgraImage) -> std::io::Result<()> {
    use std::io::Write;
    let row_stride = ((img.width * 4 + 3) / 4) * 4;
    let pixel_size = row_stride * img.height;
    let file_size = 14 + 40 + pixel_size;
    let mut f = std::fs::File::create(path)?;
    f.write_all(b"BM")?;
    f.write_all(&(file_size as u32).to_le_bytes())?;
    f.write_all(&0u32.to_le_bytes())?;
    f.write_all(&54u32.to_le_bytes())?;
    f.write_all(&40u32.to_le_bytes())?;
    f.write_all(&(img.width as i32).to_le_bytes())?;
    f.write_all(&(img.height as i32).to_le_bytes())?; // bottom-up
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&32u16.to_le_bytes())?;
    f.write_all(&0u32.to_le_bytes())?;
    f.write_all(&pixel_size.to_le_bytes())?;
    f.write_all(&0u32.to_le_bytes())?;
    f.write_all(&0u32.to_le_bytes())?;
    f.write_all(&0u32.to_le_bytes())?;
    f.write_all(&0u32.to_le_bytes())?;
    let mut row = vec![0u8; row_stride as usize];
    for y in (0..img.height).rev() {
        let src = (y as usize) * (img.stride as usize);
        let n = (img.width as usize) * 4;
        row[..n].copy_from_slice(&img.pixels[src..src + n]);
        for b in row.iter_mut().take(n).skip(3).step_by(4) {
            *b = 0xFF; // force opaque in BMP
        }
        f.write_all(&row)?;
    }
    Ok(())
}

pub type SelRect = RECT;

/// Recover an all-zero Desktop Duplication buffer before editor windows are shown.
/// Upload the same recovered pixels to the frozen texture used by selection export.
pub fn replace_empty_editor_frame(fo: &FrozenOutput, image: &mut BgraImage) -> Result<(), String> {
    use std::mem::size_of;
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC,
        ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS,
        SRCCOPY,
    };

    let width = image.width as i32;
    let height = image.height as i32;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let screen = GetDC(None);
        if screen.0.is_null() {
            return Err("GetDC desktop failed".into());
        }
        let memory = CreateCompatibleDC(Some(screen));
        if memory.0.is_null() {
            ReleaseDC(None, screen);
            return Err("CreateCompatibleDC failed".into());
        }
        let mut data = std::ptr::null_mut();
        let result = match CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut data, None, 0)
        {
            Ok(bitmap) => {
                let old = SelectObject(memory, bitmap.into());
                let result = BitBlt(
                    memory,
                    0,
                    0,
                    width,
                    height,
                    Some(screen),
                    fo.desktop.left,
                    fo.desktop.top,
                    SRCCOPY | CAPTUREBLT,
                );
                if result.is_ok() {
                    let _ = GdiFlush();
                    std::ptr::copy_nonoverlapping(
                        data.cast::<u8>(),
                        image.pixels.as_mut_ptr(),
                        image.pixels.len(),
                    );
                    fo.context.UpdateSubresource(
                        &fo.texture,
                        0,
                        None,
                        image.pixels.as_ptr().cast(),
                        image.stride,
                        0,
                    );
                }
                SelectObject(memory, old);
                let _ = DeleteObject(bitmap.into());
                result
            }
            Err(error) => Err(error),
        };
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        result.map_err(|e| e.to_string())
    }
}
