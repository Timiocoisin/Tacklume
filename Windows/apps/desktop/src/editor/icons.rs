use windows::Win32::Foundation::{COLORREF, POINT, RECT};
use windows::Win32::Graphics::Gdi::*;

const PANEL: u32 = 0x00fdfdfd;
const OUTLINE: u32 = 0x00eceae8;
const HISTORY: u32 = 0x00f6f5f3;
const INK: u32 = 0x0024201c;
const BLUE: u32 = 0x00c46518;
pub const PANEL_DIAMETER: i32 = 22;
pub const ACCENT: u32 = 0x00ff9e94;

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
unsafe fn draw(dc: HDC, button: RECT, index: usize, dpi: u32, color: u32) {
    let size = (18 * dpi as i32 + 48) / 96;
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
        ((dpi * 7 + 192) / 384).max(1),
        &brush,
        None,
    );
    let old_pen = SelectObject(dc, pen.into());
    let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
    match index {
        0 => {
            let start = point(3, 5);
            let end = point(21, 19);
            let radius = (size / 6).max(1);
            let _ = RoundRect(dc, start.x, start.y, end.x, end.y, radius, radius);
        }
        1 => rect(3, 5, 21, 19, true),
        2 => path(&[(4, 19), (20, 5)]),
        3 => {
            path(&[(4, 19), (20, 5), (13, 5)]);
            path(&[(20, 5), (20, 12)]);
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
        7 | 8 => {
            let brush = CreateSolidBrush(COLORREF(color));
            let paint = |x, y, right, bottom| {
                let a = point(x, y);
                let b = point(right, bottom);
                let _ = FillRect(
                    dc,
                    &RECT {
                        left: a.x,
                        top: a.y,
                        right: b.x,
                        bottom: b.y,
                    },
                    brush,
                );
            };
            if index == 7 {
                for (x, y) in [
                    (4, 4),
                    (10, 4),
                    (16, 4),
                    (4, 10),
                    (16, 10),
                    (4, 16),
                    (10, 16),
                    (16, 16),
                ] {
                    paint(x, y, x + 4, y + 4);
                }
            } else {
                paint(4, 7, 20, 17);
            }
            let _ = DeleteObject(brush.into());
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
            path(&[(6, 6), (18, 18)]);
            path(&[(18, 6), (6, 18)]);
        }
        15 => path(&[(4, 12), (9, 17), (20, 6)]),
        _ => {}
    }
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    let _ = DeleteObject(pen.into());
}

#[derive(Default)]
pub struct ButtonState {
    pub active: Option<usize>,
    pub hover: Option<usize>,
    pub pressed: Option<usize>,
}

pub unsafe fn paint(dc: HDC, viewport: RECT, buttons: &[RECT], dpi: u32, state: ButtonState) {
    const ZOOM: i32 = 3;
    let width = viewport.right - viewport.left;
    let height = viewport.bottom - viewport.top;
    if width <= 0 || height <= 0 {
        return;
    }
    let buffer = CreateCompatibleDC(Some(dc));
    if buffer.0.is_null() {
        paint_at_scale(dc, viewport, buttons, dpi, &state, 1);
        return;
    }
    let bitmap = CreateCompatibleBitmap(dc, width * ZOOM, height * ZOOM);
    if bitmap.0.is_null() {
        let _ = DeleteDC(buffer);
        paint_at_scale(dc, viewport, buttons, dpi, &state, 1);
        return;
    }

    let previous = SelectObject(buffer, bitmap.into());
    paint_at_scale(buffer, viewport, buttons, dpi, &state, ZOOM);
    let previous_mode = SetStretchBltMode(dc, HALFTONE);
    let _ = SetBrushOrgEx(dc, 0, 0, None);
    let _ = StretchBlt(
        dc,
        0,
        0,
        width,
        height,
        Some(buffer),
        0,
        0,
        width * ZOOM,
        height * ZOOM,
        SRCCOPY,
    );
    if previous_mode != 0 {
        SetStretchBltMode(dc, STRETCH_BLT_MODE(previous_mode));
    }
    SelectObject(buffer, previous);
    let _ = DeleteObject(bitmap.into());
    let _ = DeleteDC(buffer);
}

unsafe fn paint_at_scale(
    dc: HDC,
    viewport: RECT,
    buttons: &[RECT],
    dpi: u32,
    state: &ButtonState,
    zoom: i32,
) {
    let dip = |v| crate::editor::layout::scale(v, dpi);
    let screen = |r: RECT| RECT {
        left: r.left * zoom,
        top: r.top * zoom,
        right: r.right * zoom,
        bottom: r.bottom * zoom,
    };
    let surface =
        |r, radius, fill, edge| rounded(dc, screen(r), dip(radius) * zoom, fill, edge, zoom);
    let inset = |r: RECT, horizontal, vertical| RECT {
        left: r.left + horizontal,
        right: r.right - horizontal,
        top: r.top + vertical,
        bottom: r.bottom - vertical,
    };
    let brush = CreateSolidBrush(COLORREF(OUTLINE));
    let _ = FillRect(dc, &screen(viewport), brush);
    let _ = DeleteObject(brush.into());
    surface(viewport, PANEL_DIAMETER, PANEL, OUTLINE);

    if let (Some(undo), Some(redo)) = (buttons.get(9), buttons.get(10)) {
        if undo.top == redo.top {
            let group = RECT {
                right: redo.right,
                ..*undo
            };
            surface(inset(group, 0, dip(3)), 13, HISTORY, HISTORY);
        } else {
            for button in [undo, redo] {
                surface(inset(*button, 0, dip(3)), 13, HISTORY, HISTORY);
            }
        }
    }

    for (index, &button) in buttons.iter().enumerate() {
        let active = state.active == Some(index);
        let hover = state.hover == Some(index);
        let pressed = state.pressed == Some(index);
        let face = inset(button, dip(1), dip(2));
        let (fill, edge, ink) = match (index, active, hover, pressed) {
            (15, _, _, true) => (0x00f4d6bc, 0x00f4d6bc, BLUE),
            (15, _, true, _) => (0x00ffeadd, 0x00ffeadd, BLUE),
            (15, _, _, _) => (0x00fff2e9, 0x00fff2e9, BLUE),
            (_, true, _, _) => (0x00ffe9d7, 0x00ffe9d7, BLUE),
            (14, _, true, _) => (0x00efebfc, 0x00efebfc, 0x00573da7),
            (_, _, _, true) => (0x00eceae7, 0x00eceae7, INK),
            (_, _, true, _) => (0x00f3f2f0, 0x00f3f2f0, INK),
            _ => (0, 0, INK),
        };
        if fill != 0 {
            surface(face, 13, fill, edge);
        }
        draw(dc, screen(button), index, dpi * zoom as u32, ink);
    }
}
