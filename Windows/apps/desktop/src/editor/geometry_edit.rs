use tacklume_annotations::doc::{AnnotationObject, AnnotationType, Geometry, GeometryPaint};
use windows::Win32::Foundation::POINT;

type Position = (f32, f32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    Resize(i32, i32),
    Rotate,
    Move,
}

pub struct Drag {
    pub original: AnnotationObject,
    pub grip: Grip,
    cursor: Position,
    pub changed: bool,
}

pub fn at(point: POINT) -> Position {
    (point.x as f32, point.y as f32)
}

pub fn center(bounds: &Geometry) -> Position {
    let (l, t, r, b) = bounds.normalized();
    ((l + r) * 0.5, (t + b) * 0.5)
}

pub fn rotate((x, y): Position, (cx, cy): Position, angle: f32) -> Position {
    let (s, c) = angle.to_radians().sin_cos();
    let (dx, dy) = (x - cx, y - cy);
    (cx + dx * c - dy * s, cy + dx * s + dy * c)
}

pub fn translate(shape: &mut AnnotationObject, dx: f32, dy: f32) {
    shape.geometry.x0 += dx;
    shape.geometry.y0 += dy;
    shape.geometry.x1 += dx;
    shape.geometry.y1 += dy;
}

pub fn handles(shape: &AnnotationObject, spacing: f32) -> Vec<(Grip, Position)> {
    let geometry = &shape.geometry;
    let style = shape.geometry_options.unwrap_or_default();
    let c = center(geometry);
    let (l, t, r, b) = geometry.normalized();
    let turn = |p| rotate(p, c, style.rotation);
    let mut result = Vec::new();
    if !matches!(
        shape.annotation_type,
        AnnotationType::Mosaic | AnnotationType::Eraser
    ) {
        result.push((Grip::Rotate, turn((c.0, t - spacing * 2.4))));
    }
    for (ix, x) in [l, c.0, r].into_iter().enumerate() {
        for (iy, y) in [t, c.1, b].into_iter().enumerate() {
            if ix != 1 || iy != 1 {
                result.push((Grip::Resize(ix as i32 - 1, iy as i32 - 1), turn((x, y))));
            }
        }
    }
    result
}

pub fn grip_at(shape: &AnnotationObject, cursor: Position, tolerance: f32) -> Option<Grip> {
    handles(shape, tolerance)
        .into_iter()
        .filter_map(|(grip, (x, y))| {
            let distance = (x - cursor.0).hypot(y - cursor.1);
            (distance <= tolerance).then_some((grip, distance))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|pair| pair.0)
}

pub fn hit(shape: &AnnotationObject, p: Position, tolerance: f32, selected: bool) -> bool {
    let g = &shape.geometry;
    let style = shape.geometry_options.unwrap_or_default();
    let c = center(g);
    let (x, y) = rotate(p, c, -style.rotation);
    let (l, t, r, b) = g.normalized();
    if selected && x >= l && x <= r && y >= t && y <= b {
        return true;
    }
    let filled = style.paint != GeometryPaint::Stroke;
    if matches!(
        shape.annotation_type,
        AnnotationType::Mosaic | AnnotationType::Eraser
    ) {
        return x >= l - tolerance
            && x <= r + tolerance
            && y >= t - tolerance
            && y <= b + tolerance;
    }
    if shape.annotation_type == AnnotationType::Rect {
        let rx = (r - l) * 0.5;
        let ry = (b - t) * 0.5;
        let rad = style.corner_radius.clamp(0.0, rx.min(ry));
        let dx = (x - c.0).abs() - rx + rad;
        let dy = (y - c.1).abs() - ry + rad;
        let distance = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - rad;
        return distance <= tolerance && (filled || distance >= -tolerance - shape.stroke_width);
    }
    let rx = ((r - l) * 0.5).max(1.0);
    let ry = ((b - t) * 0.5).max(1.0);
    let (dx, dy) = ((x - c.0) / rx, (y - c.1) / ry);
    let radius = dx.hypot(dy);
    let margin = (tolerance + shape.stroke_width) / rx.min(ry);
    let angle = (dy.atan2(dx).to_degrees() - style.start_angle).rem_euclid(360.0);
    let near_start = (360.0 - angle).to_radians() * radius <= margin;
    let near_end = (angle - style.sweep_angle).abs().to_radians() * radius <= margin;
    let angular =
        style.sweep_angle >= 359.99 || angle <= style.sweep_angle || near_start || near_end;
    let radial_edge = style.sweep_angle < 359.99
        && (near_start || near_end || angle.to_radians() * radius <= margin);
    angular
        && radius <= 1.0 + margin
        && radius >= style.inner_ratio - margin
        && (filled
            || radius >= 1.0 - margin
            || (style.inner_ratio > 0.0 && radius <= style.inner_ratio + margin)
            || radial_edge)
}

impl Drag {
    pub fn new(original: AnnotationObject, grip: Grip, cursor: Position) -> Self {
        Self {
            original,
            grip,
            cursor,
            changed: false,
        }
    }

    pub fn preview(&self, cursor: Position, shift: bool, alt: bool) -> AnnotationObject {
        let mut object = self.original.clone();
        let g = &self.original.geometry;
        let c = center(g);
        let original = self.original.geometry_options.unwrap_or_default();
        let mut style = original;
        let (l, t, r, b) = g.normalized();
        let pointer = rotate(cursor, c, -original.rotation);
        let initial = rotate(self.cursor, c, -original.rotation);
        let shift_delta = (pointer.0 - initial.0, pointer.1 - initial.1);
        match self.grip {
            Grip::Move => {
                let (mut dx, mut dy) = (cursor.0 - self.cursor.0, cursor.1 - self.cursor.1);
                if shift {
                    if dx.abs() >= dy.abs() {
                        dy = 0.0;
                    } else {
                        dx = 0.0;
                    }
                }
                translate(&mut object, dx, dy);
            }
            Grip::Rotate => {
                let angle = |p: Position| (p.1 - c.1).atan2(p.0 - c.0).to_degrees();
                let turn = original.rotation + angle(cursor) - angle(self.cursor);
                style.rotation = if shift {
                    (turn / 15.0).round() * 15.0
                } else {
                    turn
                };
                style.rotation = style.rotation.rem_euclid(360.0);
            }
            Grip::Resize(h, v) => {
                let axis = |start: f32, end: f32, direction: i32, delta: f32| {
                    if direction == 0 {
                        return (start, end);
                    }
                    let (moving, fixed) = if direction < 0 {
                        (start + delta, end)
                    } else {
                        (end + delta, start)
                    };
                    let fixed = if alt { fixed - delta } else { fixed };
                    (
                        moving.min(fixed),
                        moving.max(fixed).max(moving.min(fixed) + 2.0),
                    )
                };
                let (mut left, mut right) = axis(l, r, h, shift_delta.0);
                let (mut top, mut bottom) = axis(t, b, v, shift_delta.1);
                if shift && h != 0 && v != 0 {
                    let ratio = (r - l) / (b - t).max(1.0);
                    let w = (right - left).max((bottom - top) * ratio);
                    let height = (w / ratio.max(0.01)).max(2.0);
                    if alt {
                        left = c.0 - w / 2.0;
                        right = c.0 + w / 2.0;
                        top = c.1 - height / 2.0;
                        bottom = c.1 + height / 2.0;
                    } else {
                        if h < 0 {
                            left = right - w;
                        } else {
                            right = left + w;
                        }
                        if v < 0 {
                            top = bottom - height;
                        } else {
                            bottom = top + height;
                        }
                    }
                }
                let next_center = ((left + right) * 0.5, (top + bottom) * 0.5);
                let world = rotate(next_center, c, original.rotation);
                let dx = world.0 - next_center.0;
                let dy = world.1 - next_center.1;
                object.geometry = Geometry {
                    x0: left + dx,
                    y0: top + dy,
                    x1: right + dx,
                    y1: bottom + dy,
                };
            }
        }
        if let Some(mosaic) = &mut object.mosaic {
            mosaic.region = object.geometry.clone();
        } else if object.annotation_type != AnnotationType::Eraser {
            object.geometry_options = Some(style);
        }
        object
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tacklume_annotations::command::History;
    use tacklume_annotations::doc::{AnnotationDocument, GeometryOptions};

    fn rectangle() -> AnnotationObject {
        let mut object = AnnotationObject::new_shape(
            AnnotationType::Rect,
            Geometry {
                x0: 20.0,
                y0: 20.0,
                x1: 120.0,
                y1: 80.0,
            },
        );
        object.geometry_options = Some(GeometryOptions::default());
        object
    }

    #[test]
    fn geometry_rotated_resize_keeps_opposite_handle_and_shift_keeps_ratio() {
        let mut object = rectangle();
        object.geometry_options.as_mut().unwrap().rotation = 36.0;
        let grips = handles(&object, 7.0);
        let original = grips
            .iter()
            .find(|(g, _)| *g == Grip::Resize(1, 1))
            .unwrap()
            .1;
        let fixed = grips
            .iter()
            .find(|(g, _)| *g == Grip::Resize(-1, -1))
            .unwrap()
            .1;
        let drag = Drag::new(object, Grip::Resize(1, 1), original);
        let changed = drag.preview((original.0 + 25.0, original.1 + 20.0), true, false);
        let (l, t, r, b) = changed.geometry.normalized();
        let next = handles(&changed, 7.0)
            .into_iter()
            .find(|(g, _)| *g == Grip::Resize(-1, -1))
            .unwrap()
            .1;
        assert!((next.0 - fixed.0).hypot(next.1 - fixed.1) < 0.001);
        assert!(((r - l) / (b - t) - 100.0 / 60.0).abs() < 0.001);
        assert!(r - l > 100.0 && b - t > 60.0);
    }

    #[test]
    fn geometry_hole_and_outline_hit_testing() {
        let mut shape = rectangle();
        assert!(!hit(&shape, (70.0, 50.0), 2.0, false));
        assert!(hit(&shape, (70.0, 50.0), 2.0, true));
        shape.annotation_type = AnnotationType::Ellipse;
        let style = shape.geometry_options.as_mut().unwrap();
        style.inner_ratio = 0.5;
        style.paint = GeometryPaint::Fill;
        assert!(!hit(&shape, (70.0, 50.0), 2.0, false));
        assert!(hit(&shape, (110.0, 50.0), 2.0, false));
    }

    #[test]
    fn geometry_history_round_trips_order_over_queued_commands() {
        let mut doc = AnnotationDocument::new(1, 1, vec![255; 4]);
        let mut history = History::new();
        let first = rectangle();
        let second = first.duplicate();
        let (a, b) = (first.annotation_id, second.annotation_id);
        history.add(&mut doc, first);
        history.add(&mut doc, second);
        for _ in 0..250 {
            history.reorder(&mut doc, a, 1);
            assert_eq!(doc.annotations[0].annotation_id, b);
            let mut changed = doc.annotations[1].clone();
            translate(&mut changed, 1.0, 2.0);
            history.update(&mut doc, a, changed).unwrap();
            history.undo(&mut doc).unwrap();
            history.undo(&mut doc).unwrap();
            assert_eq!(doc.annotations[0].annotation_id, a);
            assert_eq!(doc.annotations[0].geometry.x0, 20.0);
        }
        history.redo(&mut doc).unwrap();
        assert_eq!(doc.annotations[0].annotation_id, b);
    }
}

#[cfg(test)]
#[test]
fn geometry_selection_only_exposes_resize_and_rotation() {
    for tool in [AnnotationType::Rect, AnnotationType::Ellipse] {
        let object = AnnotationObject::new_shape(
            tool,
            Geometry {
                x0: 50.0,
                y0: 50.0,
                x1: 300.0,
                y1: 250.0,
            },
        );
        let grips = handles(&object, 10.0);
        assert_eq!(grips.len(), 9);
        assert_eq!(
            grips
                .iter()
                .filter(|(grip, _)| matches!(grip, Grip::Resize(..)))
                .count(),
            8
        );
        assert!(grips.iter().any(|(grip, _)| *grip == Grip::Rotate));
    }
}
