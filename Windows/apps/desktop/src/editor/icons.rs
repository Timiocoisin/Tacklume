use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::*;

use super::layout::{CANCEL, ERASER, FINISH, GROUP_STARTS, SERIAL};
use super::soft_layer;
use super::theme::ToolbarTheme;

pub const PANEL_DIAMETER: i32 = ToolbarTheme::PANEL_RADIUS;
pub const ACCENT: u32 = ToolbarTheme::ACCENT;
const DANGER: u32 = ToolbarTheme::DANGER;
const DANGER_HOVER: u32 = ToolbarTheme::DANGER_SOFT;

pub(crate) unsafe fn rounded(
    dc: HDC,
    bounds: RECT,
    diameter: i32,
    fill: u32,
    edge: u32,
    stroke: i32,
) {
    let brush = CreateSolidBrush(COLORREF(fill));
    let pen = CreatePen(PS_SOLID, stroke, COLORREF(edge));
    let old_brush = SelectObject(dc, brush.into());
    let old_pen = SelectObject(dc, pen.into());
    let _ = RoundRect(
        dc,
        bounds.left,
        bounds.top,
        bounds.right,
        bounds.bottom,
        diameter,
        diameter,
    );
    SelectObject(dc, old_pen);
    SelectObject(dc, old_brush);
    let _ = DeleteObject(pen.into());
    let _ = DeleteObject(brush.into());
}

// All symbols use a common 24-unit grid and the same physical stroke.
unsafe fn draw(dc: HDC, button: RECT, index: usize, dpi: u32, color: u32, ellipse: bool) {
    let size = (22 * dpi as i32 + 48) / 96;
    let left = (button.left + button.right - size) / 2;
    let top = (button.top + button.bottom - size) / 2;
    let point = |x: i32, y: i32| POINT {
        x: left + (size * x + 12) / 24,
        y: top + (size * y + 12) / 24,
    };
    let path = |coords: &[(i32, i32)]| {
        let mut points = [POINT::default(); 12];
        for (dst, &(x, y)) in points.iter_mut().zip(coords) {
            *dst = point(x, y);
        }
        let _ = Polyline(dc, &points[..coords.len()]);
    };
    let rect = |x, y, r, b, disc| {
        let a = point(x, y);
        let z = point(r, b);
        if disc {
            let _ = Ellipse(dc, a.x, a.y, z.x, z.y);
        } else {
            let _ = Rectangle(dc, a.x, a.y, z.x, z.y);
        }
    };
    let brush = LOGBRUSH {
        lbStyle: BS_SOLID,
        lbColor: COLORREF(color),
        lbHatch: 0,
    };
    let pen = ExtCreatePen(
        PS_GEOMETRIC | PS_ENDCAP_ROUND | PS_JOIN_ROUND,
        ((dpi * 2 + 48) / 96).max(1),
        &brush,
        None,
    );
    let old_pen = SelectObject(dc, pen.into());
    let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
    if index == ERASER {
        path(&[(3, 14), (13, 4), (21, 12), (13, 20), (9, 20), (3, 14)]);
        path(&[(8, 9), (16, 17)]);
        path(&[(13, 20), (22, 20)]);
    } else if index == SERIAL {
        let old = SelectObject(dc, GetStockObject(NULL_BRUSH));
        let tl = point(3, 3);
        let br = point(21, 21);
        let _ = Ellipse(dc, tl.x, tl.y, br.x, br.y);
        SelectObject(dc, old);
        path(&[(9, 10), (12, 7), (12, 17)]);
        path(&[(9, 17), (15, 17)]);
    } else {
        let index = if index == 0 {
            usize::from(ellipse)
        } else {
            index + usize::from(index < SERIAL)
        };
        match index {
            0 => {
                let start = point(3, 5);
                let end = point(21, 19);
                let radius = (size / 6).max(1);
                let _ = RoundRect(dc, start.x, start.y, end.x, end.y, radius, radius);
            }
            1 => {
                let solid = CreateSolidBrush(COLORREF(color));
                let previous = SelectObject(dc, solid.into());
                rect(4, 4, 20, 20, true);
                SelectObject(dc, previous);
                let _ = DeleteObject(solid.into());
            }
            2 => path(&[(6, 12), (18, 12)]),
            3 => {
                path(&[(7, 17), (17, 7), (10, 7)]);
                path(&[(17, 7), (17, 14)]);
            }
            4 => path(&[
                (4, 20),
                (5, 15),
                (17, 3),
                (21, 7),
                (9, 19),
                (4, 20),
                (5, 15),
                (9, 19),
            ]),
            5 => {
                path(&[
                    (4, 16),
                    (7, 12),
                    (15, 4),
                    (20, 9),
                    (12, 17),
                    (7, 18),
                    (4, 16),
                ]);
                path(&[(4, 21), (20, 21)]);
            }
            6 => {
                path(&[(4, 7), (4, 4), (20, 4), (20, 7)]);
                path(&[(12, 4), (12, 20)]);
                path(&[(8, 20), (16, 20)]);
            }
            7 => {
                rect(3, 3, 21, 21, false);
                for step in [9, 15] {
                    path(&[(step, 3), (step, 21)]);
                    path(&[(3, step), (21, step)]);
                }
            }
            9 | 10 => {
                let flip = |x| if index == 9 { x } else { 24 - x };
                path(&[(flip(4), 11), (flip(9), 6)]);
                path(&[(flip(4), 11), (flip(9), 16)]);
                path(&[
                    (flip(4), 11),
                    (flip(16), 11),
                    (flip(19), 13),
                    (flip(20), 16),
                    (flip(19), 19),
                    (flip(16), 20),
                ]);
            }
            11 => {
                path(&[
                    (10, 3),
                    (20, 13),
                    (15, 13),
                    (12, 18),
                    (6, 12),
                    (11, 9),
                    (10, 3),
                ]);
                path(&[(9, 15), (3, 21)]);
            }
            12 => {
                rect(8, 8, 21, 21, false);
                path(&[(16, 4), (4, 4), (4, 16)]);
            }
            13 => {
                path(&[(12, 3), (12, 15), (8, 11)]);
                path(&[(12, 15), (16, 11)]);
                path(&[(4, 15), (4, 21), (20, 21), (20, 15)]);
            }
            14 => {
                rect(5, 3, 19, 21, false);
                path(&[(12, 7), (12, 17)]);
                path(&[(9, 14), (12, 17), (15, 14)]);
            }
            15 => {
                path(&[(7, 4), (4, 4), (4, 7)]);
                path(&[(17, 4), (20, 4), (20, 7)]);
                path(&[(4, 17), (4, 20), (7, 20)]);
                path(&[(20, 17), (20, 20), (17, 20)]);
                path(&[(8, 16), (12, 7), (16, 16)]);
                path(&[(10, 13), (14, 13)]);
            }
            16 => {
                path(&[(6, 6), (18, 18)]);
                path(&[(18, 6), (6, 18)]);
            }
            17 => path(&[(4, 12), (9, 17), (20, 6)]),
            _ => {}
        }
    }
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    let _ = DeleteObject(pen.into());
}

#[derive(Default)]
pub struct ButtonState {
    pub active: Option<usize>,
    pub ellipse: bool,
    pub hover: Option<usize>,
    pub pressed: Option<usize>,
}

/// Soft-edge Fluent main toolbar (layered + box-filter AA).
pub unsafe fn paint(hwnd: HWND, viewport: RECT, buttons: &[RECT], dpi: u32, state: ButtonState) {
    const ZOOM: i32 = 4;
    let width = viewport.right - viewport.left;
    let height = viewport.bottom - viewport.top;
    let radius = f64::from(crate::editor::layout::scale(PANEL_DIAMETER, dpi)) * 0.5;
    soft_layer::present_layered(
        hwnd,
        width,
        height,
        radius,
        ZOOM,
        ToolbarTheme::PANEL,
        0,
        |dc, zoom| {
            paint_at_scale(dc, buttons, dpi, &state, zoom);
        },
        None,
    );
}

/// Direct DC paint for PrintWindow / tests (no soft window edges).
pub unsafe fn paint_to_dc(dc: HDC, viewport: RECT, buttons: &[RECT], dpi: u32, state: ButtonState) {
    rounded(
        dc,
        viewport,
        crate::editor::layout::scale(PANEL_DIAMETER, dpi),
        ToolbarTheme::PANEL,
        ToolbarTheme::PANEL,
        1,
    );
    paint_at_scale(dc, buttons, dpi, &state, 1);
}

unsafe fn paint_at_scale(dc: HDC, buttons: &[RECT], dpi: u32, state: &ButtonState, zoom: i32) {
    let dip = |v| crate::editor::layout::scale(v, dpi);
    let screen = |r: RECT| RECT {
        left: r.left * zoom,
        top: r.top * zoom,
        right: r.right * zoom,
        bottom: r.bottom * zoom,
    };
    let surface =
        |r, radius, fill, edge| rounded(dc, screen(r), dip(radius) * zoom, fill, edge, zoom.max(1));
    // The layered surface supplies the entire outer face and alpha edge.
    // Only paint internal dividers and controls into it.
    for start in GROUP_STARTS {
        let previous = buttons[..start.min(buttons.len())]
            .iter()
            .rev()
            .find(|rect| rect.left < rect.right);
        if let (Some(previous), Some(next)) = (previous, buttons.get(start)) {
            if previous.top != next.top || next.left <= previous.right {
                continue;
            }
            let x = (previous.right + next.left) / 2;
            let center = (previous.top + previous.bottom) / 2;
            let line = RECT {
                left: x,
                right: x + dip(1).max(1),
                top: center - dip(10),
                bottom: center + dip(10),
            };
            let brush = CreateSolidBrush(COLORREF(ToolbarTheme::DIVIDER));
            let _ = FillRect(dc, &screen(line), brush);
            let _ = DeleteObject(brush.into());
        }
    }

    for (index, &button) in buttons.iter().enumerate() {
        if button.left == button.right {
            continue;
        }
        let active = state.active == Some(index);
        let hover = state.hover == Some(index);
        let pressed = state.pressed == Some(index);
        let (fill, ink) = match (index, active, hover, pressed) {
            (FINISH, _, _, true) => (ToolbarTheme::PRESSED, ToolbarTheme::BLUE),
            (FINISH, _, true, _) => (ToolbarTheme::PRESSED, ToolbarTheme::BLUE),
            (FINISH, _, _, _) => (ToolbarTheme::SELECTED, ToolbarTheme::BLUE),
            (CANCEL, _, true, _) | (CANCEL, _, _, true) => (DANGER_HOVER, DANGER),
            (CANCEL, _, _, _) => (0, DANGER),
            (_, true, _, true) => (ToolbarTheme::PRESSED, ToolbarTheme::BLUE),
            (_, true, _, _) => (ToolbarTheme::SELECTED, ToolbarTheme::BLUE),
            (_, _, _, true) => (ToolbarTheme::PRESSED, ToolbarTheme::INK),
            (_, _, true, _) => (ToolbarTheme::HOVER, ToolbarTheme::INK),
            _ => (0, ToolbarTheme::INK),
        };
        if fill != 0 {
            // Inset face keeps highlight from colliding with the pill outline.
            let face = RECT {
                left: button.left + dip(2),
                top: button.top + dip(2),
                right: button.right - dip(2),
                bottom: button.bottom - dip(2),
            };
            surface(face, ToolbarTheme::BUTTON_RADIUS, fill, fill);
        }
        draw(
            dc,
            screen(button),
            index,
            dpi * zoom as u32,
            ink,
            state.ellipse,
        );
    }
}
