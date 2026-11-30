//! OwnedImage contract — BGRA8, row-major top-down, straight alpha by default.

use crate::timing::fnv1a64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    Bgra8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlphaMode {
    Straight,
    Premultiplied,
    Opaque,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceType {
    CaptureCrop,
    AnnotatedComposite,
    PinOwned,
    Synthetic,
}

#[derive(Clone, Debug)]
pub struct OwnedImage {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub pixel_format: PixelFormat,
    pub alpha_mode: AlphaMode,
    pub pixel_buffer: Vec<u8>,
    pub color_space: String,
    pub source_type: SourceType,
}

impl OwnedImage {
    pub const MAX_DIM: u32 = 16384;

    pub fn from_bgra(
        width: u32,
        height: u32,
        pixels: Vec<u8>,
        source_type: SourceType,
    ) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err("empty image".into());
        }
        if width > Self::MAX_DIM || height > Self::MAX_DIM {
            return Err("dimension too large".into());
        }
        let stride = width
            .checked_mul(4)
            .ok_or_else(|| "stride overflow".to_string())?;
        let expected = (stride as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| "size overflow".to_string())?;
        if pixels.len() != expected {
            return Err(format!(
                "buffer len {} != expected {}",
                pixels.len(),
                expected
            ));
        }
        Ok(Self {
            width,
            height,
            stride,
            pixel_format: PixelFormat::Bgra8,
            alpha_mode: AlphaMode::Straight,
            pixel_buffer: pixels,
            color_space: "sRGB-SDR".into(),
            source_type,
        })
    }

    pub fn hash(&self) -> u64 {
        fnv1a64(&self.pixel_buffer)
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = (y * self.stride + x * 4) as usize;
        Some([
            self.pixel_buffer[i],
            self.pixel_buffer[i + 1],
            self.pixel_buffer[i + 2],
            self.pixel_buffer[i + 3],
        ])
    }

    /// Composite translucent pixels onto opaque background for JPEG (no undefined colors).
    pub fn flatten_on_bg(&self, bg: [u8; 3]) -> OwnedImage {
        let mut out = self.pixel_buffer.clone();
        for y in 0..self.height {
            for x in 0..self.width {
                let i = (y * self.stride + x * 4) as usize;
                let a = out[i + 3] as f32 / 255.0;
                for k in 0..3 {
                    let src = out[i + k] as f32;
                    let dst = bg[k] as f32;
                    out[i + k] = (src * a + dst * (1.0 - a)).round() as u8;
                }
                out[i + 3] = 255;
            }
        }
        OwnedImage {
            alpha_mode: AlphaMode::Opaque,
            pixel_buffer: out,
            source_type: self.source_type,
            ..self.clone()
        }
    }
}

pub fn make_pattern(kind: &str, w: u32, h: u32) -> OwnedImage {
    let mut px = vec![0u8; (w * h * 4) as usize];
    match kind {
        "solid_red" => {
            for i in (0..px.len()).step_by(4) {
                px[i] = 0;
                px[i + 1] = 0;
                px[i + 2] = 255;
                px[i + 3] = 255;
            }
        }
        "checker" => {
            for y in 0..h {
                for x in 0..w {
                    let on = ((x / 8) + (y / 8)) % 2 == 0;
                    let v = if on { 0 } else { 255 };
                    let i = ((y * w + x) * 4) as usize;
                    px[i] = v;
                    px[i + 1] = v;
                    px[i + 2] = v;
                    px[i + 3] = 255;
                }
            }
        }
        "border1" => {
            for y in 0..h {
                for x in 0..w {
                    let edge = x == 0 || y == 0 || x + 1 == w || y + 1 == h;
                    let i = ((y * w + x) * 4) as usize;
                    let v = if edge { 0 } else { 200 };
                    px[i] = v;
                    px[i + 1] = v;
                    px[i + 2] = v;
                    px[i + 3] = 255;
                }
            }
        }
        "alpha_gradient" => {
            for y in 0..h {
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    px[i] = 0;
                    px[i + 1] = 0;
                    px[i + 2] = 255;
                    px[i + 3] = ((x * 255) / w.max(1)) as u8;
                }
            }
        }
        "noise" => {
            let mut s = 0x12345678u32;
            for i in (0..px.len()).step_by(4) {
                s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                px[i] = (s & 255) as u8;
                px[i + 1] = ((s >> 8) & 255) as u8;
                px[i + 2] = ((s >> 16) & 255) as u8;
                px[i + 3] = 255;
            }
        }
        "textish" => {
            for y in 0..h {
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    let on = (x / 3) % 2 == 0 && (y / 12) % 2 == 0;
                    let v = if on { 0 } else { 240 };
                    px[i] = v;
                    px[i + 1] = v;
                    px[i + 2] = v;
                    px[i + 3] = 255;
                }
            }
        }
        "privacy_demo" => {
            // left half "secret" red, right half green
            for y in 0..h {
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    if x < w / 2 {
                        px[i] = 0;
                        px[i + 1] = 0;
                        px[i + 2] = 255;
                    } else {
                        px[i] = 0;
                        px[i + 1] = 255;
                        px[i + 2] = 0;
                    }
                    px[i + 3] = 255;
                }
            }
        }
        _ => {
            for y in 0..h {
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    px[i] = (x & 255) as u8;
                    px[i + 1] = (y & 255) as u8;
                    px[i + 2] = ((x + y) & 255) as u8;
                    px[i + 3] = 255;
                }
            }
        }
    }
    OwnedImage::from_bgra(w, h, px, SourceType::Synthetic).unwrap()
}

/// Apply opaque black privacy block in-place on a clone (final output only).
pub fn apply_solid_block(img: &OwnedImage, x0: u32, y0: u32, x1: u32, y1: u32) -> OwnedImage {
    let mut out = img.clone();
    let x0 = x0.min(img.width);
    let y0 = y0.min(img.height);
    let x1 = x1.min(img.width);
    let y1 = y1.min(img.height);
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * img.stride + x * 4) as usize;
            out.pixel_buffer[i] = 0;
            out.pixel_buffer[i + 1] = 0;
            out.pixel_buffer[i + 2] = 0;
            out.pixel_buffer[i + 3] = 255;
        }
    }
    out.source_type = SourceType::AnnotatedComposite;
    out
}
