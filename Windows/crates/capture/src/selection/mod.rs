//! Region selection: drag, move, 8-way resize.

use windows::Win32::Foundation::RECT;

use crate::coordinate::NormRect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitZone {
    None,
    Inside,
    N,
    S,
    E,
    W,
    NE,
    NW,
    SE,
    SW,
}

#[derive(Clone, Debug, Default)]
pub struct SelectionModel {
    pub rect: Option<NormRect>,
    pub dragging: bool,
    pub drag_origin_x: i32,
    pub drag_origin_y: i32,
    pub mode: DragMode,
    pub start_rect: NormRect,
    pub pointer_x: i32,
    pub pointer_y: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DragMode {
    #[default]
    None,
    Creating,
    Moving,
    Resizing(HitZone),
}

const HANDLE: i32 = 6;

impl SelectionModel {
    pub fn begin_create(&mut self, x: i32, y: i32) {
        self.dragging = true;
        self.mode = DragMode::Creating;
        self.drag_origin_x = x;
        self.drag_origin_y = y;
        self.pointer_x = x;
        self.pointer_y = y;
        self.rect = Some(NormRect::from_points(x, y, x, y));
    }

    pub fn begin_adjust(&mut self, x: i32, y: i32, zone: HitZone) {
        if let Some(r) = self.rect {
            self.dragging = true;
            self.drag_origin_x = x;
            self.pointer_x = x;
            self.drag_origin_y = y;
            self.pointer_y = y;
            self.start_rect = r;
            self.mode = match zone {
                HitZone::Inside => DragMode::Moving,
                HitZone::None => DragMode::None,
                z => DragMode::Resizing(z),
            };
        }
    }

    pub fn update_pointer(&mut self, x: i32, y: i32, bounds: RECT) {
        self.pointer_x = x;
        self.pointer_y = y;
        if !self.dragging {
            return;
        }
        match self.mode {
            DragMode::Creating => {
                let r = NormRect::from_points(self.drag_origin_x, self.drag_origin_y, x, y)
                    .clamp_to(bounds);
                self.rect = Some(r);
            }
            DragMode::Moving => {
                let dx = x - self.drag_origin_x;
                let dy = y - self.drag_origin_y;
                let mut r = self.start_rect.offset(dx, dy);
                let w = r.width();
                let h = r.height();
                if r.left < bounds.left {
                    r.left = bounds.left;
                    r.right = bounds.left + w;
                }
                if r.top < bounds.top {
                    r.top = bounds.top;
                    r.bottom = bounds.top + h;
                }
                if r.right > bounds.right {
                    r.right = bounds.right;
                    r.left = bounds.right - w;
                }
                if r.bottom > bounds.bottom {
                    r.bottom = bounds.bottom;
                    r.top = bounds.bottom - h;
                }
                self.rect = Some(r);
            }
            DragMode::Resizing(zone) => {
                let mut r = self.start_rect;
                match zone {
                    HitZone::N | HitZone::NE | HitZone::NW => r.top = y,
                    HitZone::S | HitZone::SE | HitZone::SW => r.bottom = y,
                    _ => {}
                }
                match zone {
                    HitZone::E | HitZone::NE | HitZone::SE => r.right = x,
                    HitZone::W | HitZone::NW | HitZone::SW => r.left = x,
                    _ => {}
                }
                let norm = NormRect::from_points(r.left, r.top, r.right, r.bottom).clamp_to(bounds);
                self.rect = Some(norm);
            }
            DragMode::None => {}
        }
    }

    pub fn nudge(&mut self, dx: i32, dy: i32, shrink: bool, expand: bool, bounds: RECT) {
        let Some(mut rect) = self.rect.filter(|_| !self.dragging) else {
            return;
        };
        if shrink || expand {
            let step = if expand { 1 } else { -1 };
            match (dx, dy) {
                (-1, 0) => rect.left -= step,
                (1, 0) => rect.right += step,
                (0, -1) => rect.top -= step,
                (0, 1) => rect.bottom += step,
                _ => return,
            }
            if rect.width() > 0 && rect.height() > 0 {
                self.rect = Some(rect.clamp_to(bounds));
            }
        } else {
            self.begin_adjust(rect.left, rect.top, HitZone::Inside);
            self.update_pointer(rect.left + dx, rect.top + dy, bounds);
            self.end_drag();
        }
    }

    pub fn scale_center(&mut self, factor: f64, bounds: RECT) {
        let Some(rect) = self.rect.filter(|_| !self.dragging) else {
            return;
        };
        let (cx, cy) = (rect.left + rect.width() / 2, rect.top + rect.height() / 2);
        let axis = |size: i32, center: i32, start: i32, end: i32| {
            let max = (2 * (center - start).min(end - center)).max(size);
            let scaled = (f64::from(size) * factor).round() as i32;
            let size = if factor > 1.0 {
                scaled.max(size + 1)
            } else {
                scaled.min(size - 1)
            }
            .clamp(1, max);
            let lo = (center - size / 2).clamp(start, end - size);
            (lo, lo + size)
        };
        let (left, right) = axis(rect.width(), cx, bounds.left, bounds.right);
        let (top, bottom) = axis(rect.height(), cy, bounds.top, bounds.bottom);
        self.rect = Some(NormRect::from_points(left, top, right, bottom));
    }

    pub fn update_precise_pointer(
        &mut self,
        mut x: i32,
        mut y: i32,
        bounds: RECT,
        shift: bool,
        alt: bool,
    ) {
        if self.mode == DragMode::Moving && shift {
            if (x - self.drag_origin_x).abs() > (y - self.drag_origin_y).abs() {
                y = self.drag_origin_y;
            } else {
                x = self.drag_origin_x;
            }
        }
        if let DragMode::Resizing(zone) = self.mode {
            if shift || alt {
                let start = self.start_rect;
                let west = matches!(zone, HitZone::W | HitZone::NW | HitZone::SW);
                let east = matches!(zone, HitZone::E | HitZone::NE | HitZone::SE);
                let north = matches!(zone, HitZone::N | HitZone::NW | HitZone::NE);
                let south = matches!(zone, HitZone::S | HitZone::SW | HitZone::SE);
                let axis = |pointer: i32, origin: i32, a: i32, b: i32, lower: bool, upper: bool| {
                    let delta = pointer - origin;
                    (
                        a + if lower {
                            delta
                        } else if upper && alt {
                            -delta
                        } else {
                            0
                        },
                        b + if upper {
                            delta
                        } else if lower && alt {
                            -delta
                        } else {
                            0
                        },
                    )
                };
                let (mut left, mut right) =
                    axis(x, self.drag_origin_x, start.left, start.right, west, east);
                let (mut top, mut bottom) =
                    axis(y, self.drag_origin_y, start.top, start.bottom, north, south);
                if shift {
                    let width = f64::from((right - left).abs());
                    let height = f64::from((bottom - top).abs());
                    let desired = match (west || east, north || south) {
                        (true, true) => width.max(height),
                        (true, false) => width,
                        _ => height,
                    }
                    .max(1.0)
                    .min(f64::from(bounds.right - bounds.left))
                    .min(f64::from(bounds.bottom - bounds.top));
                    let width = (desired.round() as i32).max(1);
                    let height = width;
                    let fit =
                        |a: i32, b: i32, low: bool, high: bool, min: i32, max: i32, size: i32| {
                            let center = (a + b) / 2;
                            let origin = if alt || (!low && !high) {
                                center - size / 2
                            } else if low {
                                b - size
                            } else {
                                a
                            };
                            let origin = origin.clamp(min, max - size);
                            (origin, origin + size)
                        };
                    (left, right) = fit(left, right, west, east, bounds.left, bounds.right, width);
                    (top, bottom) =
                        fit(top, bottom, north, south, bounds.top, bounds.bottom, height);
                }
                self.pointer_x = x;
                self.pointer_y = y;
                self.rect = Some(NormRect::from_points(left, top, right, bottom).clamp_to(bounds));
                return;
            }
            let start = self.start_rect;
            if matches!(zone, HitZone::W | HitZone::NW | HitZone::SW) {
                x += start.left - self.drag_origin_x;
            }
            if matches!(zone, HitZone::E | HitZone::NE | HitZone::SE) {
                x += start.right - self.drag_origin_x;
            }
            if matches!(zone, HitZone::N | HitZone::NW | HitZone::NE) {
                y += start.top - self.drag_origin_y;
            }
            if matches!(zone, HitZone::S | HitZone::SW | HitZone::SE) {
                y += start.bottom - self.drag_origin_y;
            }
        }
        self.update_pointer(x, y, bounds);
    }

    pub fn end_drag(&mut self) {
        self.dragging = false;
        self.mode = DragMode::None;
        if let Some(r) = self.rect {
            if r.area() == 0 {
                // Keep 1×1 minimum if user clicked without drag? Spec: zero-area allowed to cancel visually.
                // Leave as-is; confirm will reject area==0.
            }
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> HitZone {
        let Some(r) = self.rect else {
            return HitZone::None;
        };
        let near = |a: i32, b: i32| (a - b).abs() <= HANDLE;
        let on_l = near(x, r.left);
        let on_r = near(x, r.right);
        let on_t = near(y, r.top);
        let on_b = near(y, r.bottom);
        let in_x = x >= r.left - HANDLE && x <= r.right + HANDLE;
        let in_y = y >= r.top - HANDLE && y <= r.bottom + HANDLE;
        if on_t && on_l {
            return HitZone::NW;
        }
        if on_t && on_r {
            return HitZone::NE;
        }
        if on_b && on_l {
            return HitZone::SW;
        }
        if on_b && on_r {
            return HitZone::SE;
        }
        if on_t && in_x {
            return HitZone::N;
        }
        if on_b && in_x {
            return HitZone::S;
        }
        if on_l && in_y {
            return HitZone::W;
        }
        if on_r && in_y {
            return HitZone::E;
        }
        if x >= r.left && x <= r.right && y >= r.top && y <= r.bottom {
            return HitZone::Inside;
        }
        HitZone::None
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod precision_tests {
    use super::*;

    #[test]
    fn pixel_adjustments_and_drag_modifiers() {
        let bounds = RECT {
            left: -200,
            top: 0,
            right: 500,
            bottom: 500,
        };
        let initial = NormRect::from_points(10, 20, 110, 80);
        let mut selection = SelectionModel {
            rect: Some(initial),
            ..Default::default()
        };
        selection.nudge(-1, 0, true, false, bounds);
        assert_eq!(selection.rect.unwrap().left, 11);
        selection.nudge(-1, 0, false, true, bounds);
        assert_eq!(selection.rect.unwrap().to_rect(), initial.to_rect());
        selection.begin_adjust(110, 80, HitZone::SE);
        selection.update_precise_pointer(130, 90, bounds, false, true);
        assert_eq!(
            selection.rect.unwrap().to_rect(),
            NormRect::from_points(-10, 10, 130, 90).to_rect()
        );
        selection.update_precise_pointer(130, 90, bounds, true, false);
        assert_eq!(
            selection.rect.unwrap().width(),
            selection.rect.unwrap().height()
        );
        selection.end_drag();

        selection.rect = Some(initial);
        selection.begin_adjust(25, 25, HitZone::Inside);
        selection.update_precise_pointer(60, 35, bounds, true, false);
        assert_eq!(selection.rect.unwrap().top, initial.top);
        assert_eq!(selection.rect.unwrap().left, initial.left + 35);
    }
}
