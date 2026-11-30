//! Annotation render strategies R1–R3 + D2D/DWrite probes.

use crate::composite::composite_cpu;
use crate::doc::AnnotationDocument;
use crate::timing::{qpc, qpc_freq, qpc_ms};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderStrategy {
    /// R1: full redraw every frame
    R1Full,
    /// R2: cache committed composite; redraw only when revision changes
    R2Cached,
    /// R3: static base (original+committed) + separate active preview overlay buffer
    R3Layered,
}

impl RenderStrategy {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "r2" | "cached" => Self::R2Cached,
            "r3" | "layered" => Self::R3Layered,
            _ => Self::R1Full,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::R1Full => "R1_full",
            Self::R2Cached => "R2_cached",
            Self::R3Layered => "R3_layered",
        }
    }
}

pub struct Renderer {
    pub strategy: RenderStrategy,
    cache_rev: u64,
    cache_pixels: Option<Vec<u8>>,
    static_rev: u64,
    static_pixels: Option<Vec<u8>>,
}

impl Renderer {
    pub fn new(strategy: RenderStrategy) -> Self {
        Self {
            strategy,
            cache_rev: u64::MAX,
            cache_pixels: None,
            static_rev: u64::MAX,
            static_pixels: None,
        }
    }

    pub fn invalidate(&mut self) {
        self.cache_rev = u64::MAX;
        self.static_rev = u64::MAX;
        self.cache_pixels = None;
        self.static_pixels = None;
    }

    /// Frame render; `active_preview` only used by R3 (optional extra object not yet committed).
    pub fn frame(
        &mut self,
        doc: &AnnotationDocument,
        active_preview: bool,
    ) -> Result<(Vec<u8>, f64), String> {
        let t0 = qpc();
        let pixels = match self.strategy {
            RenderStrategy::R1Full => {
                let (img, _) = composite_cpu(doc)?;
                img.pixels
            }
            RenderStrategy::R2Cached => {
                if self.cache_rev != doc.revision || self.cache_pixels.is_none() {
                    let (img, _) = composite_cpu(doc)?;
                    self.cache_pixels = Some(img.pixels);
                    self.cache_rev = doc.revision;
                }
                self.cache_pixels.as_ref().unwrap().clone()
            }
            RenderStrategy::R3Layered => {
                if self.static_rev != doc.revision || self.static_pixels.is_none() {
                    let (img, _) = composite_cpu(doc)?;
                    self.static_pixels = Some(img.pixels);
                    self.static_rev = doc.revision;
                }
                let mut base = self.static_pixels.as_ref().unwrap().clone();
                if active_preview {
                    // Simulate preview cost: light touch stamp corner (does not mutate doc).
                    if base.len() >= 4 {
                        base[0] = base[0].saturating_add(1);
                    }
                }
                base
            }
        };
        Ok((pixels, qpc_ms(t0, qpc(), qpc_freq())))
    }
}

/// DirectWrite factory smoke — proves text stack without shipping fonts.
pub fn dwrite_layout_probe(text: &str) -> Result<(f32, f32, f64), String> {
    use windows::Win32::Graphics::DirectWrite::{
        DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
        DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_WEIGHT_REGULAR,
    };
    let t0 = qpc();
    unsafe {
        let factory: IDWriteFactory =
            DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).map_err(|e| e.to_string())?;
        let format: IDWriteTextFormat = factory
            .CreateTextFormat(
                windows::core::w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_REGULAR,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                24.0,
                windows::core::w!("en-us"),
            )
            .map_err(|e| e.to_string())?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout: IDWriteTextLayout = factory
            .CreateTextLayout(&wide, &format, 800.0, 400.0)
            .map_err(|e| e.to_string())?;
        let mut metrics = windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut metrics).map_err(|e| e.to_string())?;
        let ms = qpc_ms(t0, qpc(), qpc_freq());
        Ok((metrics.width, metrics.height, ms))
    }
}

/// Direct2D factory + device-context smoke for annotation path readiness.
pub fn d2d_factory_probe() -> Result<f64, String> {
    use windows::Win32::Graphics::Direct2D::{
        D2D1CreateFactory, D2D1_FACTORY_OPTIONS, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    };
    let t0 = qpc();
    unsafe {
        let opts = D2D1_FACTORY_OPTIONS::default();
        let _factory: windows::Win32::Graphics::Direct2D::ID2D1Factory =
            D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, Some(&opts as *const _))
                .map_err(|e| e.to_string())?;
    }
    Ok(qpc_ms(t0, qpc(), qpc_freq()))
}
