use std::collections::HashSet;

use tacklume_annotations::doc::{AnnotationDocument, AnnotationObject, AnnotationType as Tool};
use windows::Win32::Foundation::POINT;

pub const RADII: [i32; 3] = [5, 10, 18];

pub struct EraserStroke {
    pub last: POINT,
    pub ids: HashSet<u64>,
}

impl EraserStroke {
    pub fn new(point: POINT, doc: &AnnotationDocument, radius: f32) -> Self {
        let mut stroke = Self {
            last: point,
            ids: HashSet::new(),
        };
        stroke.extend(point, doc, radius);
        stroke
    }

    pub fn extend(&mut self, point: POINT, doc: &AnnotationDocument, radius: f32) {
        let dx = (point.x - self.last.x) as f32;
        let dy = (point.y - self.last.y) as f32;
        let steps = (dx.hypot(dy) / (radius * 0.5)).ceil().max(1.0) as usize;
        for step in 0..=steps {
            let fraction = step as f32 / steps as f32;
            let sample = (
                self.last.x as f32 + fraction * dx,
                self.last.y as f32 + fraction * dy,
            );
            if let Some(object) = doc
                .annotations
                .iter()
                .rev()
                .find(|object| hits(object, sample, radius))
            {
                self.ids.insert(object.annotation_id);
            }
        }
        self.last = point;
    }
}

fn segment_distance((x, y): (f32, f32), (ax, ay): (f32, f32), (bx, by): (f32, f32)) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    let length_squared = dx * dx + dy * dy;
    let fraction = if length_squared > 0.0 {
        (((x - ax) * dx + (y - ay) * dy) / length_squared).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (x - ax - fraction * dx).hypot(y - ay - fraction * dy)
}

fn hits(object: &AnnotationObject, point: (f32, f32), radius: f32) -> bool {
    if object.geometry_options.is_some() {
        return super::geometry_edit::hit(object, point, radius, false);
    }
    let (x, y) = point;
    let geo = &object.geometry;
    let (left, top, right, bottom) = geo.normalized();
    let tolerance = radius + object.stroke_width * 0.5;
    match object.annotation_type {
        Tool::Line | Tool::Arrow => {
            let start = (geo.x0, geo.y0);
            let end = (geo.x1, geo.y1);
            if segment_distance(point, start, end) <= tolerance {
                return true;
            }
            if object.annotation_type != Tool::Arrow {
                return false;
            }
            let head_hit = |(x0, y0): (f32, f32), (x1, y1): (f32, f32)| {
                let dx = x1 - x0;
                let dy = y1 - y0;
                let length = dx.hypot(dy);
                if length == 0.0 {
                    return false;
                }
                let head = (object.stroke_width * 3.6).max(9.0).min(length * 0.45);
                let (ux, uy) = (dx / length, dy / length);
                let side = head * 0.48;
                [-side, side].into_iter().any(|side| {
                    segment_distance(
                        point,
                        (x1, y1),
                        (x1 - head * ux - side * uy, y1 - head * uy + side * ux),
                    ) <= tolerance
                })
            };
            head_hit(start, end) || (object.arrow_double && head_hit(end, start))
        }
        Tool::Highlighter
            if object.highlighter_shape == tacklume_annotations::doc::HighlighterShape::Line =>
        {
            segment_distance(point, (geo.x0, geo.y0), (geo.x1, geo.y1)) <= tolerance
        }
        Tool::Highlighter
            if object.highlighter_shape
                == tacklume_annotations::doc::HighlighterShape::Rectangle =>
        {
            x >= left - radius && x <= right + radius && y >= top - radius && y <= bottom + radius
        }
        Tool::Mosaic if !object.points.is_empty() => object
            .points
            .windows(2)
            .any(|pair| segment_distance(point, pair[0], pair[1]) <= tolerance),
        Tool::Pen | Tool::Highlighter => {
            if let [only] = object.points.as_slice() {
                segment_distance(point, *only, *only) <= tolerance
            } else {
                object
                    .points
                    .windows(2)
                    .any(|pair| segment_distance(point, pair[0], pair[1]) <= tolerance)
            }
        }
        Tool::Ellipse => {
            let rx = ((right - left) * 0.5).max(0.5);
            let ry = ((bottom - top) * 0.5).max(0.5);
            let dx = x - (left + right) * 0.5;
            let dy = y - (top + bottom) * 0.5;
            let outer = (dx / (rx + tolerance)).hypot(dy / (ry + tolerance));
            let inner = (dx / (rx - tolerance).max(0.5)).hypot(dy / (ry - tolerance).max(0.5));
            outer <= 1.0 && (object.filled || inner >= 1.0 || tolerance >= rx.min(ry))
        }
        _ => {
            let inside = x >= left - tolerance
                && x <= right + tolerance
                && y >= top - tolerance
                && y <= bottom + tolerance;
            let clear_center = object.annotation_type == Tool::Rect
                && !object.filled
                && x > left + tolerance
                && x < right - tolerance
                && y > top + tolerance
                && y < bottom - tolerance;
            inside && !clear_center
        }
    }
}
