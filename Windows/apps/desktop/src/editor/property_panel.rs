use super::attrs::ArrowStyle;
use std::mem::size_of;
use tacklume_annotations::doc::{ArrowHead, HighlighterShape};

use tacklume_annotations::doc::{
    AnnotationType as Tool, GeometryDash, GeometryPaint, MosaicEffect,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{EM_LIMITTEXT, EM_SETCUEBANNER};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::{
    attrs::{PropKind, ToolAttrs, PRESET_COLORS},
    icons::rounded,
    layout::scale,
};

pub(super) mod tokens {
    use crate::editor::theme::{Elevation, Palette, Radius, Space, ToolbarTheme};
    pub const PAPER: u32 = Palette::LIGHT.surface_raised;
    pub const INK: u32 = ToolbarTheme::INK;
    pub const TEXT: u32 = ToolbarTheme::INK;
    pub const MUTED: u32 = ToolbarTheme::INK_MUTED;
    pub const EDGE: u32 = ToolbarTheme::OUTLINE;
    pub const SEPARATOR: u32 = ToolbarTheme::DIVIDER;
    pub const HOVER: u32 = ToolbarTheme::HOVER;
    pub const ACTIVE: u32 = ToolbarTheme::SELECTED;
    pub const BLUE: u32 = ToolbarTheme::BLUE;
    pub const BLUE_SOLID: u32 = ToolbarTheme::BLUE; // selected pill fill (图3)
    pub const TRACK: u32 = ToolbarTheme::DIVIDER;
    /// Segmented-control well — matches the shared sunken surface.
    pub const TRACK_SOFT: u32 = ToolbarTheme::WELL;
    /// Panel face radius, in DIP (the layered surface takes a radius, not a diameter).
    pub const RADIUS: i32 = Radius::CARD / 2;
    pub const PILL: i32 = Radius::CHIP / 2;
    pub const CELL: i32 = 30;
    pub const BAR_HEIGHT: i32 = 40;
    pub const GAP: i32 = Space::XS;
    pub const PAD: i32 = 10;
    pub const GROUP_PAD: i32 = Space::M;
    pub const CONTROL_RADIUS: i32 = Radius::CONTROL / 2;
    pub const SWATCH: i32 = 18;
    pub const ROW: i32 = 36;
    /// Soft elevation pad around Color panel — shared with every popover.
    pub const COLOR_SHADOW: i32 = Elevation::SHADOW_PAD;
    pub const COLOR_W: i32 = 264;
    pub const COLOR_H: i32 = 358;
}
use tokens::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    ArrowHead,
    HighlightMode,
    TextFont,
    SerialNumber,
    SerialSize,
    TextSize,
    MosaicEffect,
    EraserClear,
    Paint,
    Dash,
    Width,
    Color,
    Opacity,
    More,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    SerialNumber,
    SerialSize,
    TextSize,
    Width,
    Opacity,
    ChannelAlpha,
    Hex,
}
impl Field {
    fn title(self) -> &'static str {
        match self {
            Self::SerialNumber => "序号",
            Self::SerialSize => "序号大小",
            Self::TextSize => "字号",
            Self::Width => "线宽",
            Self::Opacity => "整体不透明度",
            Self::ChannelAlpha => "颜色不透明度",
            Self::Hex => "HEX",
        }
    }
    fn unit(self) -> &'static str {
        match self {
            Self::TextSize | Self::Width | Self::SerialSize => "px",
            Self::Opacity | Self::ChannelAlpha => "%",
            Self::Hex | Self::SerialNumber => "",
        }
    }
    fn range(self) -> (u32, u32) {
        match self {
            Self::SerialNumber => (1, 9999),
            Self::SerialSize => (14, 100),
            Self::TextSize => (10, 96),
            Self::Width => (1, 100),
            _ => (0, 100),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ColorFormat {
    #[default]
    Hex,
    Rgb,
    Hsl,
}

impl ColorFormat {
    fn label(self) -> &'static str {
        match self {
            Self::Hex => "HEX",
            Self::Rgb => "RGB",
            Self::Hsl => "HSL",
        }
    }

    fn display(self, [b, g, r, _]: [u8; 4]) -> String {
        match self {
            Self::Hex => format!("#{r:02X}{g:02X}{b:02X}"),
            Self::Rgb => format!("{r}, {g}, {b}"),
            Self::Hsl => {
                let (h, s, v) = to_hsv([b, g, r, 255]);
                let lightness = v * (1.0 - s / 2.0);
                let saturation = if lightness > 0.0 && lightness < 1.0 {
                    (v - lightness) / lightness.min(1.0 - lightness)
                } else {
                    0.0
                };
                format!(
                    "{:.0}°, {:.0}%, {:.0}%",
                    h * 360.0,
                    saturation * 100.0,
                    lightness * 100.0
                )
            }
        }
    }

    fn parse(self, text: &str) -> Option<[u8; 4]> {
        if self == Self::Hex {
            let hex = text.trim().strip_prefix('#').unwrap_or(text.trim());
            if hex.len() != 6 || !hex.bytes().all(|digit| digit.is_ascii_hexdigit()) {
                return None;
            }
            let color = u32::from_str_radix(hex, 16).ok()?;
            return Some([color as u8, (color >> 8) as u8, (color >> 16) as u8, 255]);
        }
        let mut channels = text.trim().split([',', '，']).map(str::trim);
        let (r, g, b) = (channels.next()?, channels.next()?, channels.next()?);
        if channels.next().is_some() {
            return None;
        }
        if self == Self::Rgb {
            return Some([b.parse().ok()?, g.parse().ok()?, r.parse().ok()?, 255]);
        }
        let h: f32 = r.trim_end_matches('°').trim().parse().ok()?;
        let s: f32 = g.trim_end_matches('%').trim().parse().ok()?;
        let l: f32 = b.trim_end_matches('%').trim().parse().ok()?;
        if !(0.0..=360.0).contains(&h) || !(0.0..=100.0).contains(&s) || !(0.0..=100.0).contains(&l)
        {
            return None;
        }
        let l = l / 100.0;
        let v = l + s / 100.0 * l.min(1.0 - l);
        Some(hsv(
            h.rem_euclid(360.0) / 360.0,
            if v == 0.0 { 0.0 } else { 2.0 * (v - l) / v },
            v,
        ))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    MosaicEffect(MosaicEffect),
    TextFont(usize),
    ArrowHead(ArrowHead, ArrowStyle),
    HighlightShape(HighlighterShape),
    HighlightBlend(bool),
    Paint(usize),
    Dash(usize),
    Number(Field, u32),
    Target(bool),
    Format(ColorFormat),
    Swatch([u8; 4]),
    Sample,
    Open(Kind),
    Shape(Tool),
    Reset,
    Confirm,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drag {
    Slider,
    Plane,
    Hue,
    Alpha,
    FontScroll { grab: i32 },
}

pub(super) enum Event {
    Preview,
    Commit,
    Cancel,
    ClearAnnotations,
    Open(Kind),
    Shape(Tool),
    Sample(bool),
}

const PAINTS: [GeometryPaint; 3] = [
    GeometryPaint::Stroke,
    GeometryPaint::Fill,
    GeometryPaint::StrokeAndFill,
];
const DASHES: [GeometryDash; 5] = [
    GeometryDash::Solid,
    GeometryDash::Dash,
    GeometryDash::Dot,
    GeometryDash::DashDot,
    GeometryDash::DashDotDot,
];
const WIDTHS: [u32; 6] = [1, 2, 3, 5, 8, 12];
const OPACITIES: [u32; 4] = [25, 50, 75, 100];

pub(super) struct Panel {
    pub hwnd: HWND,
    pub(super) edit: HWND,
    dpi: u32,
    font: HFONT,
    chinese_font: HFONT,
    color_text: Option<super::renderer::PanelText>,
    color_format: ColorFormat,
    pub kind: Kind,
    pub values: ToolAttrs,
    field: Field,
    allow_fill: bool,
    text_color: bool,

    fill: bool,
    hsv: (f32, f32, f32),
    drag: Option<Drag>,
    hover: Option<Action>,
    changing_text: bool,
    pub event: Option<Event>,
    recent: Vec<[u8; 4]>,
    hidden: Vec<PropKind>,
    stroke_samples: Option<super::renderer::StrokeSamples>,
    content: (i32, i32),
    fonts: Vec<super::system_fonts::FontFamily>,
    font_matches: Vec<usize>,
    font_offset: usize,
    font_cursor: Option<usize>,
}

impl Panel {
    pub unsafe fn open(
        owner: HWND,
        anchor: RECT,
        dpi: u32,
        kind: Kind,
        values: ToolAttrs,
        recent: Vec<[u8; 4]>,
        hidden: Vec<PropKind>,
        allow_fill: bool,
        text_color: bool,

        fill: bool,
    ) -> Result<Box<Self>, String> {
        let module = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let class = w!("TacklumePropertyPanel");
        // Soft layered corners own the elevation — CS_DROPSHADOW fights them and frays edges.
        RegisterClassW(&WNDCLASSW {
            style: WNDCLASS_STYLES(0),
            lpfnWndProc: Some(proc),
            hInstance: module.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        });
        let field = match kind {
            Kind::SerialNumber => Field::SerialNumber,
            Kind::SerialSize => Field::SerialSize,
            Kind::TextSize => Field::TextSize,
            Kind::Width => Field::Width,
            Kind::Opacity => Field::Opacity,
            Kind::Color => Field::Hex,
            _ => Field::Width,
        };
        let mut panel = Box::new(Self {
            hwnd: HWND::default(),
            edit: HWND::default(),
            dpi,
            font: super::theme::font(super::theme::TypeScale::BODY, 500, dpi),
            chinese_font: super::theme::font(super::theme::TypeScale::BODY, 500, dpi),
            color_format: ColorFormat::default(),
            color_text: if matches!(
                kind,
                Kind::Color
                    | Kind::EraserClear
                    | Kind::ArrowHead
                    | Kind::HighlightMode
                    | Kind::TextFont
                    | Kind::SerialNumber
                    | Kind::SerialSize
                    | Kind::TextSize
                    | Kind::MosaicEffect
            ) {
                super::renderer::PanelText::new(dpi).ok()
            } else {
                None
            },
            kind,
            values,
            field,
            allow_fill,
            text_color,

            fill,
            hsv: (0.0, 0.0, 0.0),
            drag: None,
            hover: None,
            changing_text: false,
            event: None,
            recent,
            hidden,
            stroke_samples: None,
            content: (0, 0),
            fonts: if kind == Kind::TextFont {
                super::system_fonts::installed_families().unwrap_or_default()
            } else {
                Vec::new()
            },
            font_matches: Vec::new(),
            font_offset: 0,
            font_cursor: None,
        });
        panel.hsv = to_hsv(panel.color());
        panel.font_matches = (0..panel.fonts.len()).collect();
        if matches!(kind, Kind::Width | Kind::Dash) {
            panel.stroke_samples = super::renderer::StrokeSamples::new().ok();
        }
        let center = POINT {
            x: (anchor.left + anchor.right) / 2,
            y: (anchor.top + anchor.bottom) / 2,
        };
        let monitor = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return Err("找不到属性浮层所属显示器".into());
        }
        let work = info.rcWork;
        let desired = panel.preferred_size();
        let shadow = panel.inset_logical();
        let width = panel
            .dip(desired.0 + shadow * 2)
            .min((work.right - work.left).max(1));
        let height = panel
            .dip(desired.1 + shadow * 2)
            .min((work.bottom - work.top).max(1));
        // Keep the anchor near the first control and flip before clamping.
        let x = (anchor.left).clamp(work.left, (work.right - width).max(work.left));
        let y = if anchor.bottom + panel.dip(5) + height <= work.bottom {
            anchor.bottom + panel.dip(5)
        } else {
            anchor.top - panel.dip(5) - height
        }
        .clamp(work.top, (work.bottom - height).max(work.top));
        panel.content = (width, height);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
            class,
            w!("Tacklume Geometry Properties"),
            WS_POPUP,
            x,
            y,
            width,
            height,
            Some(owner),
            None,
            Some(module.into()),
            None,
        )
        .map_err(|e| e.to_string())?;
        panel.hwnd = hwnd;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&mut *panel as *mut Self) as isize);
        if matches!(
            kind,
            Kind::TextFont
                | Kind::SerialNumber
                | Kind::SerialSize
                | Kind::TextSize
                | Kind::Width
                | Kind::Opacity
                | Kind::Color
        ) {
            let cell = panel.field_rect();
            // Sibling popup so the soft layered panel can still host a native edit.
            let mut origin = POINT {
                x: cell.left,
                y: cell.top,
            };
            let _ = ClientToScreen(hwnd, &mut origin);
            let style = WS_POPUP
                | WS_VISIBLE
                | WINDOW_STYLE(ES_AUTOHSCROLL as u32)
                | if kind == Kind::TextFont {
                    WINDOW_STYLE(0)
                } else {
                    WINDOW_STYLE(ES_CENTER as u32)
                };
            panel.edit = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                w!("EDIT"),
                None,
                style,
                origin.x,
                origin.y,
                cell.right - cell.left,
                cell.bottom - cell.top,
                Some(hwnd),
                None,
                Some(module.into()),
                None,
            )
            .map_err(|e| e.to_string())?;
            SendMessageW(
                panel.edit,
                WM_SETFONT,
                Some(WPARAM(if kind == Kind::TextFont {
                    panel.chinese_font.0
                } else {
                    panel.font.0
                } as usize)),
                None,
            );
            SendMessageW(
                panel.edit,
                EM_LIMITTEXT,
                Some(WPARAM(match kind {
                    Kind::TextFont => 128,
                    Kind::Color => 40,
                    _ => 5,
                })),
                None,
            );
            if kind == Kind::TextFont {
                SendMessageW(
                    panel.edit,
                    EM_SETCUEBANNER,
                    Some(WPARAM(1)),
                    Some(LPARAM(w!("搜索字体").as_ptr() as isize)),
                );
            } else {
                panel.sync_edit();
            }
        }
        let _ = SetWindowRgn(hwnd, None, false);
        panel.present();
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        if kind == Kind::TextFont {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(panel.edit));
        }
        Ok(panel)
    }

    pub fn owns(&self, hwnd: HWND) -> bool {
        hwnd == self.hwnd || hwnd == self.edit && !self.edit.0.is_null()
    }
    pub fn numeric(&self) -> bool {
        !self.edit.0.is_null() && self.kind != Kind::TextFont && self.field != Field::Hex
    }
    fn dip(&self, n: i32) -> i32 {
        scale(n, self.dpi)
    }
    /// Logical inset for soft shadow (Color only). All `rect()` coords sit inside the face.
    fn inset_logical(&self) -> i32 {
        if self.kind == Kind::Color {
            COLOR_SHADOW
        } else {
            0
        }
    }
    fn face_rect(&self) -> RECT {
        let p = self.dip(self.inset_logical());
        RECT {
            left: p,
            top: p,
            right: self.content.0 - p,
            bottom: self.content.1 - p,
        }
    }
    fn rect(&self, l: i32, t: i32, r: i32, b: i32) -> RECT {
        let o = self.inset_logical();
        RECT {
            left: self.dip(o + l),
            top: self.dip(o + t),
            right: self.dip(o + r),
            bottom: self.dip(o + b),
        }
    }
    fn preferred_size(&self) -> (i32, i32) {
        match self.kind {
            Kind::ArrowHead => (306, 106),
            Kind::HighlightMode => (244, 105),
            Kind::Paint => (288, 84),
            // 图3: compact vertical stroke-style menu.
            Kind::Dash => (128, 12 + 5 * 36 + 12),
            Kind::MosaicEffect => (170, 56),
            Kind::EraserClear => (234, 86),
            Kind::TextFont => (250, 267),
            Kind::SerialNumber | Kind::SerialSize | Kind::TextSize | Kind::Width => (300, 152),
            Kind::Opacity => (248, 148),
            // Frontend craft layout (see assets/color-picker.preview.html).
            Kind::Color => (COLOR_W, COLOR_H),
            Kind::More => {
                let count = self.more_actions().len() as i32;
                (220, 14 + 28 + count * ROW + 10)
            }
        }
    }
    fn field_rect(&self) -> RECT {
        match self.kind {
            Kind::TextFont => RECT {
                left: self.dip(31),
                top: self.dip(13),
                right: self.content.0 - self.dip(14),
                bottom: self.dip(33),
            },
            Kind::Color => self.rect(20, 282, 158, 301),
            Kind::Opacity => self.rect(168, 14, 206, 34),
            _ => self.rect(220, 14, 262, 34),
        }
    }
    fn slider_rect(&self) -> RECT {
        match self.kind {
            Kind::Color => self.color_alpha(),
            Kind::Opacity => self.rect(16, 112, self.preferred_size().0 - 16, 132),
            _ => self.rect(16, 118, self.preferred_size().0 - 16, 138),
        }
    }
    fn color_segment_track(&self) -> RECT {
        self.rect(14, 39, 250, 40)
    }
    fn color_preview(&self) -> RECT {
        self.rect(221, 12, 250, 31)
    }
    fn color_plane(&self) -> RECT {
        self.rect(14, 50, 250, 170)
    }
    fn color_hue(&self) -> RECT {
        self.rect(64, 187, 242, 193)
    }
    fn color_alpha(&self) -> RECT {
        self.rect(64, 208, 242, 214)
    }
    fn color_sample_btn(&self) -> RECT {
        self.rect(221, 225, 251, 249)
    }
    fn color_opacity_box(&self) -> RECT {
        self.rect(172, 276, 250, 305)
    }
    fn color_cancel(&self) -> RECT {
        self.rect(117, 317, 177, 345)
    }
    fn color_confirm(&self) -> RECT {
        self.rect(184, 317, 250, 345)
    }
    fn color(&self) -> [u8; 4] {
        if self.fill {
            self.values.geometry.fill_color
        } else {
            self.values.color
        }
    }
    fn color_mut(&mut self) -> &mut [u8; 4] {
        if self.fill {
            &mut self.values.geometry.fill_color
        } else {
            &mut self.values.color
        }
    }
    fn number(&self, field: Field) -> u32 {
        let style = self.values.geometry;
        match field {
            Field::SerialNumber => self.values.serial_number,
            Field::TextSize => self.values.font_size.round() as u32,
            Field::Width | Field::SerialSize => self.values.stroke_width.round() as u32,
            Field::Opacity => (style.opacity * 100.0).round() as u32,
            Field::ChannelAlpha => (u32::from(self.color()[3]) * 100 + 127) / 255,
            Field::Hex => 0,
        }
    }
    fn set_number(&mut self, field: Field, value: u32) {
        let (min, max) = field.range();
        let value = value.clamp(min, max);
        if field == Field::ChannelAlpha {
            self.color_mut()[3] = ((value * 255 + 50) / 100) as u8;
        } else {
            let style = &mut self.values.geometry;
            match field {
                Field::SerialNumber => self.values.serial_number = value,
                Field::TextSize => self.values.font_size = value as f32,
                Field::Width | Field::SerialSize => self.values.stroke_width = value as f32,
                Field::Opacity => style.opacity = value as f32 / 100.0,
                _ => {}
            }
        }
        self.event = Some(Event::Preview);
    }
    pub unsafe fn step(&mut self, direction: i32) {
        let field = if self.kind == Kind::Color {
            Field::ChannelAlpha
        } else {
            self.field
        };
        self.set_number(field, self.number(field).saturating_add_signed(direction));
        self.sync_edit();
        self.redraw();
    }
    unsafe fn sync_edit(&mut self) {
        if self.edit.0.is_null() {
            return;
        }
        let label = if self.field == Field::Hex {
            self.color_format.display(self.color())
        } else {
            self.number(self.field).to_string()
        };
        let label = crate::platform::tray::to_wide(&label);
        self.changing_text = true;
        let _ = SetWindowTextW(self.edit, PCWSTR(label.as_ptr()));
        self.changing_text = false;
    }
    fn font_rows(&self) -> usize {
        let row = self.dip(29).max(1);
        ((self.content.1 - self.dip(46) - self.dip(8)).max(0) / row) as usize
    }

    pub(super) fn font_scrollbar(&self) -> Option<(RECT, RECT, usize)> {
        let rows = self.font_rows();
        let count = self.font_matches.len();
        if self.kind != Kind::TextFont || rows == 0 || rows >= count {
            return None;
        }
        let top = self.dip(46);
        let height = (self.dip(rows as i32 * 29)).min(self.content.1 - top);
        let thumb_height = (height * rows as i32 / count as i32).max(self.dip(19));
        let maximum = count - rows;
        let offset = (height - thumb_height) * self.font_offset as i32 / maximum as i32;
        let track = RECT {
            left: self.content.0 - self.dip(15),
            right: self.content.0 - self.dip(3),
            top,
            bottom: top + height,
        };
        let thumb = RECT {
            left: self.content.0 - self.dip(10),
            right: self.content.0 - self.dip(5),
            top: top + offset,
            bottom: top + offset + thumb_height,
        };
        Some((track, thumb, maximum))
    }

    pub unsafe fn scroll_fonts(&mut self, rows: i32) {
        let maximum = self.font_matches.len().saturating_sub(self.font_rows());
        self.font_offset = self
            .font_offset
            .saturating_add_signed(rows as isize)
            .min(maximum);
        self.hover = None;
        self.redraw();
    }

    pub unsafe fn font_key(&mut self, key: WPARAM) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_RETURN, VK_UP};
        if self.kind != Kind::TextFont {
            return false;
        }
        if key.0 == VK_RETURN.0 as usize {
            if let Some(&index) = self
                .font_matches
                .get(self.font_cursor.unwrap_or(self.font_offset))
            {
                self.apply(Action::TextFont(index));
            }
            return true;
        }
        if (key.0 == VK_UP.0 as usize || key.0 == VK_DOWN.0 as usize)
            && !self.font_matches.is_empty()
        {
            let position = self
                .font_cursor
                .map(|current| {
                    if key.0 == VK_UP.0 as usize {
                        current.saturating_sub(1)
                    } else {
                        current + 1
                    }
                })
                .unwrap_or(self.font_offset)
                .min(self.font_matches.len() - 1);
            self.font_cursor = Some(position);
            self.hover = None;
            if position < self.font_offset {
                self.font_offset = position;
            } else if position >= self.font_offset + self.font_rows() {
                self.font_offset = (position + 1).saturating_sub(self.font_rows());
            }
            self.redraw();
            return true;
        }
        false
    }

    unsafe fn parse_edit(&mut self) {
        let mut text = [0u16; 129];
        let len = GetWindowTextW(self.edit, &mut text).max(0) as usize;
        let label = String::from_utf16_lossy(&text[..len]);
        if self.kind == Kind::TextFont {
            let query = label.trim().to_lowercase();
            self.font_matches = self
                .fonts
                .iter()
                .enumerate()
                .filter_map(|(index, font)| font.matches(&query).then_some(index))
                .collect();
            self.font_offset = 0;
            self.font_cursor = None;
            self.hover = None;
        } else if self.field == Field::Hex {
            if let Some(color) = self.color_format.parse(&label) {
                self.pick_color(color);
            }
        } else if let Ok(number) = label.trim().parse::<u32>() {
            self.set_number(self.field, number);
        }
        self.redraw();
    }
    fn pick_color(&mut self, color: [u8; 4]) {
        self.color_mut()[..3].copy_from_slice(&color[..3]);
        self.hsv = to_hsv(self.color());
        self.event = Some(Event::Preview);
    }
    unsafe fn redraw(&self) {
        self.present();
    }

    unsafe fn present(&self) {
        let width = self.content.0;
        let height = self.content.1;
        let radius = f64::from(self.dip(RADIUS));
        let shadow = self.dip(self.inset_logical());
        // Draw curves on a genuinely higher-resolution surface. Keep glyphs on
        // the final pixel grid so grayscale text is not softened by resampling.
        let labels = std::cell::RefCell::new(Vec::<(RECT, String, u32, DRAW_TEXT_FORMAT)>::new());
        super::soft_layer::present_layered(
            self.hwnd,
            width,
            height,
            radius,
            3,
            PAPER,
            shadow,
            |dc, zoom| {
                let saved = SaveDC(dc);
                let _ = SetMapMode(dc, MM_ANISOTROPIC);
                let _ = SetWindowExtEx(dc, width, height, None);
                let _ = SetViewportExtEx(dc, width * zoom, height * zoom, None);
                self.paint(dc, |rect, text, color, alignment| {
                    labels
                        .borrow_mut()
                        .push((rect, text.to_owned(), color, alignment));
                });
                let _ = RestoreDC(dc, saved);
            },
            Some(&|dc| {
                let labels = labels.take();
                let drawn = self
                    .color_text
                    .as_ref()
                    .is_some_and(|renderer| renderer.paint(dc, self.face_rect(), &labels).is_ok());
                if !drawn {
                    for (rect, text, color, alignment) in labels {
                        self.label(dc, rect, &text, color, alignment);
                    }
                }
            }),
        );
        if !self.edit.0.is_null() {
            let cell = self.field_rect();
            let mut origin = POINT {
                x: cell.left,
                y: cell.top,
            };
            let _ = ClientToScreen(self.hwnd, &mut origin);
            let _ = SetWindowPos(
                self.edit,
                Some(HWND_TOPMOST),
                origin.x,
                origin.y,
                cell.right - cell.left,
                cell.bottom - cell.top,
                SWP_NOACTIVATE,
            );
        }
    }

    fn more_actions(&self) -> Vec<(&'static str, Action)> {
        let mut actions = vec![("颜色面板", Action::Open(Kind::Color))];
        let primary = [
            (PropKind::GeoRect, "矩形", Action::Shape(Tool::Rect)),
            (PropKind::GeoEllipse, "椭圆", Action::Shape(Tool::Ellipse)),
            (PropKind::GeoMode, "填充模式", Action::Open(Kind::Paint)),
            (PropKind::GeoDash, "线型", Action::Open(Kind::Dash)),
            (PropKind::GeoWidth, "线宽", Action::Open(Kind::Width)),
            (
                PropKind::GeoOpacity,
                "整体不透明度",
                Action::Open(Kind::Opacity),
            ),
        ];
        for (kind, label, action) in primary {
            if self.hidden.contains(&kind) {
                actions.push((label, action));
            }
        }
        actions.push(("恢复默认样式", Action::Reset));
        actions
    }

    fn items(&self) -> Vec<(Action, RECT)> {
        let mut items = Vec::new();
        let mut grid = |count: usize,
                        start: i32,
                        top: i32,
                        cell: i32,
                        height: i32,
                        action: &dyn Fn(usize) -> Action| {
            for i in 0..count {
                let x = start + i as i32 * cell;
                items.push((action(i), self.rect(x, top, x + cell - 4, top + height)));
            }
        };
        match self.kind {
            Kind::ArrowHead => {
                let heads = [
                    ArrowHead::Open,
                    ArrowHead::Outline,
                    ArrowHead::Solid,
                    ArrowHead::Notched,
                ];
                for (row, direction) in [ArrowStyle::Single, ArrowStyle::Double]
                    .into_iter()
                    .enumerate()
                {
                    grid(4, 55, 31 + row as i32 * 34, 61, 30, &|i| {
                        Action::ArrowHead(heads[i], direction)
                    });
                }
            }
            Kind::HighlightMode => {
                grid(3, 10, 8, 75, 52, &|i| {
                    Action::HighlightShape(
                        [
                            HighlighterShape::Line,
                            HighlighterShape::Rectangle,
                            HighlighterShape::Freehand,
                        ][i],
                    )
                });
                grid(2, 10, 67, 113, 29, &|i| Action::HighlightBlend(i == 0));
            }
            Kind::Paint => grid(3, 10, 10, 90, 64, &Action::Paint),
            Kind::Dash => {
                let width = self.preferred_size().0;
                for i in 0..5 {
                    let y = 12 + i as i32 * 36;
                    items.push((Action::Dash(i), self.rect(10, y, width - 10, y + 32)));
                }
            }
            Kind::MosaicEffect => grid(2, 8, 9, 78, 38, &|i| {
                Action::MosaicEffect([MosaicEffect::Pixelate, MosaicEffect::Blur][i])
            }),
            Kind::EraserClear => {
                items.push((Action::Cancel, self.rect(65, 44, 137, 76)));
                items.push((Action::Confirm, self.rect(145, 44, 225, 76)));
            }
            Kind::TextFont => {
                for (row, &index) in self
                    .font_matches
                    .iter()
                    .skip(self.font_offset)
                    .take(self.font_rows())
                    .enumerate()
                {
                    let y = 46 + row as i32 * 29;
                    let mut rect = self.rect(8, y, 230, y + 27);
                    rect.right = self.content.0 - self.dip(16);
                    items.push((Action::TextFont(index), rect));
                }
            }
            Kind::SerialSize => grid(6, 10, 50, 46, 48, &|i| {
                Action::Number(Field::SerialSize, [16, 22, 30, 40, 56, 72][i])
            }),
            Kind::SerialNumber => grid(6, 10, 50, 46, 48, &|i| {
                Action::Number(Field::SerialNumber, [1, 2, 3, 5, 10, 20][i])
            }),
            Kind::TextSize => grid(6, 10, 50, 46, 48, &|i| {
                Action::Number(Field::TextSize, [12, 16, 20, 28, 40, 56][i])
            }),
            Kind::Width => grid(6, 10, 50, 46, 48, &|i| {
                Action::Number(Field::Width, WIDTHS[i])
            }),
            Kind::Opacity => grid(4, 10, 54, 56, 38, &|i| {
                Action::Number(Field::Opacity, OPACITIES[i])
            }),
            Kind::Color => {
                if self.allow_fill {
                    items.push((Action::Target(false), self.rect(14, 9, 82, 34)));
                    items.push((Action::Target(true), self.rect(87, 9, 155, 34)));
                }
                items.push((Action::Sample, self.color_sample_btn()));
                for i in 0..8 {
                    let x = 14 + i as i32 * 25;
                    items.push((
                        Action::Swatch(PRESET_COLORS[i]),
                        self.rect(x, 225, x + 22, 249),
                    ));
                }
                for (i, format) in [ColorFormat::Hex, ColorFormat::Rgb, ColorFormat::Hsl]
                    .into_iter()
                    .enumerate()
                {
                    let x = 14 + i as i32 * 46;
                    items.push((Action::Format(format), self.rect(x, 251, x + 42, 273)));
                }
                items.push((Action::Cancel, self.color_cancel()));
                items.push((Action::Confirm, self.color_confirm()));
            }
            Kind::More => {
                let width = self.preferred_size().0;
                for (i, (_, action)) in self.more_actions().into_iter().enumerate() {
                    let y = 38 + i as i32 * ROW;
                    items.push((action, self.rect(10, y, width - 10, y + ROW - 4)));
                }
            }
        }
        items
    }
    unsafe fn apply(&mut self, action: Action) {
        match action {
            Action::ArrowHead(head, direction) => {
                self.values.arrow_head = head;
                self.values.arrow = direction;
                self.event = Some(Event::Commit);
            }
            Action::HighlightShape(shape) => {
                self.values.highlighter_shape = shape;
                self.event = Some(Event::Commit);
            }
            Action::HighlightBlend(multiply) => {
                self.values.highlighter_multiply = multiply;
                self.event = Some(Event::Commit);
            }
            Action::MosaicEffect(effect) => {
                self.values.mosaic_effect = effect;
                self.event = Some(Event::Commit);
            }
            Action::TextFont(i) => {
                self.values.font_family.clone_from(&self.fonts[i].name);
                self.values.font_label.clone_from(&self.fonts[i].label);
                self.event = Some(Event::Commit);
            }
            Action::Paint(i) => {
                self.values.geometry.paint = PAINTS[i];
                self.event = Some(Event::Commit);
            }
            Action::Dash(i) => {
                self.values.geometry.dash = DASHES[i];
                self.event = Some(Event::Commit);
            }
            Action::Number(field, n) => {
                self.set_number(field, n);
                self.sync_edit();
            }
            Action::Target(fill) => {
                self.fill = fill;
                self.hsv = to_hsv(self.color());
                self.sync_edit();
            }
            Action::Format(format) => {
                self.color_format = format;
                self.sync_edit();
            }
            Action::Swatch(color) => {
                self.pick_color(color);
                self.sync_edit();
            }
            Action::Sample => self.event = Some(Event::Sample(self.fill)),
            Action::Open(kind) => self.event = Some(Event::Open(kind)),
            Action::Shape(tool) => self.event = Some(Event::Shape(tool)),
            Action::Reset => {
                self.values = ToolAttrs::default();
                self.event = Some(Event::Commit);
            }
            Action::Confirm => {
                self.event = Some(if self.kind == Kind::EraserClear {
                    Event::ClearAnnotations
                } else {
                    Event::Commit
                })
            }
            Action::Cancel => self.event = Some(Event::Cancel),
        }
        self.redraw();
    }
    fn drag_hit(&self, x: i32, y: i32) -> Option<Drag> {
        if self.kind == Kind::TextFont {
            let (track, thumb, _) = self.font_scrollbar()?;
            return inside(track, x, y).then_some(Drag::FontScroll {
                grab: if (thumb.top..thumb.bottom).contains(&y) {
                    y - thumb.top
                } else {
                    (thumb.bottom - thumb.top) / 2
                },
            });
        }
        if self.kind == Kind::Color {
            if inside(self.color_plane(), x, y) {
                return Some(Drag::Plane);
            }
            if inside(self.color_hue(), x, y) {
                return Some(Drag::Hue);
            }
            if inside(self.slider_rect(), x, y) {
                return Some(Drag::Alpha);
            }
        } else if !self.edit.0.is_null() && inside(self.slider_rect(), x, y) {
            return Some(Drag::Slider);
        }
        None
    }
    unsafe fn drag_to(&mut self, drag: Drag, x: i32, y: i32) {
        let proportion =
            |n: i32, l: i32, r: i32| ((n - l) as f32 / (r - l).max(1) as f32).clamp(0.0, 1.0);
        match drag {
            Drag::FontScroll { grab } => {
                if let Some((track, thumb, maximum)) = self.font_scrollbar() {
                    let travel = track.bottom - track.top - (thumb.bottom - thumb.top);
                    self.font_offset = (proportion(y - grab, track.top, track.top + travel)
                        * maximum as f32)
                        .round() as usize;
                    self.hover = None;
                    self.font_cursor = None;
                    self.redraw();
                }
                return;
            }
            Drag::Slider | Drag::Alpha => {
                let field = if drag == Drag::Alpha {
                    Field::ChannelAlpha
                } else {
                    self.field
                };
                let area = self.slider_rect();
                let (min, max) = field.range();
                let t = proportion(x, area.left, area.right - 1);
                let t = if matches!(field, Field::Width) {
                    t * t
                } else {
                    t
                };
                self.set_number(field, min + ((max - min) as f32 * t).round() as u32);
            }
            Drag::Plane | Drag::Hue => {
                if drag == Drag::Hue {
                    let area = self.color_hue();
                    self.hsv.0 = proportion(x, area.left, area.right - 1);
                } else {
                    let area = self.color_plane();
                    self.hsv.1 = proportion(x, area.left, area.right - 1);
                    self.hsv.2 = 1.0 - proportion(y, area.top, area.bottom - 1);
                }
                let (h, s, v) = self.hsv;
                self.color_mut()[..3].copy_from_slice(&hsv(h, s, v)[..3]);
                self.event = Some(Event::Preview);
            }
        }
        self.sync_edit();
        self.redraw();
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            if !self.edit.0.is_null() {
                let _ = DestroyWindow(self.edit);
                self.edit = HWND::default();
            }
            if !self.hwnd.0.is_null() {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
            let _ = DeleteObject(self.font.into());
            let _ = DeleteObject(self.chinese_font.into());
        }
    }
}
fn inside(r: RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}
fn inflate(r: RECT, n: i32) -> RECT {
    RECT {
        left: r.left - n,
        top: r.top - n,
        right: r.right + n,
        bottom: r.bottom + n,
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let data = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Panel;
    if data.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let x = l.0 as i16 as i32;
    let y = (l.0 >> 16) as i16 as i32;
    // EDIT notifications are synchronous, including when the slider updates it.
    if msg == WM_COMMAND && (w.0 >> 16) as u32 == EN_CHANGE {
        if !(*data).changing_text {
            (*data).parse_edit();
        }
        return LRESULT(0);
    }
    let s = &mut *data;
    match msg {
        WM_CLOSE => s.event = Some(Event::Commit),
        WM_ERASEBKGND => return LRESULT(1),
        WM_CTLCOLOREDIT => {
            let dc = HDC(w.0 as *mut _);
            SetTextColor(dc, COLORREF(TEXT));
            SetBkColor(dc, COLORREF(PAPER));
            return LRESULT(GetStockObject(WHITE_BRUSH).0 as isize);
        }
        WM_MOUSEMOVE => {
            if let Some(drag) = s.drag {
                s.drag_to(drag, x, y);
            } else {
                let next = s
                    .items()
                    .into_iter()
                    .find(|&(_, r)| inside(r, x, y))
                    .map(|item| item.0);
                if s.hover != next {
                    s.hover = next;
                    s.redraw();
                }
            }
        }
        WM_LBUTTONDOWN => {
            if let Some(drag) = s.drag_hit(x, y) {
                s.drag = Some(drag);
                SetCapture(hwnd);
                s.drag_to(drag, x, y);
            }
        }
        WM_LBUTTONUP => {
            if let Some(drag) = s.drag.take() {
                s.drag_to(drag, x, y);
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            } else if let Some((action, _)) = s.items().into_iter().find(|&(_, r)| inside(r, x, y))
            {
                s.apply(action);
            }
        }
        WM_CAPTURECHANGED => s.drag = None,
        WM_MOUSEWHEEL
            if matches!(
                s.kind,
                Kind::SerialNumber
                    | Kind::SerialSize
                    | Kind::TextSize
                    | Kind::Width
                    | Kind::Opacity
                    | Kind::Color
            ) =>
        {
            s.step(((w.0 >> 16) as i16).signum() as i32);
        }
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut paint);
            s.present();
            let _ = EndPaint(hwnd, &paint);
        }
        WM_PRINTCLIENT => {
            let dc = HDC(w.0 as *mut _);
            s.paint(dc, |rect, text, color, alignment| {
                s.label(dc, rect, text, color, alignment)
            });
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    LRESULT(0)
}

fn hsv(h: f32, s: f32, v: f32) -> [u8; 4] {
    let angle = (h.rem_euclid(1.0)) * 6.0;
    let chroma = v * s;
    let x = chroma * (1.0 - (angle % 2.0 - 1.0).abs());
    let (r, g, b) = match angle as u8 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let sample = |n: f32| ((n + v - chroma) * 255.0).round() as u8;
    [sample(b), sample(g), sample(r), 255]
}
fn to_hsv([b, g, r, _]: [u8; 4]) -> (f32, f32, f32) {
    let (r, g, b) = (
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    let max = r.max(g).max(b);
    let delta = max - r.min(g).min(b);
    if delta == 0.0 {
        return (0.0, 0.0, max);
    }
    let sector = if max == r {
        (g - b) / delta
    } else if max == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    ((sector / 6.0).rem_euclid(1.0), delta / max, max)
}

impl Panel {
    unsafe fn paint(&self, dc: HDC, mut label: impl FnMut(RECT, &str, u32, DRAW_TEXT_FORMAT)) {
        let face = self.face_rect();
        self.surface(dc, face, RADIUS, PAPER, EDGE);
        let field = self.field_rect();
        if !self.edit.0.is_null() {
            if !matches!(self.kind, Kind::Color | Kind::TextFont) {
                label(
                    self.rect(14, 15, 170, 36),
                    self.field.title(),
                    TEXT,
                    DT_LEFT,
                );
            }
            let field_bg = if self.kind == Kind::Color {
                self.rect(14, 276, 164, 305)
            } else {
                RECT {
                    left: if self.kind == Kind::TextFont {
                        self.dip(9)
                    } else {
                        field.left - self.dip(4)
                    },
                    top: field.top - self.dip(3),
                    right: field.right + self.dip(4),
                    bottom: field.bottom + self.dip(3),
                }
            };
            self.surface(dc, field_bg, CONTROL_RADIUS, PAPER, EDGE);
            if self.kind == Kind::TextFont {
                let x = self.dip(19);
                let y = self.dip(22);
                let r = self.dip(4);
                self.ring(dc, x, y, r, MUTED);
                let pen = CreatePen(PS_SOLID, self.dip(1).max(1), COLORREF(MUTED));
                let old = SelectObject(dc, pen.into());
                let _ = MoveToEx(dc, x + self.dip(3), y + self.dip(3), None);
                let _ = LineTo(dc, x + self.dip(7), y + self.dip(7));
                SelectObject(dc, old);
                let _ = DeleteObject(pen.into());
            }
            if !matches!(self.kind, Kind::Color | Kind::TextFont) {
                label(
                    RECT {
                        left: field.right + self.dip(7),
                        right: face.right - self.dip(7),
                        top: field.top,
                        bottom: field.bottom,
                    },
                    self.field.unit(),
                    MUTED,
                    DT_LEFT,
                );
            }
        }
        if self.kind == Kind::More {
            label(
                self.rect(14, 10, self.preferred_size().0 - 14, 32),
                "更多属性",
                MUTED,
                DT_LEFT,
            );
        }
        if self.kind == Kind::Color {
            if !self.allow_fill {
                label(
                    self.rect(14, 9, 155, 34),
                    if self.text_color {
                        "文字颜色"
                    } else {
                        "线条颜色"
                    },
                    TEXT,
                    DT_LEFT,
                );
            }
            self.surface(dc, self.color_segment_track(), 0, SEPARATOR, SEPARATOR);
            label(self.rect(17, 178, 55, 202), "色相", MUTED, DT_LEFT);
            label(self.rect(17, 199, 59, 223), "透明度", MUTED, DT_LEFT);

            let (h, s, v) = self.hsv;
            let plane = self.color_plane();
            let hue = self.color_hue();
            let alpha = self.color_alpha();
            gradient(dc, plane, self.dip(8), |x, y| hsv(h, x, 1.0 - y));
            gradient(dc, hue, (hue.bottom - hue.top) / 2, |x, _| hsv(x, 1.0, 1.0));
            self.paint_alpha_track(dc, alpha);
            let cx = plane.left + ((plane.right - plane.left - 1) as f32 * s).round() as i32;
            let cy = plane.top + ((plane.bottom - plane.top - 1) as f32 * (1.0 - v)).round() as i32;
            // Plane cursor: white ring + slate hairline (frontend `.plane .dot`).
            self.ring(dc, cx, cy, self.dip(6), PAPER);
            self.ring(dc, cx, cy, self.dip(7), super::theme::Palette::LIGHT.ink);
            let xx = hue.left + ((hue.right - hue.left - 1) as f32 * h).round() as i32;
            self.thumb(dc, xx, (hue.top + hue.bottom) / 2);
            let alpha_v = self.number(Field::ChannelAlpha) as f32 / 100.0;
            let ax = alpha.left + ((alpha.right - alpha.left - 1) as f32 * alpha_v).round() as i32;
            self.thumb(dc, ax, (alpha.top + alpha.bottom) / 2);
            // Live color preview.
            let [b, g, r, _] = self.color();
            let preview = self.color_preview();
            self.surface(
                dc,
                preview,
                CONTROL_RADIUS,
                super::theme::rgb(r, g, b),
                EDGE,
            );
            // Opacity % field beside hex.
            self.surface(dc, self.color_opacity_box(), CONTROL_RADIUS, PAPER, EDGE);
            label(
                self.color_opacity_box(),
                &format!("{}%", self.number(Field::ChannelAlpha)),
                TEXT,
                DT_CENTER,
            );
        }
        if self.kind == Kind::ArrowHead {
            for (index, caption) in ["线条", "空心", "实心", "内凹"].into_iter().enumerate()
            {
                let x = 55 + index as i32 * 61;
                label(self.rect(x, 7, x + 57, 28), caption, MUTED, DT_CENTER);
            }
            label(self.rect(10, 31, 49, 61), "单向", TEXT, DT_CENTER);
            label(self.rect(10, 65, 49, 95), "双向", TEXT, DT_CENTER);
        }
        if self.kind == Kind::TextFont {
            if self.font_matches.is_empty() {
                label(
                    self.rect(12, 48, 225, 78),
                    if self.fonts.is_empty() {
                        "无法读取系统字体"
                    } else {
                        "未找到匹配的字体"
                    },
                    MUTED,
                    DT_LEFT,
                );
            } else if let Some((track, thumb, _)) = self.font_scrollbar() {
                self.surface(
                    dc,
                    RECT {
                        top: track.top,
                        bottom: track.bottom,
                        ..thumb
                    },
                    3,
                    HOVER,
                    HOVER,
                );
                let ink = if matches!(self.drag, Some(Drag::FontScroll { .. })) {
                    MUTED
                } else {
                    super::theme::Palette::LIGHT.ink_faint
                };
                self.surface(dc, thumb, 3, ink, ink);
            }
        }
        if self.kind == Kind::EraserClear {
            label(self.rect(12, 9, 222, 36), "清除所有标注？", TEXT, DT_LEFT);
        }
        let more = self.more_actions();
        for (i, (action, rect)) in self.items().into_iter().enumerate() {
            let selected = match action {
                Action::ArrowHead(head, direction) => {
                    self.values.arrow_head == head && self.values.arrow == direction
                }
                Action::HighlightShape(shape) => self.values.highlighter_shape == shape,
                Action::HighlightBlend(multiply) => self.values.highlighter_multiply == multiply,
                Action::MosaicEffect(effect) => self.values.mosaic_effect == effect,
                Action::TextFont(i) => self.values.font_family == self.fonts[i].name,
                Action::Paint(j) => self.values.geometry.paint == PAINTS[j],
                Action::Dash(j) => self.values.geometry.dash == DASHES[j],
                Action::Number(f, n) => self.number(f) == n,
                Action::Target(fill) => fill == self.fill,
                Action::Format(format) => format == self.color_format,
                Action::Swatch(color) => color[..3] == self.color()[..3],
                _ => false,
            };
            let fill = if self.kind == Kind::Dash && selected {
                BLUE_SOLID
            } else if selected {
                ACTIVE
            } else if self.hover == Some(action)
                || matches!(action, Action::TextFont(index) if self.font_cursor.and_then(|row| self.font_matches.get(row)) == Some(&index))
            {
                HOVER
            } else {
                PAPER
            };
            let chip = self.kind == Kind::More
                || self.kind == Kind::Dash
                || matches!(
                    action,
                    Action::MosaicEffect(_)
                        | Action::TextFont(_)
                        | Action::HighlightShape(_)
                        | Action::HighlightBlend(_)
                        | Action::ArrowHead(..)
                        | Action::Paint(_)
                        | Action::Number(_, _)
                        | Action::Target(_)
                        | Action::Format(_)
                        | Action::Sample
                        | Action::Open(_)
                        | Action::Shape(_)
                        | Action::Reset
                        | Action::Confirm
                        | Action::Cancel
                );
            if matches!(action, Action::Confirm) {
                self.surface(dc, rect, CONTROL_RADIUS, BLUE, BLUE);
            } else if matches!(action, Action::Cancel) {
                let face = if self.hover == Some(action) {
                    HOVER
                } else {
                    PAPER
                };
                self.surface(dc, rect, CONTROL_RADIUS, face, face);
            } else if matches!(action, Action::Sample) {
                let face = if self.hover == Some(action) {
                    HOVER
                } else {
                    PAPER
                };
                self.surface(
                    dc,
                    rect,
                    5,
                    if face == PAPER { TRACK_SOFT } else { face },
                    TRACK_SOFT,
                );
            } else if fill != PAPER && !matches!(action, Action::Swatch(_)) && chip {
                let radius = if self.kind == Kind::Dash {
                    PILL
                } else if matches!(action, Action::Target(_)) {
                    5
                } else if self.kind == Kind::More {
                    8
                } else {
                    CONTROL_RADIUS
                };
                self.surface(dc, rect, radius, fill, fill);
            }
            let color = if matches!(action, Action::Confirm) {
                PAPER
            } else if self.kind == Kind::Dash && selected {
                PAPER
            } else if selected {
                BLUE
            } else {
                TEXT
            };
            let txt = match action {
                Action::Paint(j) => {
                    let mid = (rect.left + rect.right) / 2;
                    let sample = RECT {
                        left: mid - self.dip(20),
                        right: mid + self.dip(20),
                        top: rect.top + self.dip(9),
                        bottom: rect.top + self.dip(33),
                    };
                    match j {
                        0 => self.surface(dc, sample, 4, fill, color),
                        1 => self.surface(dc, sample, 4, color, color),
                        _ => self.surface(dc, sample, 4, ACTIVE, color),
                    }
                    ["仅轮廓", "仅填充", "描边与填充"][j].to_owned()
                }
                Action::Dash(j) => {
                    // 图3: icon-only rows; selected = blue pill + white stroke.
                    let line = RECT {
                        left: rect.left + self.dip(14),
                        right: rect.right - self.dip(14),
                        top: rect.top + self.dip(6),
                        bottom: rect.bottom - self.dip(6),
                    };
                    let sample_bg = if selected { BLUE_SOLID } else { PAPER };
                    let sample_ink = if selected { PAPER } else { INK };
                    self.stroke_sample(dc, line, sample_bg, sample_ink, j, 2.2);
                    continue;
                }
                Action::Number(field, n) => {
                    if matches!(field, Field::Width) {
                        let demo = RECT {
                            left: rect.left + self.dip(7),
                            right: rect.right - self.dip(7),
                            top: rect.top + self.dip(8),
                            bottom: rect.top + self.dip(28),
                        };
                        self.stroke_sample(dc, demo, fill, color, 0, n.min(12) as f32 * 0.75);
                    }
                    if field == Field::Opacity {
                        format!("{n}%")
                    } else {
                        n.to_string()
                    }
                }
                Action::ArrowHead(head, direction) => {
                    draw_arrow_head(dc, rect, head, direction, color);
                    continue;
                }
                Action::HighlightShape(shape) => {
                    let preview = RECT {
                        bottom: rect.top + self.dip(29),
                        ..rect
                    };
                    draw_highlight_shape(dc, preview, shape, color);
                    let caption = match shape {
                        HighlighterShape::Line => "直线",
                        HighlighterShape::Rectangle => "矩形",
                        HighlighterShape::Freehand => "自由绘制",
                    };
                    label(
                        RECT {
                            top: preview.bottom,
                            ..rect
                        },
                        caption,
                        color,
                        DT_CENTER,
                    );
                    continue;
                }
                Action::HighlightBlend(true) => "正片叠底".into(),
                Action::HighlightBlend(false) => "半透明".into(),
                Action::MosaicEffect(effect) => match effect {
                    MosaicEffect::Pixelate => "马赛克",
                    MosaicEffect::Blur => "模糊",
                }
                .into(),
                Action::TextFont(i) => {
                    let font = &self.fonts[i];
                    let mut title = rect;
                    title.left += self.dip(12);
                    title.right -= self.dip(46);
                    label(title, &font.label, color, DT_LEFT);
                    let family = crate::platform::tray::to_wide(&font.name);
                    let preview =
                        super::session::make_ui_font(self.dip(15), 400, PCWSTR(family.as_ptr()));
                    if !preview.0.is_null() {
                        let old = SelectObject(dc, preview.into());
                        SetBkMode(dc, TRANSPARENT);
                        SetTextColor(dc, COLORREF(MUTED));
                        let mut sample = [b'A' as u16, b'a' as u16];
                        let mut area = RECT {
                            left: rect.right - self.dip(43),
                            right: rect.right - self.dip(6),
                            ..rect
                        };
                        let _ = DrawTextW(
                            dc,
                            &mut sample,
                            &mut area,
                            DT_SINGLELINE | DT_VCENTER | DT_CENTER,
                        );
                        SelectObject(dc, old);
                        let _ = DeleteObject(preview.into());
                    }
                    continue;
                }
                Action::Format(format) => format.label().into(),
                Action::Target(target) => {
                    // Compact icon + label centered in the segmented chip.
                    let cy = (rect.top + rect.bottom) / 2;
                    let icon_l = rect.left + self.dip(10);
                    let icon = RECT {
                        left: icon_l,
                        right: icon_l + self.dip(12),
                        top: cy - self.dip(5),
                        bottom: cy + self.dip(5),
                    };
                    if target {
                        self.surface(dc, icon, 3, color, color);
                    } else {
                        self.surface(dc, icon, 3, fill, color);
                    }
                    let mut caption = rect;
                    caption.left = icon.right + self.dip(6);
                    caption.right -= self.dip(6);
                    label(
                        caption,
                        if target { "填充" } else { "轮廓" },
                        color,
                        DT_LEFT,
                    );
                    continue;
                }
                Action::Swatch([b, g, r, _]) => {
                    let cx = (rect.left + rect.right) / 2;
                    let cy = (rect.top + rect.bottom) / 2;
                    let swatch = |r| RECT {
                        left: cx - self.dip(r),
                        top: cy - self.dip(r),
                        right: cx + self.dip(r),
                        bottom: cy + self.dip(r),
                    };
                    if selected {
                        self.surface(dc, swatch(11), 6, PAPER, BLUE);
                    }
                    let fill = super::theme::rgb(r, g, b);
                    let edge = if [b, g, r] == [255, 255, 255] {
                        EDGE
                    } else {
                        fill
                    };
                    self.surface(dc, swatch(8), 4, fill, edge);
                    continue;
                }
                Action::Sample => {
                    self.draw_eyedropper(dc, rect, INK);
                    continue;
                }
                Action::Confirm => {
                    label(rect, "确认", PAPER, DT_CENTER);
                    continue;
                }
                Action::Cancel => {
                    label(rect, "取消", TEXT, DT_CENTER);
                    continue;
                }
                _ => more.get(i).map(|item| item.0).unwrap_or("").to_owned(),
            };
            let mut text = rect;
            let align = if matches!(self.kind, Kind::More | Kind::TextFont) {
                text.left += self.dip(12);
                text.right -= self.dip(8);
                DT_LEFT
            } else {
                if matches!(action, Action::Paint(_) | Action::Dash(_)) {
                    text.top += self.dip(36);
                }
                if matches!(action, Action::Number(Field::Width, _)) {
                    text.top += self.dip(28);
                }
                DT_CENTER
            };
            label(text, &txt, color, align);
        }
        if !self.edit.0.is_null() && self.kind != Kind::TextFont {
            let field = if self.kind == Kind::Color {
                Field::ChannelAlpha
            } else {
                self.field
            };
            let (min, max) = field.range();
            let v = self.number(field).clamp(min, max);
            let fraction = if max == min {
                0.0
            } else {
                (v - min) as f32 / (max - min) as f32
            };
            let fraction = if matches!(field, Field::Width) {
                fraction.sqrt()
            } else {
                fraction
            };
            if self.kind != Kind::Color {
                self.draw_slider(dc, fraction);
            }
            let _ = v;
        }
    }

    unsafe fn paint_alpha_track(&self, dc: HDC, rect: RECT) {
        let [b, g, r, _] = self.color();
        let radius = (rect.bottom - rect.top) / 2;
        gradient(dc, rect, radius, |x, _| {
            let blend = |c: u8| (f32::from(c) * x + 232.0 * (1.0 - x)).round() as u8;
            [blend(b), blend(g), blend(r), 255]
        });
    }

    unsafe fn thumb(&self, dc: HDC, x: i32, y: i32) {
        // Frontend `.thumb`: 16px white disc, 2px blue ring, light slate shadow ring.
        let r = self.dip(6);
        self.surface(
            dc,
            RECT {
                left: x - r,
                top: y - r,
                right: x + r + 1,
                bottom: y + r + 1,
            },
            8,
            PAPER,
            BLUE,
        );
    }

    unsafe fn draw_eyedropper(&self, dc: HDC, rect: RECT, color: u32) {
        let cx = (rect.left + rect.right) / 2;
        let cy = (rect.top + rect.bottom) / 2;
        let dip = |n: i32| self.dip(n);
        let brush = LOGBRUSH {
            lbStyle: BS_SOLID,
            lbColor: COLORREF(color),
            lbHatch: 0,
        };
        let pen = ExtCreatePen(
            PS_GEOMETRIC | PS_ENDCAP_ROUND | PS_JOIN_ROUND,
            dip(2).max(1) as u32,
            &brush,
            None,
        );
        let old = SelectObject(dc, pen.into());
        let point = |(x, y)| POINT {
            x: cx + dip(x),
            y: cy + dip(y),
        };
        for path in [
            &[(-7, 7), (-6, 3), (0, -3), (4, 1), (-2, 7), (-7, 7)][..],
            &[(-2, -5), (6, 3)][..],
            &[(0, -3), (4, -7), (6, -8), (8, -6), (7, -4), (3, 0)][..],
        ] {
            let points: Vec<_> = path.iter().copied().map(point).collect();
            let _ = Polyline(dc, &points);
        }
        SelectObject(dc, old);
        let _ = DeleteObject(pen.into());
    }

    unsafe fn surface(&self, dc: HDC, rect: RECT, r: i32, fill: u32, edge: u32) {
        // Hairline stroke — keep width constant across states (no geometry jump).
        rounded(dc, rect, self.dip(r * 2), fill, edge, self.dip(1).max(1));
    }
    unsafe fn label(
        &self,
        dc: HDC,
        mut rect: RECT,
        text: &str,
        color: u32,
        alignment: DRAW_TEXT_FORMAT,
    ) {
        if text.is_empty() || rect.right <= rect.left || rect.bottom <= rect.top {
            return;
        }
        let font = if text.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c)) {
            self.chinese_font
        } else {
            self.font
        };
        let prev = SelectObject(dc, font.into());
        SetTextColor(dc, COLORREF(color));
        SetBkMode(dc, TRANSPARENT);
        let mut utf16: Vec<_> = text.encode_utf16().collect();
        let _ = DrawTextW(
            dc,
            &mut utf16,
            &mut rect,
            alignment | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        SelectObject(dc, prev);
    }
    unsafe fn ring(&self, dc: HDC, x: i32, y: i32, r: i32, color: u32) {
        let pen = CreatePen(PS_SOLID, self.dip(1).max(1), COLORREF(color));
        let old = SelectObject(dc, pen.into());
        let brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
        let _ = Ellipse(dc, x - r, y - r, x + r + 1, y + r + 1);
        SelectObject(dc, brush);
        SelectObject(dc, old);
        let _ = DeleteObject(pen.into());
    }
    unsafe fn draw_slider(&self, dc: HDC, fraction: f32) {
        let area = self.slider_rect();
        let y = (area.top + area.bottom) / 2;
        let thickness = self.dip(4).max(1);
        let track = RECT {
            left: area.left,
            top: y - thickness / 2,
            right: area.right,
            bottom: y - thickness / 2 + thickness,
        };
        self.surface(dc, track, 4, TRACK, TRACK);
        let x = area.left + ((area.right - area.left - 1) as f32 * fraction).round() as i32;
        if x > area.left {
            self.surface(dc, RECT { right: x, ..track }, 4, BLUE, BLUE);
        }
        let r = self.dip(7);
        // Soft thumb: filled face + hairline ring.
        self.surface(
            dc,
            RECT {
                left: x - r,
                top: y - r,
                right: x + r + 1,
                bottom: y + r + 1,
            },
            7,
            PAPER,
            BLUE,
        );
    }
    unsafe fn stroke_sample(
        &self,
        dc: HDC,
        rect: RECT,
        background: u32,
        color: u32,
        style: usize,
        width: f32,
    ) {
        if let Some(preview) = &self.stroke_samples {
            if preview
                .paint(dc, rect, background, color, style, width, self.dpi)
                .is_ok()
            {
                return;
            }
        }
        let pen = CreatePen(
            PS_SOLID,
            (width * self.dpi as f32 / 96.0).round().max(1.0) as i32,
            COLORREF(color),
        );
        let old = SelectObject(dc, pen.into());
        let y = (rect.top + rect.bottom) / 2;
        let _ = Polyline(dc, &[POINT { x: rect.left, y }, POINT { x: rect.right, y }]);
        SelectObject(dc, old);
        let _ = DeleteObject(pen.into());
    }
}

unsafe fn gradient(dc: HDC, rect: RECT, radius: i32, color: impl Fn(f32, f32) -> [u8; 4]) {
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    let mut data = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let sample = color(
                x as f32 / (width - 1).max(1) as f32,
                y as f32 / (height - 1).max(1) as f32,
            );
            let r = radius as f32;
            let dx = (r - (x.min(width - 1 - x) as f32 + 0.5)).max(0.0);
            let dy = (r - (y.min(height - 1 - y) as f32 + 0.5)).max(0.0);
            let coverage = (r + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);
            data.push(
                sample.map(|value| (255.0 - (255.0 - f32::from(value)) * coverage).round() as u8),
            );
        }
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let _ = StretchDIBits(
        dc,
        rect.left,
        rect.top,
        width,
        height,
        0,
        0,
        width,
        height,
        Some(data.as_ptr().cast()),
        &info,
        DIB_RGB_COLORS,
        SRCCOPY,
    );
}

#[cfg(test)]
#[test]
fn color_formats_parse_and_reject_invalid_values() {
    for (format, entry) in [
        (ColorFormat::Hex, "#FF0000"),
        (ColorFormat::Rgb, "255, 0, 0"),
        (ColorFormat::Hsl, "0°, 100%, 50%"),
    ] {
        let red = [0, 0, 255, 255];
        assert_eq!(format.parse(entry), Some(red));
        assert_eq!(format.parse(&format.display(red)), Some(red));
    }
    assert_eq!(ColorFormat::Rgb.parse("256, 0, 0"), None);
    assert_eq!(ColorFormat::Hsl.parse("0, 100, NaN"), None);
    assert_eq!(ColorFormat::Hex.parse("nothex"), None);
}

pub(super) unsafe fn draw_arrow_head(
    dc: HDC,
    rect: RECT,
    head: ArrowHead,
    direction: ArrowStyle,
    ink: u32,
) {
    let x = (rect.left + rect.right) / 2;
    let y = (rect.top + rect.bottom) / 2;
    let span = (rect.right - rect.left).min(rect.bottom - rect.top).max(4) as f32;
    let reach = span * 0.41;
    let length = span * 0.28;
    let point = |sign: f32, (along, across): (f32, f32)| POINT {
        x: x + (sign * (reach - along * length)).round() as i32,
        y: y + (across * length).round() as i32,
    };
    let pen = CreatePen(
        PS_SOLID,
        (span * 0.055).round().max(1.0) as i32,
        COLORREF(ink),
    );
    let old_pen = SelectObject(dc, pen.into());
    let double = direction == ArrowStyle::Double;
    let inset = head.shaft_inset();
    let _ = Polyline(
        dc,
        &[
            point(-1.0, (if double { inset } else { 0.0 }, 0.0)),
            point(1.0, (inset, 0.0)),
        ],
    );
    let brush = head.filled().then(|| CreateSolidBrush(COLORREF(ink)));
    let old_brush = brush.map(|brush| SelectObject(dc, brush.into()));
    for sign in [1.0, -1.0].into_iter().take(if double { 2 } else { 1 }) {
        let mut points: Vec<_> = head.profile().iter().map(|&p| point(sign, p)).collect();
        if head.filled() {
            let _ = Polygon(dc, &points);
        } else {
            if head != ArrowHead::Open {
                points.push(points[0]);
            }
            let _ = Polyline(dc, &points);
        }
    }
    if let (Some(old), Some(brush)) = (old_brush, brush) {
        SelectObject(dc, old);
        let _ = DeleteObject(brush.into());
    }
    SelectObject(dc, old_pen);
    let _ = DeleteObject(pen.into());
}

pub(super) unsafe fn draw_highlight_shape(dc: HDC, rect: RECT, shape: HighlighterShape, ink: u32) {
    let x = (rect.left + rect.right) / 2;
    let y = (rect.top + rect.bottom) / 2;
    let unit = ((rect.bottom - rect.top) as f32 / 28.0).max(1.0);
    let px = |v: i32| (v as f32 * unit).round() as i32;
    if shape == HighlighterShape::Rectangle {
        rounded(
            dc,
            RECT {
                left: x - px(8),
                top: y - px(5),
                right: x + px(8),
                bottom: y + px(5),
            },
            px(3),
            ink,
            ink,
            1,
        );
        return;
    }
    let brush = LOGBRUSH {
        lbStyle: BS_SOLID,
        lbColor: COLORREF(ink),
        lbHatch: 0,
    };
    let pen = ExtCreatePen(
        PS_GEOMETRIC | PS_ENDCAP_ROUND | PS_JOIN_ROUND,
        px(3) as u32,
        &brush,
        None,
    );
    let old = SelectObject(dc, pen.into());
    let line: &[(i32, i32)] = if shape == HighlighterShape::Line {
        &[(-7, 4), (7, -4)]
    } else {
        &[(-8, 4), (-4, -3), (0, -4), (3, 2), (7, 0)]
    };
    let points: Vec<_> = line
        .iter()
        .map(|&(dx, dy)| POINT {
            x: x + px(dx),
            y: y + px(dy),
        })
        .collect();
    let _ = Polyline(dc, &points);
    SelectObject(dc, old);
    let _ = DeleteObject(pen.into());
}
