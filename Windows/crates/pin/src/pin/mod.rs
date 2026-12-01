//! PinImage + PinManager — image ownership decoupled from capture session.

use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Foundation::HWND;

use crate::action::{PinIoAction, PinPendingAction};
use crate::render::{BackendKind, PinSurface};
use crate::timing::{qpc, qpc_freq, qpc_ms};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
pub struct PinImage {
    // Clone is intentional: tests may snapshot pixel buffers; windows are separate.
    pub pin_id: u64,
    pub image_width: u32,
    pub image_height: u32,
    pub pixel_format: &'static str,
    /// Independent BGRA8 buffer — never a view into a full-desktop freeze.
    pub pixels: Vec<u8>,
    pub original_w: u32,
    pub original_h: u32,
    pub current_scale: f32,
    pub wheel_scale_step: f32,
    /// Window opacity 0.0–1.0 (does not mutate pixels).
    pub opacity: f32,
    pub screen_x: i32,
    pub screen_y: i32,
    pub always_on_top: bool,
    pub locked: bool,
    pub pass_through: bool,
}

impl PinImage {
    pub fn from_bgra(width: u32, height: u32, pixels: Vec<u8>, x: i32, y: i32) -> Self {
        assert_eq!(pixels.len(), (width * height * 4) as usize);
        let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        Self {
            pin_id: id,
            image_width: width,
            image_height: height,
            pixel_format: "BGRA8",
            pixels,
            original_w: width,
            original_h: height,
            current_scale: 1.0,
            wheel_scale_step: 1.12,
            opacity: 1.0,
            screen_x: x,
            screen_y: y,
            always_on_top: true,
            locked: false,
            pass_through: false,
        }
    }

    pub fn display_size(&self) -> (u32, u32) {
        let w = ((self.original_w as f32) * self.current_scale)
            .round()
            .max(1.0) as u32;
        let h = ((self.original_h as f32) * self.current_scale)
            .round()
            .max(1.0) as u32;
        (w, h)
    }

    pub fn set_scale_at_cursor(&mut self, factor: f32, cursor_x: i32, cursor_y: i32) {
        let old = self.current_scale;
        let limit = (32_000_000.0 / (self.original_w as f32 * self.original_h as f32))
            .sqrt()
            .min(5.0);
        let new = (old * factor).clamp(old.min(0.1).min(limit), limit);
        if (new - old).abs() < f32::EPSILON {
            return;
        }
        // Keep cursor-relative point stable (mouse-centered zoom).
        let rel_x = cursor_x - self.screen_x;
        let rel_y = cursor_y - self.screen_y;
        let ratio = new / old;
        self.screen_x = cursor_x - (rel_x as f32 * ratio).round() as i32;
        self.screen_y = cursor_y - (rel_y as f32 * ratio).round() as i32;
        self.current_scale = new;
    }

    pub fn rotate_quarter(&mut self, clockwise: bool) {
        let (width, height) = (self.original_w as usize, self.original_h as usize);
        let (before_w, before_h) = self.display_size();
        let mut pixels = vec![0; self.pixels.len()];
        for y in 0..height {
            for x in 0..width {
                let from = (y * width + x) * 4;
                let (nx, ny) = if clockwise {
                    (height - 1 - y, x)
                } else {
                    (y, width - 1 - x)
                };
                let to = (ny * height + nx) * 4;
                pixels[to..to + 4].copy_from_slice(&self.pixels[from..from + 4]);
            }
        }
        self.pixels = pixels;
        std::mem::swap(&mut self.original_w, &mut self.original_h);
        self.image_width = self.original_w;
        self.image_height = self.original_h;
        let (w, h) = self.display_size();
        self.screen_x = self
            .screen_x
            .saturating_add((before_w as i32 - w as i32) / 2);
        self.screen_y = self
            .screen_y
            .saturating_add((before_h as i32 - h as i32) / 2);
    }

    pub fn reset_scale(&mut self) {
        self.current_scale = 1.0;
    }
}

pub struct PinEntry {
    pub image: PinImage,
    pub surface: PinSurface,
}

pub struct PinManager {
    pub backend: BackendKind,
    pins: Vec<PinEntry>,
}

impl PinManager {
    pub fn new(backend: BackendKind) -> Self {
        Self {
            backend,
            pins: Vec::new(),
        }
    }

    pub fn count(&self) -> usize {
        self.pins.len()
    }

    pub fn ids(&self) -> Vec<u64> {
        self.pins.iter().map(|p| p.image.pin_id).collect()
    }

    pub fn create(&mut self, image: PinImage) -> Result<(u64, f64, f64), String> {
        self.create_styled(image, false)
    }

    pub fn create_interactive(&mut self, image: PinImage) -> Result<(u64, f64, f64), String> {
        self.create_styled(image, true)
    }

    fn create_styled(&mut self, image: PinImage, framed: bool) -> Result<(u64, f64, f64), String> {
        let t0 = qpc();
        let mut surface = PinSurface::create_styled(self.backend, &image, framed)?;
        let create_ms = qpc_ms(t0, qpc(), qpc_freq());
        let t1 = qpc();
        surface.present(&image)?;
        let present_ms = qpc_ms(t1, qpc(), qpc_freq());
        let id = image.pin_id;
        self.pins.push(PinEntry { image, surface });
        Ok((id, create_ms, present_ms))
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut PinEntry> {
        self.pins.iter_mut().find(|p| p.image.pin_id == id)
    }

    pub fn hwnd(&self, id: u64) -> Option<HWND> {
        self.pins
            .iter()
            .find(|p| p.image.pin_id == id)
            .map(|p| p.surface.hwnd())
    }

    pub fn move_by(&mut self, id: u64, dx: i32, dy: i32) -> Result<(), String> {
        let e = self.get_mut(id).ok_or("pin not found")?;
        e.image.screen_x = e.image.screen_x.saturating_add(dx);
        e.image.screen_y = e.image.screen_y.saturating_add(dy);
        e.surface.reposition(&e.image)?;
        Ok(())
    }

    pub fn set_pos(&mut self, id: u64, x: i32, y: i32) -> Result<(), String> {
        let e = self.get_mut(id).ok_or("pin not found")?;
        e.image.screen_x = x;
        e.image.screen_y = y;
        e.surface.reposition(&e.image)?;
        Ok(())
    }

    pub fn scale_at(&mut self, id: u64, factor: f32, cx: i32, cy: i32) -> Result<(), String> {
        let e = self.get_mut(id).ok_or("pin not found")?;
        e.image.set_scale_at_cursor(factor, cx, cy);
        e.surface.present(&e.image)?;
        Ok(())
    }

    pub fn set_opacity(&mut self, id: u64, opacity: f32) -> Result<(), String> {
        let e = self.get_mut(id).ok_or("pin not found")?;
        e.image.opacity = opacity.clamp(0.05, 1.0);
        e.surface.present(&e.image)?;
        Ok(())
    }

    pub fn set_topmost(&mut self, id: u64, on: bool) -> Result<(), String> {
        let e = self.get_mut(id).ok_or("pin not found")?;
        e.image.always_on_top = on;
        e.surface.set_topmost(on)?;
        Ok(())
    }

    pub fn hide(&mut self, id: u64) -> Result<(), String> {
        let e = self.get_mut(id).ok_or("pin not found")?;
        e.surface.hide()?;
        Ok(())
    }

    pub fn show(&mut self, id: u64) -> Result<(), String> {
        let e = self.get_mut(id).ok_or("pin not found")?;
        e.surface.show(&e.image)?;
        Ok(())
    }

    pub fn close(&mut self, id: u64) -> Result<(), String> {
        if let Some(i) = self.pins.iter().position(|p| p.image.pin_id == id) {
            let e = self.pins.remove(i);
            e.surface.destroy();
            Ok(())
        } else {
            Err("pin not found".into())
        }
    }

    pub fn sync_interactive_windows(&mut self) -> Vec<(u64, PinIoAction)> {
        let mut io = Vec::new();
        let mut close_all = false;
        let mut index = 0;
        while index < self.pins.len() {
            let pending = self.pins[index].surface.take_pending();
            if let Some((x, y)) = self.pins[index].surface.take_moved_position() {
                self.pins[index].image.screen_x = x;
                self.pins[index].image.screen_y = y;
            }
            if let Some(action) = pending {
                let id = self.pins[index].image.pin_id;
                match action {
                    PinPendingAction::Close => {
                        self.pins.remove(index).surface.destroy();
                        continue;
                    }
                    PinPendingAction::CloseAll => {
                        close_all = true;
                        break;
                    }
                    PinPendingAction::Hide => {
                        let _ = self.pins[index].surface.hide();
                    }
                    PinPendingAction::ToggleLock => {
                        let entry = &mut self.pins[index];
                        entry.image.locked = !entry.image.locked;
                        entry.surface.sync_interaction(&entry.image);
                    }
                    PinPendingAction::TogglePassThrough => {
                        let entry = &mut self.pins[index];
                        entry.image.pass_through = !entry.image.pass_through;
                        entry.surface.sync_interaction(&entry.image);
                    }
                    PinPendingAction::Rotate(clockwise) => {
                        let entry = &mut self.pins[index];
                        if !entry.image.locked {
                            entry.image.rotate_quarter(clockwise);
                            let _ = entry.surface.present(&entry.image);
                        }
                    }
                    PinPendingAction::ResetScale => {
                        if self.pins[index].image.locked {
                            index += 1;
                            continue;
                        }
                        self.pins[index].image.reset_scale();
                        let image = self.pins[index].image.clone();
                        let _ = self.pins[index].surface.present(&image);
                    }
                    PinPendingAction::SetScale(scale) => {
                        let (cx, cy, factor) = {
                            let e = &self.pins[index];
                            let (cx, cy) = (
                                e.image.screen_x + e.image.display_size().0 as i32 / 2,
                                e.image.screen_y + e.image.display_size().1 as i32 / 2,
                            );
                            let factor =
                                (scale / e.image.current_scale.max(0.01)).clamp(0.02, 50.0);
                            (cx, cy, factor)
                        };
                        self.pins[index].image.set_scale_at_cursor(factor, cx, cy);
                        let image = self.pins[index].image.clone();
                        let _ = self.pins[index].surface.present(&image);
                    }
                    PinPendingAction::SetOpacity(opacity) => {
                        let _ = self.set_opacity(id, opacity);
                    }
                    PinPendingAction::ToggleTopmost => {
                        let on = !self.pins[index].image.always_on_top;
                        let _ = self.set_topmost(id, on);
                    }
                    PinPendingAction::Copy => io.push((id, PinIoAction::Copy)),
                    PinPendingAction::SavePng => io.push((id, PinIoAction::SavePng)),
                    PinPendingAction::SaveJpeg => io.push((id, PinIoAction::SaveJpeg)),
                    PinPendingAction::WheelZoom { zoom_in, cx, cy } => {
                        let step = self.pins[index].image.wheel_scale_step;
                        let factor = if zoom_in { step } else { step.recip() };
                        if !self.pins[index].image.locked {
                            let _ = self.scale_at(id, factor, cx, cy);
                        }
                    }
                    PinPendingAction::WheelOpacity(delta) => {
                        let next = (self.pins[index].image.opacity + delta).clamp(0.05, 1.0);
                        let _ = self.set_opacity(id, next);
                    }
                    PinPendingAction::RestoreDefaults => {
                        {
                            let e = &mut self.pins[index];
                            e.image.reset_scale();
                            e.image.opacity = 1.0;
                            e.image.always_on_top = true;
                            let _ = e.surface.set_topmost(true);
                        }
                        let image = self.pins[index].image.clone();
                        let _ = self.pins[index].surface.present(&image);
                    }
                }
            }
            if self.pins[index].surface.close_requested() {
                self.pins.remove(index).surface.destroy();
                continue;
            }
            index += 1;
        }
        if close_all {
            self.close_all();
            io.push((0, PinIoAction::CloseAll));
        }
        io
    }

    pub fn close_all(&mut self) {
        for e in self.pins.drain(..) {
            e.surface.destroy();
        }
    }

    pub fn hide_all(&mut self) {
        for e in &self.pins {
            let _ = e.surface.hide();
        }
    }

    pub fn show_all(&mut self) {
        for e in &mut self.pins {
            e.image.pass_through = false;
            e.surface.sync_interaction(&e.image);
            let _ = e.surface.show(&e.image);
        }
    }

    pub fn summaries(&self) -> Vec<(u64, String)> {
        self.pins
            .iter()
            .map(|p| {
                let visible = unsafe {
                    windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(p.surface.hwnd())
                        .as_bool()
                };
                let mut text = format!(
                    "贴图 {} · {} × {}",
                    p.image.pin_id, p.image.original_w, p.image.original_h
                );
                for (state, name) in [
                    (!visible, "已隐藏"),
                    (p.image.locked, "锁定"),
                    (p.image.pass_through, "穿透"),
                ] {
                    if state {
                        text.push_str(" · ");
                        text.push_str(name);
                    }
                }
                (p.image.pin_id, text)
            })
            .collect()
    }

    pub fn restore_input(&mut self, id: u64) -> Result<(), String> {
        let e = self.get_mut(id).ok_or("pin not found")?;
        e.image.pass_through = false;
        e.surface.sync_interaction(&e.image);
        e.surface.show(&e.image)
    }

    pub fn owned_image_snapshot(&self, id: u64) -> Option<(u32, u32, Vec<u8>)> {
        self.pins.iter().find(|p| p.image.pin_id == id).map(|p| {
            (
                p.image.original_w,
                p.image.original_h,
                p.image.pixels.clone(),
            )
        })
    }

    /// Bytes held by pin pixel buffers only (not window chrome / GPU driver).
    pub fn owned_pixel_bytes(&self) -> usize {
        self.pins.iter().map(|p| p.image.pixels.len()).sum()
    }

    pub fn pump_once(&self) {
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
        };
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

/// Synthetic RGB/checker patterns for pin pixel tests (independent of desktop).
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
                    let v = if edge { 0 } else { 200 };
                    px[i] = v;
                    px[i + 1] = v;
                    px[i + 2] = if edge { 0 } else { 200 };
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
    px
}

#[cfg(test)]
mod rotation_tests {
    use super::*;
    #[test]
    fn rotates_rectangular_pin_pixels_and_preserves_scale() {
        let mut p = PinImage::from_bgra(
            3,
            2,
            (1..=6).flat_map(|x| [x, 0, 0, 255]).collect(),
            100,
            100,
        );
        p.current_scale = 2.0;
        p.rotate_quarter(true);
        assert_eq!((p.image_width, p.image_height), (2, 3));
        assert_eq!(
            p.pixels.chunks_exact(4).map(|p| p[0]).collect::<Vec<_>>(),
            vec![4, 1, 5, 2, 6, 3]
        );
        assert_eq!(p.current_scale, 2.0);
        p.rotate_quarter(false);
        assert_eq!(
            p.pixels.chunks_exact(4).map(|p| p[0]).collect::<Vec<_>>(),
            vec![1, 2, 3, 4, 5, 6]
        );
        assert_eq!((p.screen_x, p.screen_y), (100, 100));
    }
}
