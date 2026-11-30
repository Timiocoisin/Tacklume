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
