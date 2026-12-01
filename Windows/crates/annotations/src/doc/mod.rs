//! Non-destructive annotation document. Coordinates = original image pixels (authority).

use std::sync::atomic::{AtomicU64, Ordering};

use crate::timing::fnv1a64;

static NEXT_DOC: AtomicU64 = AtomicU64::new(1);
static NEXT_ANN: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnotationType {
    Rect,
    Ellipse,
    Line,
    Arrow,
    Pen,
    Highlighter,
    Text,
    Mosaic,
    SolidBlock,
    Eraser,
    Serial,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Geometry {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Geometry {
    pub fn normalized(&self) -> (f32, f32, f32, f32) {
        (
            self.x0.min(self.x1),
            self.y0.min(self.y1),
            self.x0.max(self.x1),
            self.y0.max(self.y1),
        )
    }
}

#[derive(Clone, Debug)]
pub struct TextProps {
    pub text: String,
    pub font_family: String,
    pub font_size: f32,
    pub font_weight: u16,
    pub italic: bool,
    pub outline: bool,
    pub background: Option<[u8; 4]>,
    pub text_color: [u8; 4], // BGRA
    pub text_bounds: Geometry,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MosaicEffect {
    #[default]
    Pixelate,
    Blur,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MosaicProps {
    pub region: Geometry,
    pub block_size: u32,
    pub effect: MosaicEffect,
    pub blur_radius: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GeometryPaint {
    #[default]
    Stroke,
    Fill,
    StrokeAndFill,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GeometryDash {
    #[default]
    Solid,
    Dash,
    Dot,
    DashDot,
    DashDotDot,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeometryOptions {
    pub paint: GeometryPaint,
    pub dash: GeometryDash,
    pub corner_radius: f32,
    pub rotation: f32,
    pub start_angle: f32,
    pub sweep_angle: f32,
    pub inner_ratio: f32,
    pub fill_color: [u8; 4],
    pub opacity: f32,
}

impl Default for GeometryOptions {
    fn default() -> Self {
        Self {
            paint: GeometryPaint::Stroke,
            dash: GeometryDash::Solid,
            corner_radius: 0.0,
            rotation: 0.0,
            start_angle: 0.0,
            sweep_angle: 360.0,
            inner_ratio: 0.0,
            fill_color: [246, 130, 59, 120],
            opacity: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ArrowHead {
    #[default]
    Open,
    Outline,
    Solid,
    Notched,
}

impl ArrowHead {
    /// Points in local coordinates from the tip, in units of head length.
    pub fn profile(self) -> &'static [(f32, f32)] {
        match self {
            Self::Open => &[(1.0, -0.48), (0.0, 0.0), (1.0, 0.48)],
            Self::Outline | Self::Solid => &[(1.0, -0.48), (0.0, 0.0), (1.0, 0.48)],
            Self::Notched => &[(1.0, -0.48), (0.0, 0.0), (1.0, 0.48), (0.70, 0.0)],
        }
    }

    pub fn filled(self) -> bool {
        matches!(self, Self::Solid | Self::Notched)
    }

    pub fn shaft_inset(self) -> f32 {
        match self {
            Self::Open => 0.0,
            Self::Outline | Self::Solid => 1.0,
            Self::Notched => 0.70,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HighlighterShape {
    #[default]
    Freehand,
    Line,
    Rectangle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SerialMark {
    pub number: u32,
    pub shape: GeometryPaint,
    pub tip: Option<(f32, f32)>,
}

#[derive(Clone, Debug)]
pub struct AnnotationObject {
    pub annotation_id: u64,
    pub annotation_type: AnnotationType,
    pub geometry: Geometry,
    pub geometry_options: Option<GeometryOptions>,
    pub stroke_color: [u8; 4],
    pub fill_color: [u8; 4],
    pub stroke_width: f32,
    pub opacity: f32,
    pub transform_scale: f32,
    pub z_order: i32,
    pub points: Vec<(f32, f32)>,
    pub text: Option<TextProps>,
    pub serial: Option<SerialMark>,
    pub mosaic: Option<MosaicProps>,
    /// Rect/Ellipse: draw filled interior using `fill_color`.
    pub filled: bool,
    /// Arrow: draw heads at both ends when true.
    pub arrow_double: bool,
    pub arrow_head: ArrowHead,
    pub stroke_dash: GeometryDash,
    pub smooth_pen: bool,
    pub highlighter_shape: HighlighterShape,
    pub highlighter_multiply: bool,
}

impl AnnotationObject {
    pub fn new_shape(ty: AnnotationType, geo: Geometry) -> Self {
        Self {
            annotation_id: NEXT_ANN.fetch_add(1, Ordering::SeqCst),
            annotation_type: ty,
            geometry: geo,
            geometry_options: None,
            stroke_color: [0, 0, 255, 255],
            fill_color: [0, 0, 0, 0],
            stroke_width: 3.0,
            opacity: 1.0,
            transform_scale: 1.0,
            z_order: 0,
            points: Vec::new(),
            text: None,
            serial: None,
            mosaic: None,
            filled: false,
            arrow_double: false,
            arrow_head: ArrowHead::default(),
            stroke_dash: GeometryDash::Solid,
            smooth_pen: true,
            highlighter_shape: HighlighterShape::Freehand,
            highlighter_multiply: false,
        }
    }

    pub fn duplicate(&self) -> Self {
        let mut object = self.clone();
        object.annotation_id = NEXT_ANN.fetch_add(1, Ordering::Relaxed);
        object
    }

    pub fn approx_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.points.len() * 8
            + self
                .text
                .as_ref()
                .map(|t| t.text.len() + t.font_family.len())
                .unwrap_or(0)
    }
}

#[derive(Clone, Debug)]
pub struct AnnotationDocument {
    pub document_id: u64,
    pub image_width: u32,
    pub image_height: u32,
    /// Immutable original BGRA — never mutated by annotations.
    pub original_image: Vec<u8>,
    pub original_hash: u64,
    pub annotations: Vec<AnnotationObject>,
    pub revision: u64,
}

impl AnnotationDocument {
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        assert_eq!(pixels.len(), (width * height * 4) as usize);
        let hash = fnv1a64(&pixels);
        Self {
            document_id: NEXT_DOC.fetch_add(1, Ordering::SeqCst),
            image_width: width,
            image_height: height,
            original_image: pixels,
            original_hash: hash,
            annotations: Vec::new(),
            revision: 0,
        }
    }

    pub fn verify_original_intact(&self) -> bool {
        fnv1a64(&self.original_image) == self.original_hash
            && self.original_image.len() == (self.image_width * self.image_height * 4) as usize
    }

    pub fn annotation_bytes(&self) -> usize {
        self.annotations.iter().map(|a| a.approx_bytes()).sum()
    }

    pub fn find_index(&self, id: u64) -> Option<usize> {
        self.annotations.iter().position(|a| a.annotation_id == id)
    }
}

pub fn make_pattern(kind: &str, w: u32, h: u32) -> Vec<u8> {
    let mut px = vec![0u8; (w * h * 4) as usize];
    match kind {
        "rgb_blocks" => {
            for y in 0..h {
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    let band = x * 5 / w.max(1);
                    let (b, g, r) = match band {
                        0 => (0, 0, 255),
                        1 => (0, 255, 0),
                        2 => (255, 0, 0),
                        3 => (0, 0, 0),
                        _ => (255, 255, 255),
                    };
                    px[i] = b;
                    px[i + 1] = g;
                    px[i + 2] = r;
                    px[i + 3] = 255;
                }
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
                    let v = if edge { 0 } else { 220 };
                    px[i] = v;
                    px[i + 1] = v;
                    px[i + 2] = v;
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
                    px[i + 2] = ((x.wrapping_add(y)) & 255) as u8;
                    px[i + 3] = 255;
                }
            }
        }
    }
    px
}
