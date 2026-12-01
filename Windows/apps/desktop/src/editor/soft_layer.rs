//! Soft rounded layered surfaces — box-filter AA instead of GDI HALFTONE dither / WindowRgn jaggies.
//!
//! Critical: never average cleared black into edge samples. Fill the supersampled buffer with the
//! panel fill color first, then soft-mask alpha. Premultiplying black×alpha is what made the
//! "black sawtooth" fringe on rounded corners.
//!
//! Optional `shadow_pad` expands the layered window around an inset face so elevation reads like
//! a CSS `box-shadow` without CS_DROPSHADOW's jagged region edges.

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct Surface {
    pub dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pub pixels: *mut [u8; 4],
}

impl Surface {
    pub unsafe fn new(reference: HDC, width: i32, height: i32) -> Option<Self> {
        let dc = CreateCompatibleDC(Some(reference));
        if dc.0.is_null() {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(dc);
            return None;
        };
        let previous = SelectObject(dc, bitmap.into());
        Some(Self {
            dc,
            bitmap,
            previous,
            pixels: bits.cast(),
        })
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

fn coverage(x: f64, y: f64, half_w: f64, half_h: f64, radius: f64) -> f64 {
    let corner_x = ((x - half_w).abs() - (half_w - radius)).max(0.0);
    let corner_y = ((y - half_h).abs() - (half_h - radius)).max(0.0);
    (radius + 0.5 - corner_x.hypot(corner_y)).clamp(0.0, 1.0)
}

/// Signed distance outside a rounded rect centered in `width×height` with inset `pad`.
/// Negative = inside face; positive = outside.
fn sd_outside_face(x: f64, y: f64, width: i32, height: i32, pad: f64, radius: f64) -> f64 {
    let left = pad;
    let top = pad;
    let right = f64::from(width) - pad;
    let bottom = f64::from(height) - pad;
    let cx = (left + right) * 0.5;
    let cy = (top + bottom) * 0.5;
    let half_w = (right - left) * 0.5;
    let half_h = (bottom - top) * 0.5;
    let radius = radius.min(half_w.min(half_h));
    let dx = (x - cx).abs() - (half_w - radius);
    let dy = (y - cy).abs() - (half_h - radius);
    let outside = dx.max(0.0).hypot(dy.max(0.0));
    let inside = dx.max(dy).min(0.0);
    outside + inside - radius
}

/// Paint at `zoom`, box-filter downsample, soft-clip to a rounded rect, then present.
/// `fill_bgr` must match the panel face so edge AA never samples black.
/// When `shadow_pad > 0`, the face is inset by that many pixels and a soft tinted shadow
/// fills the margin (frontend-style elevation).
pub unsafe fn present_layered(
    hwnd: HWND,
    width: i32,
    height: i32,
    radius_px: f64,
    zoom: i32,
    fill_bgr: u32,
    shadow_pad: i32,
    paint: impl FnOnce(HDC, i32),
    paint_native: Option<&dyn Fn(HDC)>,
) {
    if width <= 0 || height <= 0 {
        return;
    }
    let screen = GetDC(None);
    if screen.0.is_null() {
        return;
    }
    let Some(source) = Surface::new(screen, width * zoom, height * zoom) else {
        let _ = ReleaseDC(None, screen);
        return;
    };
    let Some(target) = Surface::new(screen, width, height) else {
        let _ = ReleaseDC(None, screen);
        return;
    };
    let _ = ReleaseDC(None, screen);

    let clear = CreateSolidBrush(COLORREF(fill_bgr));
    let _ = FillRect(
        source.dc,
        &RECT {
            left: 0,
            top: 0,
            right: width * zoom,
            bottom: height * zoom,
        },
        clear,
    );
    let _ = DeleteObject(clear.into());
    paint(source.dc, zoom);

    let _ = GdiFlush();
    let stride = (width * zoom) as usize;
    let input = std::slice::from_raw_parts(source.pixels, stride * (height * zoom) as usize);
    let output = std::slice::from_raw_parts_mut(target.pixels, width as usize * height as usize);
    let pad = f64::from(shadow_pad.max(0));
    let face_w = f64::from(width) - pad * 2.0;
    let face_h = f64::from(height) - pad * 2.0;
    let radius = radius_px.min(face_w.min(face_h) * 0.5).max(0.0);
    let half_w = f64::from(width) * 0.5;
    let half_h = f64::from(height) * 0.5;
    let samples = (zoom * zoom) as u32;
    // Tinted slate shadow (craft floor — never pure black).
    let shadow_b = 64u32;
    let shadow_g = 49u32;
    let shadow_r = 36u32;
    let shadow_strength = 0.14f64;

    for (index, pixel) in output.iter_mut().enumerate() {
        let (x, y) = (index % width as usize, index / width as usize);
        let px = x as f64 + 0.5;
        let py = y as f64 + 0.5;

        let face_alpha = if shadow_pad > 0 {
            let sd = sd_outside_face(px, py, width, height, pad, radius);
            (0.5 - sd).clamp(0.0, 1.0)
        } else {
            coverage(px, py, half_w, half_h, radius)
        };

        let shadow_alpha = if shadow_pad > 0 {
            let sd = sd_outside_face(px, py, width, height, pad, radius);
            if sd <= 0.0 {
                0.0
            } else {
                let t = (1.0 - (sd / pad.max(1.0))).clamp(0.0, 1.0);
                t * t * shadow_strength
            }
        } else {
            0.0
        };

        if face_alpha <= 0.001 && shadow_alpha <= 0.001 {
            *pixel = [0, 0, 0, 0];
            continue;
        }

        let block = y * zoom as usize * stride + x * zoom as usize;
        let mut sums = [0u32; 3];
        for sy in 0..zoom as usize {
            for rgb in &input[block + sy * stride..block + sy * stride + zoom as usize] {
                sums[0] += u32::from(rgb[0]);
                sums[1] += u32::from(rgb[1]);
                sums[2] += u32::from(rgb[2]);
            }
        }
        let [b, g, r] = sums.map(|sum| (sum + samples / 2) / samples);

        // Composite: shadow under face (both premultiplied into final).
        let fa = face_alpha;
        let sa = shadow_alpha * (1.0 - fa);
        let out_a = (fa + sa).clamp(0.0, 1.0);
        let out_b = (b as f64 * fa + shadow_b as f64 * sa) / out_a.max(1e-6);
        let out_g = (g as f64 * fa + shadow_g as f64 * sa) / out_a.max(1e-6);
        let out_r = (r as f64 * fa + shadow_r as f64 * sa) / out_a.max(1e-6);
        let alpha = (out_a * 255.0).round() as u32;
        pixel[0] = ((out_b.round() as u32 * alpha + 127) / 255) as u8;
        pixel[1] = ((out_g.round() as u32 * alpha + 127) / 255) as u8;
        pixel[2] = ((out_r.round() as u32 * alpha + 127) / 255) as u8;
        pixel[3] = alpha as u8;
    }

    if let Some(paint_native) = paint_native {
        let alpha: Vec<_> = output.iter().map(|pixel| pixel[3]).collect();
        paint_native(target.dc);
        let _ = GdiFlush();
        for (pixel, alpha) in output.iter_mut().zip(alpha) {
            pixel[3] = alpha;
        }
    }
    #[cfg(test)]
    super::session::ui_evidence::capture_layer(hwnd, width, height, target.pixels);

    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let _ = UpdateLayeredWindow(
        hwnd,
        None,
        None,
        Some(&SIZE {
            cx: width,
            cy: height,
        }),
        Some(target.dc),
        Some(&POINT::default()),
        COLORREF(0),
        Some(&blend),
        ULW_ALPHA,
    );
}

pub unsafe fn force_opaque_rect(pixels: &mut [[u8; 4]], width: i32, rect: RECT) {
    let w = width as usize;
    for y in rect.top.max(0)..rect.bottom {
        for x in rect.left.max(0)..rect.right {
            if let Some(pixel) = pixels.get_mut(y as usize * w + x as usize) {
                pixel[3] = 255;
            }
        }
    }
}
