//! Secondary annotation toolbar.

use crate::editor::attrs::{
    widths_for, AttrStore, FillMode, PropKind, PropLayout, PRESET_COLORS,
};
use crate::editor::icons::rounded;
use crate::editor::layout as toolbar_layout;
use crate::editor::theme::{rgb, ToolbarTheme};
const DANGER_ICON: u32 = ToolbarTheme::DANGER;
use tacklume_annotations::doc::{
    AnnotationType as Tool, GeometryDash, GeometryPaint, MosaicEffect,
};
use tacklume_capture::coordinate::point_in_rect;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const GEOMETRY_DIAMETER: i32 = crate::editor::theme::Radius::BAR;
use super::property_panel::tokens as geo;
const GEOMETRY_INK: u32 = geo::INK;
const GEOMETRY_EDGE: u32 = geo::EDGE;
const GEOMETRY_DIVIDER: u32 = geo::SEPARATOR;
const GEOMETRY_HOVER: u32 = geo::HOVER;
const GEOMETRY_SELECTED: u32 = geo::ACTIVE;
const GEOMETRY_BLUE: u32 = geo::BLUE;

/// Every tool — including the solid block — uses the same single-row bar.
fn uses_compact_bar(_tool: Option<Tool>) -> bool {
    true
}

fn compact_row(available: i32, dpi: u32, tool: Option<Tool>, attrs: &AttrStore) -> PropLayout {
    use PropKind::*;
    let dip = |value| toolbar_layout::scale(value, dpi);
    let color = !matches!(
        tool,
        Some(Tool::Eraser | Tool::Mosaic | Tool::SolidBlock)
    );
    let mut groups = [
        match tool {
            Some(Tool::Eraser) => vec![EraserBrush, EraserRect],
            Some(Tool::Mosaic) => vec![MosaicRect, MosaicBrush],
            Some(Tool::Text) => vec![FontBold, TextItalic, TextOutline, TextBackground],
            Some(Tool::Arrow) => vec![ArrowHead],
            Some(Tool::Pen) => vec![PenSmoothing],
            Some(Tool::Highlighter) => vec![HighlightMode],
            Some(Tool::Serial) => vec![SerialNumber, SerialStyle],
            Some(Tool::SolidBlock) => vec![BlockBlack, BlockWhite, BlockColor(0), BlockColor(4), BlockCustom],
            Some(Tool::Line) => Vec::new(),
            _ => vec![GeoRect, GeoEllipse],
        },
        match tool {
            Some(Tool::Eraser) if attrs.eraser.eraser_rect => Vec::new(),
            Some(Tool::Eraser) => vec![GeoWidth],
            Some(Tool::Mosaic) if attrs.mosaic.mosaic_brush => vec![GeoWidth],
            Some(Tool::Mosaic | Tool::SolidBlock) => Vec::new(),
            Some(Tool::Text) => vec![TextFont, TextSize],
            Some(Tool::Line | Tool::Arrow | Tool::Pen) => vec![GeoDash, GeoWidth],
            Some(Tool::Highlighter | Tool::Serial) => vec![GeoWidth],
            _ => vec![GeoMode, GeoDash, GeoWidth],
        },
        match tool {
            Some(Tool::Mosaic) => vec![MosaicEffect, MosaicStrength],
            _ if color => (0..8)
                .map(Color)
                .chain(std::iter::once(CustomColor))
                .collect(),
            _ => Vec::new(),
        },
        match tool {
            Some(Tool::Eraser) => vec![EraserClear],
            Some(Tool::Mosaic) => Vec::new(),
            Some(Tool::SolidBlock) => vec![Reset],
            Some(Tool::Line | Tool::Text) => vec![Reset],
            Some(Tool::Serial) => Vec::new(),
            _ => vec![GeoOpacity, Reset],
        },
    ];
    let pad = dip(geo::PAD).min((available - 1).max(0) / 2);
    let gap = dip(geo::GAP);
    let group_pad = dip(geo::GROUP_PAD);
    let separator = dip(1).max(1);
    let max_cell = (available - 2 * pad).max(1);
    let width = |kind| {
        dip(match kind {
            GeoWidth | SerialNumber => 48,
            TextFont if available < dip(360) => 84,
            TextFont => 137,
            TextSize => 62,
            MosaicEffect => 90,
            MosaicStrength if available < dip(350) => 85,
            MosaicStrength => 124,
            Color(_) => 23,
            _ => geo::CELL,
        })
        .min(max_cell)
    };
    let total = |groups: &[Vec<PropKind>]| {
        let mut content = 2 * pad;
        let mut first = true;
        for group in groups.iter().filter(|group| !group.is_empty()) {
            if !first {
                content += 2 * group_pad + separator;
            }
            content +=
                group.iter().map(|&kind| width(kind)).sum::<i32>() + (group.len() as i32 - 1) * gap;
            first = false;
        }
        content
    };
    if color && total(&groups) > available {
        // The same presets are available inside the color panel.
        groups[2].retain(|&item| item == CustomColor);
    }
    let mut x = pad;
    let mut y = 0;
    let mut right = x;
    let mut items = Vec::new();
    let mut separators = Vec::new();
    for group in groups.iter().filter(|group| !group.is_empty()) {
        if x > pad {
            if x + 2 * group_pad + separator + width(group[0]) > available - pad {
                y += dip(34);
                x = pad;
            } else {
                x += group_pad;
                separators.push(RECT {
                    left: x,
                    right: x + separator,
                    top: y + dip(10),
                    bottom: y + dip(30),
                });
                x += separator + group_pad;
            }
        }
        for (i, &kind) in group.iter().enumerate() {
            if i != 0 {
                x += gap;
            }
            let w = width(kind);
            if x + w > available - pad && x > pad {
                y += dip(34);
                x = pad;
            }
            items.push((
                kind,
                RECT {
                    left: x,
                    top: y + dip(5),
                    right: x + w,
                    bottom: y + dip(33),
                },
            ));
            x += w;
            right = right.max(x);
        }
    }
    PropLayout {
        window: RECT {
            left: 0,
            top: 0,
            right: right + pad,
            bottom: y + dip(geo::BAR_HEIGHT),
        },
        items,
        separators,
    }
}

pub struct PropsBar {
    pub hwnd: HWND,
    pub layout: PropLayout,
    pub hover: Option<usize>,
}

impl PropsBar {
    pub fn empty() -> Self {
        Self {
            hwnd: HWND::default(),
            layout: PropLayout {
                window: RECT::default(),
                items: Vec::new(),
                separators: Vec::new(),
            },
            hover: None,
        }
    }

    pub unsafe fn hide(&self) {
        if !self.hwnd.0.is_null() {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub unsafe fn reposition(
        &mut self,
        tool: Option<Tool>,
        _anchor_x: i32,
        main_toolbar: RECT,
        monitor: RECT,
        dpi: u32,
        attrs: &AttrStore,
    ) -> Result<(), String> {
        {
            let dpi_scale = |value| toolbar_layout::scale(value, dpi);
            let mut layout = compact_row((monitor.right - monitor.left).max(1), dpi, tool, attrs);
            let width = layout.window.right;
            let height = layout.window.bottom;
            let gap = dpi_scale(ToolbarTheme::BAR_GAP);
            let x = main_toolbar
                .left
                .clamp(monitor.left, (monitor.right - width).max(monitor.left));
            let below = main_toolbar.bottom + gap;
            let above = main_toolbar.top - gap - height;
            let y = if below + height <= monitor.bottom {
                below
            } else {
                above.max(monitor.top)
            };
            layout.window = RECT {
                left: x,
                top: y,
                right: x + width,
                bottom: y + height,
            };
            self.show_layout(layout)
        }
    }

    unsafe fn show_layout(&mut self, layout: PropLayout) -> Result<(), String> {
        self.hover = None;
        self.layout = layout;
        let b = self.layout.window;
        SetWindowPos(
            self.hwnd,
            Some(HWND_TOPMOST),
            b.left,
            b.top,
            b.right - b.left,
            b.bottom - b.top,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
        .map_err(|e| e.to_string())?;
        let _ = InvalidateRect(Some(self.hwnd), None, false);
        Ok(())
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<usize> {
        self.layout
            .items
            .iter()
            .position(|(_, r)| point_in_rect(x, y, r))
    }
}

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut [u8; 4],
}

impl Surface {
    unsafe fn new(reference: HDC, width: i32, height: i32) -> Option<Self> {
        let dc = CreateCompatibleDC(Some(reference));
        if dc.0.is_null() {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(dc);
            return None;
        };
        let previous = SelectObject(dc, bitmap.into());
        Some(Self {
            dc,
            bitmap,
            previous,
            pixels: bits.cast(),
        })
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

pub unsafe fn paint_props(
    hwnd: HWND,
    dc: HDC,
    client: RECT,
    tool: Option<Tool>,
    attrs: &AttrStore,
    layout: &PropLayout,
    dpi: u32,
    hover: Option<usize>,
    pressed: Option<usize>,
) {
    const ZOOM: i32 = 4;
    let width = client.right - client.left;
    let height = client.bottom - client.top;
    if width <= 0 || height <= 0 {
        return;
    }
    let Some(source) = Surface::new(dc, width * ZOOM, height * ZOOM) else {
        return;
    };
    let Some(target) = Surface::new(dc, width, height) else {
        return;
    };
    // Seed with panel face so soft-edge AA never averages cleared black.
    let seed = CreateSolidBrush(COLORREF(geo::PAPER));
    let _ = FillRect(
        source.dc,
        &RECT {
            left: 0,
            top: 0,
            right: width * ZOOM,
            bottom: height * ZOOM,
        },
        seed,
    );
    let _ = DeleteObject(seed.into());
    paint_props_at(
        source.dc, client, tool, attrs, layout, dpi, hover, pressed, ZOOM,
    );

    // Read the supersampled DIB directly. An area average avoids GDI's HALFTONE
    // dither on thin, low-contrast outlines.
    let _ = GdiFlush();
    let stride = (width * ZOOM) as usize;
    let input = std::slice::from_raw_parts(source.pixels, stride * (height * ZOOM) as usize);
    let output = std::slice::from_raw_parts_mut(target.pixels, width as usize * height as usize);
    let diameter = GEOMETRY_DIAMETER;
    let radius = (f64::from(toolbar_layout::scale(diameter, dpi)) * 0.5)
        .min(f64::from(width.min(height)) * 0.5);
    let half_width = f64::from(width) * 0.5;
    let half_height = f64::from(height) * 0.5;
    for (index, pixel) in output.iter_mut().enumerate() {
        let (x, y) = (index % width as usize, index / width as usize);
        let corner_x = ((x as f64 + 0.5 - half_width).abs() - (half_width - radius)).max(0.0);
        let corner_y = ((y as f64 + 0.5 - half_height).abs() - (half_height - radius)).max(0.0);
        let alpha =
            ((radius + 0.5 - corner_x.hypot(corner_y)).clamp(0.0, 1.0) * 255.0).round() as u32;
        if alpha == 0 {
            *pixel = [0, 0, 0, 0];
            continue;
        }
        let block = y * ZOOM as usize * stride + x * ZOOM as usize;
        let mut sums = [0u32; 3];
        for sy in 0..ZOOM as usize {
            for rgb in &input[block + sy * stride..block + sy * stride + ZOOM as usize] {
                for channel in 0..3 {
                    sums[channel] += u32::from(rgb[channel]);
                }
            }
        }
        let samples = (ZOOM * ZOOM) as u32;
        for channel in 0..3 {
            let sample = (sums[channel] + samples / 2) / samples;
            pixel[channel] = ((sample * alpha + 127) / 255) as u8;
        }
        pixel[3] = alpha as u8;
    }
    {
        let attrs = attrs.get(tool.unwrap_or(Tool::Rect));
        draw_geometry_numbers(target.dc, layout, attrs, dpi);
        if matches!(tool, Some(Tool::Text | Tool::Mosaic)) {
            draw_text_toolbar_fields(target.dc, client, layout, attrs, dpi);
        }
        let _ = GdiFlush();
        // GDI can clear alpha on glyph pixels. The text cells are fully opaque
        // and never touch the transparent edge of the panel.
        let output =
            std::slice::from_raw_parts_mut(target.pixels, width as usize * height as usize);
        for (kind, rect) in &layout.items {
            if matches!(
                kind,
                PropKind::SerialNumber
                    | PropKind::GeoWidth
                    | PropKind::TextFont
                    | PropKind::TextSize
                    | PropKind::MosaicEffect
            ) {
                for y in rect.top..rect.bottom {
                    for x in rect.left..rect.right {
                        output[y as usize * width as usize + x as usize][3] = 255;
                    }
                }
            }
        }
    }
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    if let Err(error) = UpdateLayeredWindow(
        hwnd,
        None,
        None,
        Some(&SIZE {
            cx: width,
            cy: height,
        }),
        Some(target.dc),
        Some(&POINT::default()),
        COLORREF(0),
        Some(&blend),
        ULW_ALPHA,
    ) {
        eprintln!("annotation property toolbar: {error}");
    } else {
        #[cfg(test)]
        super::session::ui_evidence::capture_layer(hwnd, width, height, target.pixels);
    }
}

unsafe fn paint_props_at(
    dc: HDC,
    client: RECT,
    tool: Option<Tool>,
    attrs: &AttrStore,
    layout: &PropLayout,
    dpi: u32,
    hover: Option<usize>,
    pressed: Option<usize>,
    zoom: i32,
) {
    let dip = |v| toolbar_layout::scale(v, dpi);
    let screen = |r: RECT| RECT {
        left: r.left * zoom,
        top: r.top * zoom,
        right: r.right * zoom,
        bottom: r.bottom * zoom,
    };
    let surface =
        |r, radius, fill, edge| rounded(dc, screen(r), dip(radius) * zoom, fill, edge, zoom.max(1));

    if zoom == 1 {
        let face = geo::PAPER;
        surface(client, GEOMETRY_DIAMETER, face, face);
    }
    if !layout.separators.is_empty() {
        let brush = CreateSolidBrush(COLORREF(GEOMETRY_DIVIDER));
        for &divider in &layout.separators {
            let _ = FillRect(dc, &screen(divider), brush);
        }
        let _ = DeleteObject(brush.into());
    }

    let a = attrs.get(tool.unwrap_or(Tool::Rect));
    for (i, (kind, rect)) in layout.items.iter().enumerate() {
        let selected = tool.is_some_and(|tool| is_selected(tool, a, *kind));
        let down = pressed == Some(i);
        let hot = hover == Some(i);
        let is_color = matches!(kind, PropKind::Color(_));
        if matches!(
            kind,
            PropKind::TextFont | PropKind::TextSize | PropKind::MosaicEffect
        ) {
            let fill = if down {
                ToolbarTheme::PRESSED
            } else if hot {
                ToolbarTheme::HOVER
            } else {
                geo::PAPER
            };
            let has_icon =
                *kind != PropKind::MosaicEffect && text_control_has_icon(*kind, *rect, dpi);
            let mut pill = *rect;
            pill.top += dip(2);
            pill.bottom -= dip(2);
            if has_icon {
                pill.left += dip(27);
            }
            surface(pill, 9, fill, GEOMETRY_EDGE);
            let frame = screen(*rect);
            let unit = dpi * zoom as u32;
            let x = frame.right - toolbar_layout::scale(12, unit);
            let y = (frame.top + frame.bottom) / 2;
            draw_paths(
                dc,
                x,
                y,
                unit,
                ToolbarTheme::INK_MUTED,
                &[&[(-3, -1), (0, 2), (3, -1)]],
            );
            if has_icon {
                let icon_x = frame.left + toolbar_layout::scale(10, unit);
                if *kind == PropKind::TextFont {
                    draw_paths(
                        dc,
                        icon_x,
                        y,
                        unit,
                        GEOMETRY_INK,
                        &[
                            &[(-7, -4), (-7, -7), (7, -7), (7, -4)],
                            &[(0, -7), (0, 7)],
                            &[(-3, 7), (3, 7)],
                        ],
                    );
                } else {
                    draw_paths(
                        dc,
                        icon_x,
                        y,
                        unit,
                        GEOMETRY_INK,
                        &[
                            &[(-8, 6), (-4, -6), (0, 6)],
                            &[(-7, 2), (-1, 2)],
                            &[(5, -6), (5, 6)],
                            &[(2, -3), (5, -6), (8, -3)],
                            &[(2, 3), (5, 6), (8, 3)],
                        ],
                    );
                }
            }
            continue;
        }
        if !is_color && (selected || hot || down) {
            let fill = if down {
                ToolbarTheme::PRESSED
            } else if *kind == PropKind::EraserClear {
                ToolbarTheme::DANGER_SOFT
            } else if selected {
                GEOMETRY_SELECTED
            } else {
                GEOMETRY_HOVER
            };
            let face = RECT {
                left: rect.left + dip(1),
                top: rect.top + dip(2),
                right: rect.right - dip(1),
                bottom: rect.bottom - dip(2),
            };
            surface(face, ToolbarTheme::BUTTON_RADIUS, fill, fill);
        }
        if matches!(
            kind,
            PropKind::GeoWidth | PropKind::TextSize | PropKind::SerialNumber
        ) {
            if *kind == PropKind::GeoWidth {
                draw_geometry_number_icon(dc, screen(*rect), dpi * zoom as u32);
            }
            continue;
        }
        draw_prop(
            dc,
            screen(*rect),
            a,
            *kind,
            tool,
            dpi * zoom as u32,
            zoom,
            selected,
        );
    }
}

unsafe fn draw_geometry_numbers(
    dc: HDC,
    layout: &PropLayout,
    attrs: &crate::editor::attrs::ToolAttrs,
    dpi: u32,
) {
    for (kind, rect) in &layout.items {
        let mut text = *rect;
        let label = match kind {
            PropKind::SerialNumber => format!("{}", attrs.serial_number),
            PropKind::GeoWidth => format!("{:.0}", attrs.stroke_width),
            _ => continue,
        };
        if *kind == PropKind::GeoWidth {
            text.left += toolbar_layout::scale(20, dpi);
        }
        text.right -= toolbar_layout::scale(2, dpi);
        let color = if *kind == PropKind::GeoWidth && attrs.geometry.paint == GeometryPaint::Fill {
            ToolbarTheme::INK_MUTED
        } else {
            GEOMETRY_INK
        };
        label_sized(dc, text, &label, dpi, 12, 500, color);
    }
}

fn text_control_has_icon(kind: PropKind, rect: RECT, dpi: u32) -> bool {
    let minimum = if kind == PropKind::TextFont { 120 } else { 65 };
    rect.right - rect.left >= toolbar_layout::scale(minimum, dpi)
}

unsafe fn draw_text_toolbar_fields(
    dc: HDC,
    bounds: RECT,
    layout: &PropLayout,
    attrs: &crate::editor::attrs::ToolAttrs,
    dpi: u32,
) {
    thread_local! {
        static TEXT: std::cell::RefCell<Option<(u32, super::renderer::PanelText)>> =
            const { std::cell::RefCell::new(None) };
    }
    let dip = |value| toolbar_layout::scale(value, dpi);
    let labels: Vec<_> = layout
        .items
        .iter()
        .filter_map(|(kind, rect)| {
            let label = match kind {
                PropKind::TextFont
                    if attrs.font_family == "Times New Roman"
                        && rect.right - rect.left < dip(112) =>
                {
                    "Times".into()
                }
                PropKind::TextFont => attrs.font_label.clone(),
                PropKind::TextSize => format!("{:.0}", attrs.font_size),
                PropKind::MosaicEffect => match attrs.mosaic_effect {
                    MosaicEffect::Pixelate => "马赛克",
                    MosaicEffect::Blur => "模糊",
                }
                .into(),
                _ => return None,
            };
            let rect = RECT {
                left: rect.left
                    + dip(
                        if *kind != PropKind::MosaicEffect
                            && text_control_has_icon(*kind, *rect, dpi)
                        {
                            37
                        } else {
                            9
                        },
                    ),
                right: rect.right - dip(21),
                ..*rect
            };
            Some((rect, label, GEOMETRY_INK, DT_LEFT))
        })
        .collect();
    let drawn = TEXT.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.as_ref().is_none_or(|(current, _)| *current != dpi) {
            *cache = super::renderer::PanelText::new(dpi)
                .ok()
                .map(|text| (dpi, text));
        }
        cache
            .as_ref()
            .is_some_and(|(_, text)| text.paint(dc, bounds, &labels).is_ok())
    });
    if !drawn {
        for (rect, label, color, _) in labels {
            label_sized(dc, rect, &label, dpi, 12, 400, color);
        }
    }
}

unsafe fn draw_geometry_number_icon(dc: HDC, rect: RECT, dpi: u32) {
    let dip = |n| toolbar_layout::scale(n, dpi);
    let center = (rect.top + rect.bottom) / 2;
    let x = rect.left + dip(9);
    draw_paths(
        dc,
        x,
        center,
        dpi,
        GEOMETRY_INK,
        &[&[(-6, -4), (6, -4)], &[(-6, 0), (6, 0)], &[(-6, 4), (6, 4)]],
    );
}

fn is_selected(tool: Tool, a: &crate::editor::attrs::ToolAttrs, kind: PropKind) -> bool {
    match kind {
        PropKind::PenSmoothing => a.smooth_pen,
        PropKind::EraserRect => a.eraser_rect,
        PropKind::EraserBrush => !a.eraser_rect,
        PropKind::MosaicRect => !a.mosaic_brush,
        PropKind::MosaicBrush => a.mosaic_brush,
        PropKind::GeoRect => tool == Tool::Rect,
        PropKind::GeoEllipse => tool == Tool::Ellipse,
        PropKind::Color(i) => a.color[..3] == PRESET_COLORS[i][..3],
        PropKind::Width(i) => {
            let w = widths_for(tool);
            (a.stroke_width - w[i]).abs() < 0.01
        }
        PropKind::FillStroke => a.fill_mode == FillMode::Stroke,
        PropKind::FillSolid => a.fill_mode == FillMode::Filled,
        PropKind::FontSize(i) => (a.font_size - crate::editor::attrs::FONT_SIZES[i]).abs() < 0.01,
        PropKind::FontRegular => a.font_weight < 600,
        PropKind::FontBold => a.font_weight >= 600,
        PropKind::TextItalic => a.text_italic,
        PropKind::TextOutline => a.text_outline,
        PropKind::TextBackground => a.text_background,
        PropKind::HlAlpha(i) => {
            (a.geometry.opacity - crate::editor::attrs::HIGHLIGHTER_ALPHAS[i]).abs() < 0.01
        }
        PropKind::Mosaic(i) => a.mosaic_block == crate::editor::attrs::MOSAIC_BLOCKS[i],
        PropKind::BlockBlack => {
            a.block_color == [40, 40, 40, 255] || a.block_color == [0, 0, 0, 255]
        }
        PropKind::BlockWhite => a.block_color == [255, 255, 255, 255],
        PropKind::BlockColor(i) => a.block_color == PRESET_COLORS[i],
        PropKind::FillAlpha(i) => {
            a.fill_mode == FillMode::Filled
                && a.fill_color[3] == crate::editor::attrs::FILL_ALPHAS[i]
        }
        _ => false,
    }
}

unsafe fn label_text(dc: HDC, rect: RECT, text: &str, dpi: u32, weight: i32, color: u32) {
    label_sized(dc, rect, text, dpi, 11, weight, color);
}

unsafe fn label_sized(
    dc: HDC,
    rect: RECT,
    text: &str,
    dpi: u32,
    size: i32,
    weight: i32,
    color: u32,
) {
    let font = super::theme::font(size, weight, dpi);
    let old = SelectObject(dc, font.into());
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, COLORREF(color));
    let mut label: Vec<u16> = text.encode_utf16().collect();
    let mut bounds = rect;
    DrawTextW(
        dc,
        &mut label,
        &mut bounds,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SelectObject(dc, old);
    let _ = DeleteObject(font.into());
}

unsafe fn draw_prop(
    dc: HDC,
    rect: RECT,
    attrs: &crate::editor::attrs::ToolAttrs,
    kind: PropKind,
    tool: Option<Tool>,
    dpi: u32,
    zoom: i32,
    selected: bool,
) {
    let cx = (rect.left + rect.right) / 2;
    let cy = (rect.top + rect.bottom) / 2;
    let dip = |value| toolbar_layout::scale(value, dpi);
    let ink = match (uses_compact_bar(tool), selected) {
        (true, true) => GEOMETRY_BLUE,
        (true, false) => GEOMETRY_INK,
        (false, true) => ToolbarTheme::BLUE,
        (false, false) => ToolbarTheme::INK,
    };
    match kind {
        PropKind::GeoSample => draw_paths(
            dc,
            cx,
            cy,
            dpi,
            ink,
            &[
                &[(-6, 6), (-4, 1), (1, -4), (4, -1), (-1, 4), (-6, 6)],
                &[(-1, -4), (3, -7), (7, -3), (4, 0)],
            ],
        ),
        PropKind::GeoAlpha => {
            let radius = dip(7);
            let pen = CreatePen(PS_SOLID, zoom.max(1), COLORREF(ink));
            let old_pen = SelectObject(dc, pen.into());
            let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
            let _ = Ellipse(dc, cx - radius, cy - radius, cx + radius, cy + radius);
            let solid = CreateSolidBrush(COLORREF(ink));
            SelectObject(dc, solid.into());
            let _ = Pie(
                dc,
                cx - radius,
                cy - radius,
                cx + radius,
                cy + radius,
                cx,
                cy - radius,
                cx,
                cy + radius,
            );
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);
            let _ = DeleteObject(pen.into());
            let _ = DeleteObject(solid.into());
        }
        PropKind::GeoRect | PropKind::GeoEllipse => {
            let pen = CreatePen(PS_SOLID, dip(2).max(1), COLORREF(ink));
            let old_pen = SelectObject(dc, pen.into());
            let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
            let (x, y) = (dip(7), dip(6));
            if kind == PropKind::GeoRect {
                let _ = RoundRect(dc, cx - x, cy - y, cx + x, cy + y, dip(3), dip(3));
            } else {
                let _ = Ellipse(dc, cx - x, cy - y, cx + x, cy + y);
            }
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);
            let _ = DeleteObject(pen.into());
        }
        PropKind::SerialNumber => {}
        PropKind::SerialStyle => {
            let u = dip(8);
            let r = RECT {
                left: cx - u,
                top: cy - u,
                right: cx + u,
                bottom: cy + u,
            };
            let color = if attrs.geometry.paint == GeometryPaint::Stroke {
                geo::PAPER
            } else {
                GEOMETRY_BLUE
            };
            rounded(
                dc,
                r,
                if attrs.geometry.paint == GeometryPaint::StrokeAndFill {
                    dip(6)
                } else {
                    2 * u
                },
                color,
                GEOMETRY_BLUE,
                zoom,
            );
        }
        PropKind::GeoWidth => label_text(
            dc,
            rect,
            &format!("{:.0} px", attrs.stroke_width),
            dpi,
            600,
            ink,
        ),
        PropKind::GeoOpacity => {
            let radius = dip(8);
            let pen = CreatePen(PS_SOLID, zoom.max(1), COLORREF(ink));
            let old = SelectObject(dc, pen.into());
            let brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
            let _ = Ellipse(dc, cx - radius, cy - radius, cx + radius, cy + radius);
            let solid = CreateSolidBrush(COLORREF(ink));
            SelectObject(dc, solid.into());
            let _ = Pie(
                dc,
                cx - radius,
                cy - radius,
                cx + radius,
                cy + radius,
                cx,
                cy - radius,
                cx,
                cy + radius,
            );
            SelectObject(dc, brush);
            SelectObject(dc, old);
            let _ = DeleteObject(solid.into());
            let _ = DeleteObject(pen.into());
        }
        PropKind::GeoMore => {
            let radius = dip(1).max(1);
            for offset in [-6i32, 0, 6] {
                let x = cx + offset.signum() * dip(i32::abs(offset));
                rounded(
                    dc,
                    RECT {
                        left: x - radius,
                        right: x + radius + 1,
                        top: cy - radius,
                        bottom: cy + radius + 1,
                    },
                    radius * 2,
                    GEOMETRY_INK,
                    GEOMETRY_INK,
                    1,
                );
            }
        }
        PropKind::GeoMode => {
            let r = RECT {
                left: cx - dip(8),
                right: cx + dip(8),
                top: cy - dip(7),
                bottom: cy + dip(7),
            };
            let color = GEOMETRY_INK;
            let fill = match attrs.geometry.paint {
                GeometryPaint::Stroke => geo::PAPER,
                GeometryPaint::Fill => color,
                GeometryPaint::StrokeAndFill => geo::ACTIVE,
            };
            rounded(dc, r, dip(5), fill, color, zoom.max(1));
            if attrs.geometry.paint == GeometryPaint::StrokeAndFill {
                draw_paths(dc, cx, cy, dpi, GEOMETRY_BLUE, &[&[(-4, 2), (4, 2)]]);
            }
        }
        PropKind::GeoDash => {
            let ink = if attrs.geometry.paint == GeometryPaint::Fill {
                ToolbarTheme::INK_MUTED
            } else {
                GEOMETRY_INK
            };
            let runs: &[(i32, i32)] = match attrs.geometry.dash {
                GeometryDash::Solid => &[(-9, 9)],
                GeometryDash::Dash => &[(-9, -5), (-2, 2), (5, 9)],
                GeometryDash::Dot => &[(-9, -8), (-5, -4), (-1, 0), (3, 4), (7, 8)],
                GeometryDash::DashDot => &[(-9, -4), (-1, 0), (3, 8)],
                GeometryDash::DashDotDot => &[(-9, -4), (-1, 0), (3, 4), (7, 8)],
            };
            for &(l, r) in runs {
                draw_paths(dc, cx, cy, dpi, ink, &[&[(l, 0), (r, 0)]]);
            }
        }
        PropKind::GeoFillColor => {
            let [b, g, r, _] = attrs.geometry.fill_color;
            let rad = dip(7);
            rounded(
                dc,
                RECT {
                    left: cx - rad,
                    top: cy - rad,
                    right: cx + rad,
                    bottom: cy + rad,
                },
                dip(5),
                rgb(r, g, b),
                ToolbarTheme::OUTLINE,
                zoom.max(1),
            );
        }
        PropKind::Color(i) => {
            let [b, g, r, _] = PRESET_COLORS[i];
            let color = u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16);
            if uses_compact_bar(tool) {
                let square = |r| RECT {
                    left: cx - dip(r),
                    top: cy - dip(r),
                    right: cx + dip(r),
                    bottom: cy + dip(r),
                };
                if selected {
                    rounded(dc, square(10), dip(10), geo::PAPER, GEOMETRY_BLUE, zoom);
                }
                rounded(
                    dc,
                    square(8),
                    dip(7),
                    color,
                    if i == 7 { GEOMETRY_EDGE } else { color },
                    zoom,
                );
                return;
            }
            let rad = dip(ToolbarTheme::COLOR_DOT / 2);
            if selected {
                let ring = rad + dip(3);
                let pen = CreatePen(
                    PS_SOLID,
                    if tool == Some(Tool::Text) {
                        zoom.max(1)
                    } else {
                        dip(2).max(1)
                    },
                    COLORREF(ToolbarTheme::BLUE),
                );
                let old_pen = SelectObject(dc, pen.into());
                let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
                let _ = Ellipse(dc, cx - ring, cy - ring, cx + ring, cy + ring);
                SelectObject(dc, old_brush);
                SelectObject(dc, old_pen);
                let _ = DeleteObject(pen.into());
            }
            let brush = CreateSolidBrush(COLORREF(color));
            let old = SelectObject(dc, brush.into());
            let edge = if i == 7 {
                ToolbarTheme::WHITE_EDGE
            } else {
                color
            };
            let pen = CreatePen(PS_SOLID, zoom.max(1), COLORREF(edge));
            let old_pen = SelectObject(dc, pen.into());
            let _ = Ellipse(dc, cx - rad, cy - rad, cx + rad, cy + rad);
            SelectObject(dc, old_pen);
            SelectObject(dc, old);
            let _ = DeleteObject(pen.into());
            let _ = DeleteObject(brush.into());
        }
        PropKind::CustomColor | PropKind::BlockCustom => {
            if uses_compact_bar(tool) && matches!(kind, PropKind::CustomColor) {
                // Palette chip — opens the full color panel from the secondary bar.
                let rad = dip(9);
                rounded(
                    dc,
                    RECT {
                        left: cx - rad,
                        top: cy - rad,
                        right: cx + rad,
                        bottom: cy + rad,
                    },
                    dip(6),
                    ToolbarTheme::HOVER,
                    ToolbarTheme::OUTLINE,
                    zoom.max(1),
                );
                let [b, g, r, _] = attrs.color;
                let fill = u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16);
                let inner = dip(6);
                rounded(
                    dc,
                    RECT {
                        left: cx - inner,
                        top: cy - inner,
                        right: cx + inner,
                        bottom: cy + inner,
                    },
                    dip(4),
                    fill,
                    fill,
                    zoom.max(1),
                );
            } else {
                let rad = dip(8);
                rounded(
                    dc,
                    RECT {
                        left: cx - rad,
                        top: cy - rad,
                        right: cx + rad,
                        bottom: cy + rad,
                    },
                    dip(8),
                    ToolbarTheme::PANEL,
                    ToolbarTheme::OUTLINE,
                    zoom.max(1),
                );
                draw_paths(
                    dc,
                    cx,
                    cy,
                    dpi,
                    ToolbarTheme::BLUE,
                    &[&[(-4, 0), (4, 0)], &[(0, -4), (0, 4)]],
                );
            }
        }
        PropKind::Width(i) => {
            let thickness = dip([1, 2, 3, 4, 5, 7][i]).max(1);
            let bounds = RECT {
                left: cx - dip(7),
                top: cy - thickness / 2,
                right: cx + dip(7),
                bottom: cy - thickness / 2 + thickness,
            };
            rounded(dc, bounds, thickness, ink, ink, zoom.max(1));
        }
        PropKind::FillStroke => {
            let pen = CreatePen(
                PS_SOLID,
                toolbar_layout::scale(2, dpi).max(1),
                COLORREF(ToolbarTheme::INK),
            );
            let old_pen = SelectObject(dc, pen.into());
            let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
            let w = toolbar_layout::scale(7, dpi);
            let h = toolbar_layout::scale(5, dpi);
            let rad = toolbar_layout::scale(3, dpi);
            let _ = RoundRect(dc, cx - w, cy - h, cx + w, cy + h, rad, rad);
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);
            let _ = DeleteObject(pen.into());
        }
        PropKind::FillSolid => {
            let [b, g, r, _] = attrs.color;
            let color = u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16);
            let brush = CreateSolidBrush(COLORREF(color));
            let old = SelectObject(dc, brush.into());
            let pen = CreatePen(PS_SOLID, 1, COLORREF(ToolbarTheme::OUTLINE));
            let old_pen = SelectObject(dc, pen.into());
            let w = toolbar_layout::scale(7, dpi);
            let h = toolbar_layout::scale(5, dpi);
            let rad = toolbar_layout::scale(3, dpi);
            let _ = RoundRect(dc, cx - w, cy - h, cx + w, cy + h, rad, rad);
            SelectObject(dc, old_pen);
            SelectObject(dc, old);
            let _ = DeleteObject(pen.into());
            let _ = DeleteObject(brush.into());
        }
        PropKind::PenSmoothing => draw_paths(
            dc,
            cx,
            cy,
            dpi,
            ink,
            &[&[(-8, 4), (-5, 0), (-2, -2), (2, -2), (5, 0), (8, 4)]],
        ),
        PropKind::HighlightMode => {
            super::property_panel::draw_highlight_shape(dc, rect, attrs.highlighter_shape, ink)
        }
        PropKind::ArrowHead => {
            super::property_panel::draw_arrow_head(dc, rect, attrs.arrow_head, attrs.arrow, ink)
        }
        PropKind::MosaicRect => draw_paths(
            dc,
            cx,
            cy,
            dpi,
            ink,
            &[
                &[(-8, -6), (8, -6), (8, 6), (-8, 6), (-8, -6)],
                &[(-7, 1), (0, -6)],
                &[(-4, 6), (8, -6)],
                &[(3, 6), (8, 1)],
            ],
        ),
        PropKind::MosaicBrush => draw_paths(
            dc,
            cx,
            cy,
            dpi,
            ink,
            &[&[
                (-8, 5),
                (-3, -6),
                (-1, -5),
                (-3, 5),
                (3, -5),
                (5, -5),
                (3, 5),
                (7, 3),
            ]],
        ),
        PropKind::MosaicStrength => {
            let (lo, hi, value) = attrs.mosaic_strength();
            let slide = |x| x as f32 / (hi - lo) as f32;
            let left = rect.left + dip(8);
            let right = rect.right - dip(8);
            let x = left + ((right - left) as f32 * slide(value - lo)).round() as i32;
            let band = |l, r| RECT {
                left: l,
                top: cy - dip(2),
                right: r,
                bottom: cy + dip(2),
            };
            rounded(
                dc,
                band(left, right),
                dip(4),
                GEOMETRY_DIVIDER,
                GEOMETRY_DIVIDER,
                1,
            );
            if x > left {
                rounded(dc, band(left, x), dip(4), GEOMETRY_BLUE, GEOMETRY_BLUE, 1);
            }
            rounded(
                dc,
                RECT {
                    left: x - dip(6),
                    right: x + dip(6),
                    top: cy - dip(6),
                    bottom: cy + dip(6),
                },
                dip(12),
                GEOMETRY_BLUE,
                GEOMETRY_BLUE,
                1,
            );
        }
        PropKind::MosaicEffect => {}
        PropKind::FontSize(i) => {
            let size = crate::editor::attrs::FONT_SIZES[i] as i32;
            label_text(dc, rect, &format!("{size}"), dpi, 600, ink);
        }
        PropKind::FontRegular => label_text(dc, rect, "A", dpi, 400, ink),
        PropKind::FontBold
        | PropKind::TextItalic
        | PropKind::TextOutline
        | PropKind::TextBackground => draw_text_effect(dc, cx, cy, dpi, kind, ink),
        PropKind::TextFont | PropKind::TextSize => {}
        PropKind::HlAlpha(i) => {
            let pct = (crate::editor::attrs::HIGHLIGHTER_ALPHAS[i] * 100.0).round() as i32;
            label_text(dc, rect, &format!("{pct}%"), dpi, 600, ink);
        }
        PropKind::Mosaic(i) => {
            let n = crate::editor::attrs::MOSAIC_BLOCKS[i];
            label_text(dc, rect, &format!("{n}"), dpi, 600, ink);
        }
        PropKind::FillAlpha(i) => {
            let percent = (u32::from(crate::editor::attrs::FILL_ALPHAS[i]) * 100 + 127) / 255;
            label_text(dc, rect, &format!("{percent}%"), dpi, 600, ink);
        }
        PropKind::Reset => draw_paths(
            dc,
            cx,
            cy,
            dpi,
            ToolbarTheme::INK_MUTED,
            &[
                &[
                    (-6, -1),
                    (-4, -5),
                    (0, -6),
                    (5, -4),
                    (6, 0),
                    (4, 4),
                    (0, 6),
                    (-3, 5),
                ],
                &[(-6, -5), (-6, -1), (-2, -1)],
            ],
        ),
        PropKind::EraserBrush => draw_paths(
            dc,
            cx,
            cy,
            dpi,
            ink,
            &[
                &[(-8, 2), (-1, -6), (7, 1), (2, 7), (-3, 7), (-8, 2)],
                &[(-4, -2), (4, 5)],
            ],
        ),
        PropKind::EraserRect => draw_paths(
            dc,
            cx,
            cy,
            dpi,
            ink,
            &[
                &[(-8, -6), (-4, -6)],
                &[(-1, -6), (2, -6)],
                &[(5, -6), (8, -6), (8, -3)],
                &[(8, 0), (8, 3)],
                &[(8, 6), (4, 6)],
                &[(1, 6), (-2, 6)],
                &[(-5, 6), (-8, 6), (-8, 3)],
                &[(-8, 0), (-8, -3)],
            ],
        ),
        PropKind::EraserClear => draw_paths(
            dc,
            cx,
            cy,
            dpi,
            DANGER_ICON,
            &[
                &[(-7, -4), (7, -4)],
                &[(-3, -4), (-2, -7), (2, -7), (3, -4)],
                &[(-5, -2), (-4, 6), (4, 6), (5, -2)],
                &[(-2, -1), (-2, 3)],
                &[(2, -1), (2, 3)],
            ],
        ),
        PropKind::BlockBlack | PropKind::BlockWhite | PropKind::BlockColor(_) => {
            let color = match kind {
                PropKind::BlockColor(i) => {
                    let [b, g, r, _] = PRESET_COLORS[i];
                    super::theme::rgb(r, g, b)
                }
                PropKind::BlockBlack => ToolbarTheme::INK,
                _ => ToolbarTheme::PANEL,
            };
            let brush = CreateSolidBrush(COLORREF(color));
            let old = SelectObject(dc, brush.into());
            let pen = CreatePen(
                PS_SOLID,
                1,
                COLORREF(if matches!(kind, PropKind::BlockWhite) {
                    ToolbarTheme::WHITE_EDGE
                } else {
                    color
                }),
            );
            let old_pen = SelectObject(dc, pen.into());
            let w = toolbar_layout::scale(7, dpi);
            let h = toolbar_layout::scale(5, dpi);
            let rad = toolbar_layout::scale(3, dpi);
            let _ = RoundRect(dc, cx - w, cy - h, cx + w, cy + h, rad, rad);
            SelectObject(dc, old_pen);
            SelectObject(dc, old);
            let _ = DeleteObject(pen.into());
            let _ = DeleteObject(brush.into());
        }
    }
}

unsafe fn draw_text_effect(dc: HDC, cx: i32, cy: i32, dpi: u32, kind: PropKind, ink: u32) {
    let scale = dpi as f32 / 96.0 * 1.18;
    let point = |(x, y): (f32, f32)| POINT {
        x: cx + (x * scale).round() as i32,
        y: cy + (y * scale).round() as i32,
    };
    let brush = LOGBRUSH {
        lbStyle: BS_SOLID,
        lbColor: COLORREF(ink),
        lbHatch: 0,
    };
    let pen = ExtCreatePen(
        PS_GEOMETRIC | PS_ENDCAP_ROUND | PS_JOIN_ROUND,
        (1.35 * scale).round().max(1.0) as u32,
        &brush,
        None,
    );
    let old_pen = SelectObject(dc, pen.into());
    let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
    let line = |points: &[(f32, f32)]| {
        let points: Vec<_> = points.iter().copied().map(point).collect();
        let _ = Polyline(dc, &points);
    };
    match kind {
        PropKind::FontBold => {
            line(&[(-4.0, -6.0), (-4.0, 6.0)]);
            for curve in [
                [(-4.0, -6.0), (7.2, -7.0), (7.2, 0.0), (-4.0, 0.0)],
                [(-4.0, 0.0), (8.8, -0.8), (8.8, 7.0), (-4.0, 6.0)],
            ] {
                let _ = PolyBezier(dc, &curve.map(point));
            }
        }
        PropKind::TextItalic => {
            line(&[(-0.5, -6.0), (5.0, -6.0)]);
            line(&[(-5.0, 6.0), (0.5, 6.0)]);
            line(&[(2.5, -6.0), (-2.5, 6.0)]);
        }
        PropKind::TextOutline => {
            line(&[
                (-5.5, -6.0),
                (5.5, -6.0),
                (5.5, -3.5),
                (1.3, -3.5),
                (1.3, 6.0),
                (-1.3, 6.0),
                (-1.3, -3.5),
                (-5.5, -3.5),
                (-5.5, -6.0),
            ]);
        }
        PropKind::TextBackground => {
            line(&[(-5.5, -6.5), (-4.3, -6.5)]);
            line(&[(-1.9, -6.5), (1.3, -6.5)]);
            let curve = [(1.3, -6.5), (6.0, -6.5), (6.5, -3.9), (6.5, -1.0)];
            let _ = PolyBezier(dc, &curve.map(point));
            for (x, y, dx, dy) in [
                (-6.5, -4.6, 0.0, 1.0),
                (-6.5, -1.4, 0.0, 1.0),
                (-6.5, 1.8, 0.0, 1.0),
                (-6.5, 5.0, 0.0, 1.5),
                (-6.5, 6.5, 1.3, 0.0),
                (-2.8, 6.5, 1.1, 0.0),
                (0.5, 6.5, 1.1, 0.0),
                (3.8, 6.5, 1.1, 0.0),
                (6.5, 1.2, 0.0, 1.0),
                (6.5, 4.5, 0.0, 1.5),
            ] {
                line(&[(x, y), (x + dx, y + dy)]);
            }
        }
        _ => {}
    }
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    let _ = DeleteObject(pen.into());
}

// Glyph strokes use local DIP coordinates, then the same supersampled GDI surface as the menu.
unsafe fn draw_paths(dc: HDC, cx: i32, cy: i32, dpi: u32, color: u32, paths: &[&[(i32, i32)]]) {
    let offset = |value: i32| value.signum() * toolbar_layout::scale(value.abs(), dpi);
    let brush = LOGBRUSH {
        lbStyle: BS_SOLID,
        lbColor: COLORREF(color),
        lbHatch: 0,
    };
    let pen = ExtCreatePen(
        PS_GEOMETRIC | PS_ENDCAP_ROUND | PS_JOIN_ROUND,
        ((dpi * 17 + 480) / 960).max(1),
        &brush,
        None,
    );
    let previous = SelectObject(dc, pen.into());
    for path in paths {
        let mut points = [POINT::default(); 12];
        for (point, &(x, y)) in points.iter_mut().zip(*path) {
            *point = POINT {
                x: cx + offset(x),
                y: cy + offset(y),
            };
        }
        let _ = Polyline(dc, &points[..path.len()]);
    }
    SelectObject(dc, previous);
    let _ = DeleteObject(pen.into());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn annotation_bars_share_layout_and_keep_primary_controls() {
        use PropKind::*;
        let attrs = AttrStore::default();
        for (tool, first, last) in [
            (Tool::Rect, GeoRect, Reset),
            (Tool::Ellipse, GeoRect, Reset),
            (Tool::Line, GeoDash, Reset),
            (Tool::Arrow, ArrowHead, Reset),
            (Tool::Pen, PenSmoothing, Reset),
            (Tool::Highlighter, HighlightMode, Reset),
            (Tool::Text, FontBold, Reset),
            (Tool::Mosaic, MosaicRect, MosaicStrength),
            (Tool::Eraser, EraserBrush, EraserClear),
            (Tool::SolidBlock, BlockBlack, Reset),
        ] {
            assert!(uses_compact_bar(Some(tool)));
            for dpi in [96, 120, 144, 168, 192] {
                for width in [320, 640, 1280, 1920] {
                    let layout = compact_row(width, dpi, Some(tool), &attrs);
                    assert!(layout.window.right <= width);
                    assert_eq!(layout.items.first().unwrap().0, first);
                    assert_eq!(layout.items.last().unwrap().0, last);
                    assert!(layout.items.iter().all(|(_, r)| r.right <= width
                        && r.top >= 0
                        && r.bottom <= layout.window.bottom));
                    if width >= 1280 {
                        assert_eq!(
                            layout.window.bottom,
                            toolbar_layout::scale(geo::BAR_HEIGHT, dpi)
                        );
                    }
                    assert!(layout
                        .items
                        .windows(2)
                        .all(|pair| pair[0].1.top < pair[1].1.top
                            || pair[0].1.right < pair[1].1.left));
                }
            }
        }
    }
}
