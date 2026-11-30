//! PinImage + PinManager — image ownership decoupled from capture session.

use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Foundation::HWND;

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
    /// Window opacity 0.0–1.0 (does not mutate pixels).
    pub opacity: f32,
    pub screen_x: i32,
    pub screen_y: i32,
    pub always_on_top: bool,
    pub click_through: bool,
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
            opacity: 1.0,
            screen_x: x,
            screen_y: y,
            always_on_top: true,
            click_through: false,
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
        let new = (old * factor).clamp(0.1, 8.0);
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

    pub fn set_click_through(&mut self, id: u64, on: bool) -> Result<(), String> {
        let e = self.get_mut(id).ok_or("pin not found")?;
        e.image.click_through = on;
        e.surface.set_click_through(on)?;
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

    pub fn sync_interactive_windows(&mut self) {
        let mut index = 0;
        while index < self.pins.len() {
            if self.pins[index].surface.close_requested() {
                self.pins.remove(index).surface.destroy();
            } else {
                let entry = &mut self.pins[index];
                if let Some((x, y)) = entry.surface.take_moved_position() {
                    entry.image.screen_x = x;
                    entry.image.screen_y = y;
                }
                index += 1;
            }
        }
    }

    pub fn close_all(&mut self) {
        for e in self.pins.drain(..) {
            e.surface.destroy();
        }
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
