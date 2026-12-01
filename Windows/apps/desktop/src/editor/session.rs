use super::geometry_edit::{self, Drag as GeometryDrag, Grip};
use super::property_panel::{Event as PanelEvent, Kind as PanelKind, Panel};
use crate::editor::attrs::{
    widths_for, ArrowStyle, AttrStore, FillMode, PropKind, FONT_SIZES, HIGHLIGHTER_ALPHAS,
    MOSAIC_BLOCKS, PRESET_COLORS,
};
use crate::editor::icons as toolbar_icons;
use crate::editor::layout::{self as toolbar_layout, Layout, CANCEL, FINISH, LABELS, PIN};
use crate::editor::props_bar::{self, PropsBar};
use crate::editor::renderer::AnnotationRenderer;
use crate::editor::tooltip::ToolbarTooltip;
use std::{
    io::Write,
    mem::size_of,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tacklume_annotations::doc::HighlighterShape;
use tacklume_annotations::{
    command::History,
    doc::{
        AnnotationDocument, AnnotationObject, AnnotationType as Tool, Geometry, MosaicEffect,
        MosaicProps, TextProps,
    },
};
use tacklume_capture::{
    capture::FrozenOutput,
    coordinate::{point_in_rect, NormRect},
    overlay::{set_host_ptr, DetectionMode, OverlayHost, PositionAid},
    readback::readback_selection,
    selection::{DragMode, HitZone, SelectionModel},
    timing::{qpc, qpc_freq, qpc_ms},
};
use tacklume_output::{
    clipboard::copy_image_for_window,
    encode::{EncodeOptions, ImageFormat},
    image::{OwnedImage, SourceType},
    output::default_clipboard_combo,
};
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, GCS_COMPSTR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, VK_ADD, VK_CONTROL, VK_DELETE, VK_OEM_MINUS, VK_OEM_PLUS,
    VK_SHIFT, VK_SUBTRACT,
};
use windows::{
    core::{w, PCWSTR, PWSTR},
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{
                GetCapture, GetDoubleClickTime, ReleaseCapture, SetCapture, SetFocus,
                TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE, VK_RETURN, VK_SPACE,
            },
            WindowsAndMessaging::*,
        },
    },
};

const TOOLS: [Tool; 7] = [
    Tool::Rect,
    Tool::Line,
    Tool::Arrow,
    Tool::Pen,
    Tool::Highlighter,
    Tool::Text,
    Tool::Mosaic,
];
const UNDO: usize = toolbar_layout::ACTION_START + 0;
const REDO: usize = toolbar_layout::ACTION_START + 1;
const COPY: usize = toolbar_layout::ACTION_START + 3;
const SAVE: usize = toolbar_layout::ACTION_START + 4;
const QUICK_SAVE: usize = usize::MAX;
const MOUSE_LEAVE: u32 = 0x02A3;
static TRACE: AtomicBool = AtomicBool::new(false);
static SEQ: AtomicU32 = AtomicU32::new(0);
static REGIONS: std::sync::Mutex<Vec<NormRect>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn clear_region_history() {
    REGIONS.lock().unwrap().clear();
}

fn remember_region(rect: NormRect, limit: usize) {
    if limit == 0 {
        return;
    }
    let mut regions = REGIONS.lock().unwrap();
    regions.retain(|old| old.to_rect() != rect.to_rect());
    while regions.len() >= limit {
        regions.remove(0);
    }
    regions.push(rect);
}

pub fn enable_trace() {
    TRACE.store(true, Ordering::Relaxed);
}

#[derive(Debug)]
pub enum AnnotateOutcome {
    Cancelled,
    Copied(POINT),
    TextCopied(POINT),
    Saved(PathBuf),
    Pinned { x: i32, y: i32, image: OwnedImage },
}

#[derive(Default)]
pub struct EditorTimings {
    pub release_to_toolbar_ms: Option<f64>,
    pub preview_ms: Vec<f64>,
}

struct Draft {
    tool: Tool,
    start: POINT,
    end: POINT,
    points: Vec<(f32, f32)>,
    shift: bool,
    center: bool,
    highlighter_shape: HighlighterShape,
    pen_straight_start: Option<usize>,
    path_mask: bool,
}

impl Draft {
    fn new(tool: Tool, p: POINT) -> Self {
        Self {
            tool,
            start: p,
            end: p,
            points: vec![(p.x as f32, p.y as f32)],
            shift: false,
            center: false,
            highlighter_shape: HighlighterShape::Line,
            pen_straight_start: None,
            path_mask: false,
        }
    }

    fn update(&mut self, p: POINT, shift: bool, alt: bool) {
        self.center = alt && is_geometry(self.tool);
        self.shift = shift;
        let mut p = p;
        if shift {
            match self.tool {
                Tool::Rect | Tool::Ellipse | Tool::Highlighter
                    if self.tool != Tool::Highlighter
                        || self.highlighter_shape == HighlighterShape::Rectangle =>
                {
                    let dx = p.x - self.start.x;
                    let dy = p.y - self.start.y;
                    let side = dx.abs().max(dy.abs());
                    let sx = if dx >= 0 { 1 } else { -1 };
                    let sy = if dy >= 0 { 1 } else { -1 };
                    p.x = self.start.x + side * sx;
                    p.y = self.start.y + side * sy;
                }
                Tool::Line | Tool::Arrow | Tool::Highlighter
                    if self.tool != Tool::Highlighter
                        || self.highlighter_shape == HighlighterShape::Line =>
                {
                    let dx = (p.x - self.start.x) as f32;
                    let dy = (p.y - self.start.y) as f32;
                    let len = dx.hypot(dy);
                    if len > 0.0 {
                        let angle = dy.atan2(dx);
                        let snapped = (angle / std::f32::consts::FRAC_PI_4).round()
                            * std::f32::consts::FRAC_PI_4;
                        p.x = self.start.x + (len * snapped.cos()).round() as i32;
                        p.y = self.start.y + (len * snapped.sin()).round() as i32;
                    }
                }
                _ => {}
            }
        }
        if self.tool == Tool::Pen || self.path_mask {
            if shift {
                let start = *self.pen_straight_start.get_or_insert(self.points.len() - 1);
                self.points.truncate(start + 1);
                let end = (p.x as f32, p.y as f32);
                if self.points[start] != end {
                    self.points.push(end);
                }
                self.end = p;
                return;
            }
            self.pen_straight_start = None;
        }
        if p == self.end {
            return;
        }
        self.end = p;
        if self.path_mask
            || self.tool == Tool::Pen
            || (self.tool == Tool::Highlighter
                && self.highlighter_shape == HighlighterShape::Freehand)
        {
            self.points.push((p.x as f32, p.y as f32));
        }
    }

    fn object(&self, attrs: &AttrStore) -> Option<AnnotationObject> {
        let dx = (self.end.x - self.start.x).abs();
        let dy = (self.end.y - self.start.y).abs();
        if self.tool == Tool::Serial {
            let a = &attrs.serial;
            let (x, y) = (self.start.x as f32, self.start.y as f32);
            let radius = a.stroke_width.clamp(14.0, 100.0) * 0.5;
            let mut object = AnnotationObject::new_shape(
                Tool::Serial,
                Geometry {
                    x0: x - radius,
                    y0: y - radius,
                    x1: x + radius,
                    y1: y + radius,
                },
            );
            object.stroke_color = a.color;
            let (tx, ty) = (self.end.x as f32, self.end.y as f32);
            object.serial = Some(tacklume_annotations::doc::SerialMark {
                number: a.serial_number,
                shape: a.geometry.paint,
                tip: ((tx - x).hypot(ty - y) > radius + 3.0).then_some((tx, ty)),
            });
            return Some(object);
        }
        let valid = match self.tool {
            Tool::Line | Tool::Arrow => dx.max(dy) >= 3,
            Tool::Pen => true,
            Tool::Mosaic | Tool::Eraser if self.path_mask => self.points.len() >= 2,
            Tool::Highlighter => match self.highlighter_shape {
                HighlighterShape::Freehand => self.points.len() >= 2,
                HighlighterShape::Line => dx.max(dy) >= 3,
                HighlighterShape::Rectangle => dx >= 3 && dy >= 3,
            },
            Tool::Text => false,
            _ => dx >= 3 && dy >= 3,
        };
        if !valid {
            return None;
        }
        let geo = Geometry {
            x0: if self.center {
                (2 * self.start.x - self.end.x) as f32
            } else {
                self.start.x as f32
            },
            y0: if self.center {
                (2 * self.start.y - self.end.y) as f32
            } else {
                self.start.y as f32
            },
            x1: self.end.x as f32,
            y1: self.end.y as f32,
        };
        let a = attrs.get(self.tool);
        let mut item = AnnotationObject::new_shape(self.tool, geo.clone());
        item.stroke_color = a.color;
        item.stroke_width = a.stroke_width;
        if is_geometry(self.tool) {
            item.geometry_options = Some(a.geometry);
        }
        item.filled = a.fill_mode == FillMode::Filled;
        item.fill_color = if item.filled {
            let mut c = a.color;
            c[3] = if a.fill_color[3] == 0 {
                90
            } else {
                a.fill_color[3]
            };
            c
        } else {
            [0, 0, 0, 0]
        };
        if matches!(self.tool, Tool::Line | Tool::Arrow) {
            item.stroke_dash = a.geometry.dash;
        }
        if self.tool == Tool::Arrow {
            item.arrow_double = a.arrow == ArrowStyle::Double;
            item.arrow_head = a.arrow_head;
            item.opacity = a.geometry.opacity;
        }
        match self.tool {
            Tool::Mosaic => {
                item.mosaic = Some(MosaicProps {
                    region: geo,
                    block_size: a.mosaic_block,
                    effect: a.mosaic_effect,
                    blur_radius: a.mosaic_blur,
                });
                if self.path_mask {
                    item.points.clone_from(&self.points);
                }
            }
            Tool::Eraser if self.path_mask => item.points.clone_from(&self.points),
            Tool::SolidBlock => item.fill_color = a.block_color,
            Tool::Pen => {
                item.points.clone_from(&self.points);
                item.stroke_dash = a.geometry.dash;
                item.opacity = a.geometry.opacity;
                item.smooth_pen = a.smooth_pen;
            }
            Tool::Highlighter => {
                item.points.clone_from(&self.points);
                item.stroke_color = a.color;
                item.stroke_width = a.stroke_width;
                item.opacity = a.geometry.opacity;
                item.highlighter_shape = self.highlighter_shape;
                item.highlighter_multiply = a.highlighter_multiply;
            }
            _ => {}
        }
        Some(item)
    }
}

struct TextEditor {
    hwnd: HWND,
    bounds: Geometry,
    font: HFONT,
    font_size: i32,
    font_family: String,
    font_weight: u16,
    italic: bool,
    original: Option<AnnotationObject>,
    max_height: i32,
    color: [u8; 4],
}

impl Drop for TextEditor {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            let _ = DeleteObject(self.font.into());
        }
    }
}

impl TextEditor {
    unsafe fn set_style(&mut self, attrs: &super::attrs::ToolAttrs) {
        if self.color != attrs.color {
            self.color = attrs.color;
            invalidate(self.hwnd);
        }
        let size = attrs.font_size.round().clamp(10.0, 96.0) as i32;
        if size == self.font_size
            && self.font_family == attrs.font_family
            && self.font_weight == attrs.font_weight
            && self.italic == attrs.text_italic
        {
            return;
        }
        let font = text_editor_font(attrs);
        if !font.0.is_null() {
            SendMessageW(
                self.hwnd,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
            let _ = DeleteObject(std::mem::replace(&mut self.font, font).into());
            self.font_size = size;
            self.font_family.clone_from(&attrs.font_family);
            self.font_weight = attrs.font_weight;
            self.italic = attrs.text_italic;
            self.fit_height();
        }
    }

    unsafe fn fit_height(&self) {
        let lines = SendMessageW(self.hwnd, 0x00ba, None, None).0.max(1) as i32; // EM_GETLINECOUNT
        let height = (lines.saturating_mul(self.font_size + self.font_size / 3) + 10)
            .clamp(self.font_size.min(self.max_height), self.max_height);
        let mut bounds = RECT::default();
        if GetWindowRect(self.hwnd, &mut bounds).is_ok() && bounds.bottom - bounds.top != height {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                bounds.right - bounds.left,
                height,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

unsafe fn text_editor_font(attrs: &super::attrs::ToolAttrs) -> HFONT {
    let family = crate::platform::tray::to_wide(&attrs.font_family);
    CreateFontW(
        -(attrs.font_size.round().clamp(10.0, 96.0) as i32),
        0,
        0,
        0,
        attrs.font_weight as i32,
        u32::from(attrs.text_italic),
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        ANTIALIASED_QUALITY,
        DEFAULT_PITCH.0 as u32,
        PCWSTR(family.as_ptr()),
    )
}

unsafe fn ime_composing(hwnd: HWND) -> bool {
    let context = ImmGetContext(hwnd);
    if context.0.is_null() {
        return false;
    }
    let composing = ImmGetCompositionStringW(context, GCS_COMPSTR, None, 0) > 0;
    let _ = ImmReleaseContext(hwnd, context);
    composing
}

struct PropertyEdit {
    tool: Tool,
    before: super::attrs::ToolAttrs,
    original: Option<AnnotationObject>,
    anchor: RECT,
}

struct Session {
    doc: Option<AnnotationDocument>,
    history: History,
    tool: Option<Tool>,
    geometry_tool: Tool,
    serial_hover: Option<POINT>,
    serial_move: Option<(AnnotationObject, POINT)>,
    geometry_drag: Option<GeometryDrag>,
    sampling_geometry_color: bool,
    sample_fill: Option<bool>,
    property_panel: Option<Box<Panel>>,
    property_edit: Option<PropertyEdit>,
    mosaic_slider: Option<RECT>,
    recent_geometry_colors: Vec<[u8; 4]>,
    draft: Option<Draft>,
    eraser: bool,
    selection: Option<NormRect>,
    crop: Option<NormRect>,
    canvas: HWND,
    toolbar: HWND,
    props: PropsBar,
    tooltip: Option<ToolbarTooltip>,
    layout: Layout,
    dpi: u32,
    hover: Option<usize>,
    pressed: Option<usize>,
    command: Option<usize>,
    ocr: Option<super::ocr::Request>,
    ocr_visible: bool,
    ocr_language: String,
    prop_click: Option<usize>,
    attrs: AttrStore,
    selected_id: Option<u64>,
    moving_selected: bool,
    move_last: POINT,
    edit: Option<TextEditor>,
    preview: Vec<u8>,
    renderer: Option<AnnotationRenderer>,
    canvas_buffer: Option<CanvasBuffer>,
    rendered_revision: Option<u64>,
    scratch: Vec<u8>,
    metrics: EditorTimings,
    log: Option<Vec<String>>,
    paint_start: Option<i64>,
}

impl Session {
    fn new() -> Self {
        Self {
            doc: None,
            history: History::new(),
            tool: None,
            geometry_tool: Tool::Rect,
            serial_hover: None,
            serial_move: None,
            geometry_drag: None,
            sampling_geometry_color: false,
            sample_fill: None,
            property_panel: None,
            property_edit: None,
            mosaic_slider: None,
            recent_geometry_colors: Vec::new(),
            draft: None,
            eraser: false,
            selection: None,
            crop: None,
            canvas: HWND::default(),
            toolbar: HWND::default(),
            props: PropsBar::empty(),
            tooltip: None,
            layout: Layout::default(),
            dpi: 96,
            hover: None,
            pressed: None,
            command: None,
            ocr: None,
            ocr_visible: true,
            ocr_language: String::new(),
            prop_click: None,
            attrs: AttrStore::default(),
            selected_id: None,
            moving_selected: false,
            move_last: POINT::default(),
            edit: None,
            preview: Vec::new(),
            renderer: None,
            canvas_buffer: None,
            rendered_revision: None,
            scratch: Vec::new(),
            metrics: EditorTimings::default(),
            log: TRACE.load(Ordering::Relaxed).then(Vec::new),
            paint_start: None,
        }
    }
    fn trace(&mut self, message: impl FnOnce() -> String) {
        if let Some(log) = &mut self.log {
            if log.len() < 16_384 {
                log.push(message());
            }
        }
    }

    fn state(&self, selection: &SelectionModel) -> &'static str {
        match selection.mode {
            DragMode::Creating => "Selecting",
            DragMode::Moving => "MovingSelection",
            DragMode::Resizing(_) => "ResizingSelection",
            DragMode::None if self.edit.is_some() => "TextEditing",
            DragMode::None if self.tool.is_some() || self.eraser => "Annotating",
            DragMode::None if selection.rect.is_some() => "Selected",
            DragMode::None => "Selecting",
        }
    }

    fn count(&self) -> usize {
        self.doc.as_ref().map_or(0, |doc| doc.annotations.len())
    }

    fn load_crop(&mut self, frozen: &[FrozenOutput], selection: NormRect) -> Result<(), String> {
        if same_rect(self.crop, Some(selection)) {
            return Ok(());
        }
        let (mut image, _) = readback_selection(frozen, selection)?;
        // Desktop Duplication BGRA has no meaningful alpha. Keep gaps transparent, but
        // make pixels covered by a real output opaque for WIC, clipboard and pin.
        for output in frozen {
            if let Some(intersection) =
                tacklume_capture::coordinate::intersect_rect(selection.to_rect(), output.desktop)
            {
                let left = (intersection.left - selection.left) as usize;
                let right = (intersection.right - selection.left) as usize;
                let top = (intersection.top - selection.top) as usize;
                let bottom = (intersection.bottom - selection.top) as usize;
                for row in image
                    .pixels
                    .chunks_exact_mut(image.stride as usize)
                    .take(bottom)
                    .skip(top)
                {
                    for alpha in row[left * 4 + 3..right * 4].iter_mut().step_by(4) {
                        *alpha = 255;
                    }
                }
            }
        }
        let mut doc = AnnotationDocument::new(image.width, image.height, image.pixels);
        if let Some(old) = self.doc.take() {
            doc.annotations = old.annotations;
            doc.revision = old.revision;
        }
        self.doc = Some(doc);
        self.crop = Some(selection);
        self.rebuild_preview()
    }

    fn rebuild_preview(&mut self) -> Result<(), String> {
        let Some(doc) = &self.doc else { return Ok(()) };
        self.rendered_revision = None;
        if doc.annotations.is_empty() {
            self.preview.clone_from(&doc.original_image);
        } else {
            if self.renderer.is_none() {
                self.renderer = Some(AnnotationRenderer::new()?);
            }
            self.renderer
                .as_ref()
                .unwrap()
                .compose(doc, &mut self.preview)?;
        }
        self.rendered_revision = Some(doc.revision);
        invalidate(self.canvas);
        Ok(())
    }

    unsafe fn create_windows(&mut self) -> Result<(), String> {
        let module = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let classes: [(PCWSTR, WNDPROC, WNDCLASS_STYLES); 3] = [
            (
                w!("TacklumeE31Canvas"),
                Some(canvas_proc),
                WNDCLASS_STYLES(0),
            ),
            (w!("TacklumeE31Toolbar"), Some(toolbar_proc), CS_DROPSHADOW),
            (w!("TacklumePropsBar"), Some(props_proc), WNDCLASS_STYLES(0)),
        ];
        for (name, proc, style) in classes {
            RegisterClassW(&WNDCLASSW {
                lpszClassName: name,
                style,
                lpfnWndProc: proc,
                hInstance: module.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                ..Default::default()
            });
        }
        let make = |class, title, style| {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | style,
                class,
                title,
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(module.into()),
                None,
            )
            .map_err(|e| format!("editor CreateWindowExW: {e}"))
        };
        self.canvas = make(
            w!("TacklumeE31Canvas"),
            w!("Tacklume annotation"),
            Default::default(),
        )?;
        self.toolbar = make(
            w!("TacklumeE31Toolbar"),
            w!("Tacklume screenshot tools"),
            WS_EX_LAYERED,
        )?;
        self.props.hwnd = make(w!("TacklumePropsBar"), w!("Tacklume props"), WS_EX_LAYERED)?;
        for hwnd in [self.canvas, self.toolbar, self.props.hwnd] {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, self as *mut Self as isize);
        }
        self.tooltip = ToolbarTooltip::new(self.toolbar)
            .map_err(|err| eprintln!("Toolbar tooltip: {err}"))
            .ok();
        Ok(())
    }

    unsafe fn sync_props_bar(&mut self, monitor: RECT) -> Result<(), String> {
        let index = if self.eraser {
            Some(toolbar_layout::ERASER)
        } else {
            self.tool.and_then(tool_index)
        };
        if let Some(button) = index.and_then(|index| self.layout.buttons.get(index)) {
            let anchor = self.layout.window.left + (button.left + button.right) / 2;
            self.props.reposition(
                if self.eraser {
                    Some(Tool::Eraser)
                } else {
                    self.tool
                },
                anchor,
                self.layout.window,
                monitor,
                self.dpi,
                &self.attrs,
            )?;
        } else {
            self.props.hide();
        }
        Ok(())
    }

    fn selected_mosaic(&self) -> Option<&AnnotationObject> {
        let doc = self.doc.as_ref()?;
        let object = &doc.annotations[doc.find_index(self.selected_id?)?];
        (object.annotation_type == Tool::Mosaic && object.points.is_empty()).then_some(object)
    }

    fn refresh_mosaic_bar(&mut self) {
        if self.tool != Some(Tool::Mosaic) {
            return;
        }
        unsafe {
            let area = self.layout.window;
            let monitor = MonitorFromPoint(
                POINT {
                    x: area.left,
                    y: area.top,
                },
                MONITOR_DEFAULTTONEAREST,
            );
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                let _ = self.sync_props_bar(info.rcMonitor);
            }
        }
        invalidate(self.props.hwnd);
    }

    fn load_mosaic_style(&mut self, object: &AnnotationObject) {
        if let Some(style) = &object.mosaic {
            let attrs = &mut self.attrs.mosaic;
            attrs.mosaic_effect = style.effect;
            match style.effect {
                MosaicEffect::Pixelate => attrs.mosaic_block = style.block_size,
                MosaicEffect::Blur => attrs.mosaic_blur = style.blur_radius,
            }
            self.refresh_mosaic_bar();
        }
    }

    fn preview_mosaic_selection(&mut self) {
        let Some(id) = self.selected_mosaic().map(|o| o.annotation_id) else {
            return;
        };
        let Some(doc) = self.doc.as_mut() else {
            return;
        };
        let Some(index) = doc.find_index(id) else {
            return;
        };
        let obj = &mut doc.annotations[index];
        if let Some(style) = &mut obj.mosaic {
            let attrs = &self.attrs.mosaic;
            style.effect = attrs.mosaic_effect;
            style.block_size = attrs.mosaic_block;
            style.blur_radius = attrs.mosaic_blur;
            doc.revision += 1;
            let _ = self.rebuild_preview();
        }
    }

    fn set_mosaic_slider(&mut self, cell: RECT, x: i32) {
        let inset = toolbar_layout::scale(8, self.dpi);
        let span = (cell.right - cell.left - 2 * inset).max(1);
        let fraction = ((x - cell.left - inset) as f32 / span as f32).clamp(0.0, 1.0);
        let (min, max, previous) = self.attrs.mosaic.mosaic_strength();
        let value = min + (fraction * (max - min) as f32).round() as u32;
        if previous != value {
            self.attrs.mosaic.set_mosaic_strength(value);
            self.preview_mosaic_selection();
            invalidate(self.props.hwnd);
        }
    }

    fn selected_geometry(&self) -> Option<&AnnotationObject> {
        let doc = self.doc.as_ref()?;
        let object = &doc.annotations[doc.find_index(self.selected_id?)?];
        is_geometry(object.annotation_type).then_some(object)
    }

    fn load_geometry_style(&mut self, object: &AnnotationObject) {
        let tool = object.annotation_type;
        self.geometry_tool = tool;
        self.tool = Some(tool);
        let attrs = self.attrs.get_mut(tool);
        attrs.stroke_width = object.stroke_width;
        attrs.color = object.stroke_color;
        attrs.geometry = object.geometry_options.unwrap_or_default();
        attrs.geometry.rotation = 0.0;
        invalidate(self.toolbar);
        invalidate(self.props.hwnd);
    }

    fn switch_geometry(&mut self, tool: Tool) {
        if self.geometry_tool == tool {
            return;
        }
        let selected = self.selected_geometry().cloned();
        self.geometry_tool = tool;
        self.tool = Some(tool);
        if let Some(mut object) = selected {
            object.annotation_type = tool;
            let mut style = object.geometry_options.unwrap_or_default();
            let defaults = tacklume_annotations::doc::GeometryOptions::default();
            style.corner_radius = defaults.corner_radius;
            style.start_angle = defaults.start_angle;
            style.sweep_angle = defaults.sweep_angle;
            style.inner_ratio = defaults.inner_ratio;
            object.geometry_options = Some(style);
            self.load_geometry_style(&object);
            self.replace_geometry(object);
        }
        invalidate(self.toolbar);
        invalidate(self.props.hwnd);
    }

    fn replace_geometry(&mut self, object: AnnotationObject) {
        if let Some(doc) = &mut self.doc {
            let _ = self.history.update(doc, object.annotation_id, object);
            let _ = self.rebuild_preview();
        }
    }

    fn apply_geometry_style(&mut self) {
        let Some(mut object) = self.selected_geometry().cloned() else {
            return;
        };
        let attrs = self.attrs.get(object.annotation_type);
        let previous = object.geometry_options.unwrap_or_default();
        let mut style = attrs.geometry;
        style.rotation = previous.rotation;
        if object.annotation_type == Tool::Rect {
            let (l, t, r, b) = object.geometry.normalized();
            style.corner_radius = style.corner_radius.clamp(0.0, (r - l).min(b - t) * 0.5);
        }
        if object.geometry_options == Some(style)
            && object.stroke_color == attrs.color
            && object.stroke_width == attrs.stroke_width
        {
            return;
        }
        object.stroke_width = attrs.stroke_width;
        object.stroke_color = attrs.color;
        object.geometry_options = Some(style);
        self.load_geometry_style(&object);
        self.replace_geometry(object);
    }

    unsafe fn geometry_action(&mut self, kind: PropKind, cell: RECT) {
        let Some(tool) = self.tool.filter(|&tool| is_geometry(tool)) else {
            return;
        };
        if matches!(kind, PropKind::GeoDash | PropKind::GeoWidth)
            && self.attrs.get(tool).geometry.paint == tacklume_annotations::doc::GeometryPaint::Fill
        {
            return;
        }
        match kind {
            PropKind::GeoRect => self.switch_geometry(Tool::Rect),
            PropKind::GeoEllipse => self.switch_geometry(Tool::Ellipse),
            PropKind::Reset => {
                *self.attrs.get_mut(tool) = AttrStore::default().get(tool).clone();
                self.apply_geometry_style();
            }
            PropKind::Color(i) => {
                let attrs = self.attrs.get_mut(tool);
                let fill = attrs.geometry.paint == tacklume_annotations::doc::GeometryPaint::Fill;
                let channel = if fill {
                    &mut attrs.geometry.fill_color
                } else {
                    &mut attrs.color
                };
                channel[..3].copy_from_slice(&PRESET_COLORS[i][..3]);
                self.remember_color(PRESET_COLORS[i]);
                self.apply_geometry_style();
            }
            _ => {
                let kind = match kind {
                    PropKind::GeoMode => PanelKind::Paint,
                    PropKind::GeoDash => PanelKind::Dash,
                    PropKind::GeoWidth => PanelKind::Width,
                    PropKind::GeoOpacity => PanelKind::Opacity,
                    PropKind::CustomColor | PropKind::GeoFillColor => PanelKind::Color,
                    _ => return,
                };
                self.open_anchored_property(kind, cell);
            }
        }
        invalidate(self.props.hwnd);
    }

    unsafe fn open_anchored_property(&mut self, kind: PanelKind, cell: RECT) {
        let mut origin = POINT::default();
        if !ClientToScreen(self.props.hwnd, &mut origin).as_bool() {
            return;
        }
        let anchor = RECT {
            left: cell.left + origin.x,
            right: cell.right + origin.x,
            top: cell.top + origin.y,
            bottom: cell.bottom + origin.y,
        };
        let _ = self.open_property(kind, anchor);
    }

    unsafe fn open_property(&mut self, kind: PanelKind, anchor: RECT) -> Result<(), String> {
        let active_tool = if self.eraser {
            Some(Tool::Eraser)
        } else {
            self.tool
        };
        let Some(tool) = active_tool.filter(|&tool| {
            is_geometry(tool)
                || (tool == Tool::Serial
                    && matches!(
                        kind,
                        PanelKind::SerialNumber | PanelKind::SerialSize | PanelKind::Color
                    ))
                || (tool == Tool::Line
                    && matches!(kind, PanelKind::Color | PanelKind::Dash | PanelKind::Width))
                || (tool == Tool::Eraser
                    && matches!(kind, PanelKind::Width | PanelKind::EraserClear))
                || (tool == Tool::Mosaic
                    && matches!(kind, PanelKind::MosaicEffect | PanelKind::Width))
                || (tool == Tool::Text
                    && matches!(
                        kind,
                        PanelKind::Color | PanelKind::TextFont | PanelKind::TextSize
                    ))
                || (matches!(tool, Tool::Arrow | Tool::Pen | Tool::Highlighter)
                    && matches!(
                        kind,
                        PanelKind::ArrowHead
                            | PanelKind::HighlightMode
                            | PanelKind::Dash
                            | PanelKind::Width
                            | PanelKind::Opacity
                            | PanelKind::Color
                    ))
        }) else {
            return Ok(());
        };
        if self.property_panel.as_ref().is_some_and(|p| p.kind == kind) {
            self.close_property(true);
            return Ok(());
        }
        self.close_property(true);
        self.end_geometry_sample();
        if let Some(tooltip) = &self.tooltip {
            tooltip.hide();
        }
        let attrs = self.attrs.get(tool).clone();
        let mut panel_values = attrs.clone();
        let original = if tool == Tool::Serial && kind == PanelKind::SerialNumber {
            self.selected_serial()
        } else if tool == Tool::Mosaic {
            self.selected_mosaic()
        } else if is_geometry(tool) {
            self.selected_geometry()
        } else {
            None
        }
        .cloned();
        if let Some(mark) = original.as_ref().and_then(|object| object.serial) {
            panel_values.serial_number = mark.number;
        }
        let hidden = [
            PropKind::GeoRect,
            PropKind::GeoEllipse,
            PropKind::GeoMode,
            PropKind::GeoDash,
            PropKind::GeoWidth,
            PropKind::GeoOpacity,
        ]
        .into_iter()
        .filter(|&kind| {
            !self
                .props
                .layout
                .items
                .iter()
                .any(|(item, _)| *item == kind)
        })
        .collect();
        let allow_fill = is_geometry(tool);
        let fill =
            allow_fill && attrs.geometry.paint == tacklume_annotations::doc::GeometryPaint::Fill;
        let panel = Panel::open(
            self.props.hwnd,
            anchor,
            self.dpi,
            kind,
            panel_values,
            self.recent_geometry_colors.clone(),
            hidden,
            allow_fill,
            tool == Tool::Text,
            fill,
        )?;
        self.property_edit = Some(PropertyEdit {
            tool,
            before: attrs,
            original,
            anchor,
        });
        self.property_panel = Some(panel);
        Ok(())
    }

    fn remember_color(&mut self, mut color: [u8; 4]) {
        color[3] = 255;
        self.recent_geometry_colors.retain(|entry| *entry != color);
        self.recent_geometry_colors.insert(0, color);
        self.recent_geometry_colors.truncate(8);
    }

    fn preview_property(&mut self) {
        let (Some(panel), Some(edit)) = (&self.property_panel, &self.property_edit) else {
            return;
        };
        let attrs = &panel.values;
        if edit.tool == Tool::Serial && edit.original.is_some() {
            if let (Some(old), Some(doc)) = (&edit.original, &mut self.doc) {
                if let Some(mark) = doc
                    .find_index(old.annotation_id)
                    .and_then(|i| doc.annotations[i].serial.as_mut())
                {
                    if mark.number != attrs.serial_number {
                        mark.number = attrs.serial_number;
                        doc.revision += 1;
                        let _ = self.rebuild_preview();
                    }
                }
            }
            invalidate(self.props.hwnd);
            return;
        }
        if self.attrs.get(edit.tool) == attrs {
            return;
        }
        *self.attrs.get_mut(edit.tool) = attrs.clone();
        if edit.tool == Tool::Text {
            self.refresh_text_style();
            invalidate(self.props.hwnd);
            return;
        }
        if edit.tool == Tool::Mosaic {
            self.preview_mosaic_selection();
            invalidate(self.props.hwnd);
            return;
        }
        if let (Some(original), Some(doc)) = (&edit.original, &mut self.doc) {
            if let Some(i) = doc.find_index(original.annotation_id) {
                let object = &mut doc.annotations[i];
                let mut style = attrs.geometry;
                style.rotation = original.geometry_options.unwrap_or_default().rotation;
                if edit.tool == Tool::Rect {
                    let (l, t, r, b) = object.geometry.normalized();
                    style.corner_radius = style.corner_radius.clamp(0.0, (r - l).min(b - t) * 0.5);
                }
                object.stroke_width = attrs.stroke_width;
                object.stroke_color = attrs.color;
                object.geometry_options = Some(style);
                doc.revision += 1;
                let _ = self.rebuild_preview();
            }
        }
        invalidate(self.props.hwnd);
    }

    fn close_property(&mut self, commit: bool) {
        if commit {
            self.preview_property();
        }
        let kind = self.property_panel.take().map(|p| p.kind);
        let Some(edit) = self.property_edit.take() else {
            return;
        };
        if !commit {
            *self.attrs.get_mut(edit.tool) = edit.before;
        } else if kind == Some(PanelKind::Color) {
            let current = self.attrs.get(edit.tool);
            let stroke = current.color;
            let fill = current.geometry.fill_color;
            if stroke[..3] != edit.before.color[..3] {
                self.remember_color(stroke);
            }
            if fill[..3] != edit.before.geometry.fill_color[..3] {
                self.remember_color(fill);
            }
        }
        if let (Some(original), Some(doc)) = (edit.original, &mut self.doc) {
            if let Some(index) = doc.find_index(original.annotation_id) {
                let cur = &doc.annotations[index];
                if cur.serial != original.serial
                    || cur.mosaic != original.mosaic
                    || cur.geometry_options != original.geometry_options
                    || cur.stroke_width != original.stroke_width
                    || cur.stroke_color != original.stroke_color
                {
                    let id = original.annotation_id;
                    let current = std::mem::replace(&mut doc.annotations[index], original);
                    if commit {
                        // The canvas already shows the final value. Only install history and advance its cache revision.
                        let _ = self.history.update(doc, id, current);
                        if self.rendered_revision.is_some() {
                            self.rendered_revision = Some(doc.revision);
                        }
                    } else {
                        doc.revision += 1;
                        let _ = self.rebuild_preview();
                    }
                }
            }
        }
        if edit.tool == Tool::Mosaic {
            self.refresh_mosaic_bar();
        }
        if edit.tool == Tool::Text {
            self.refresh_text_style();
            if let Some(editor) = &self.edit {
                unsafe {
                    let _ = SetFocus(Some(editor.hwnd));
                }
            }
        }
        invalidate(self.props.hwnd);
    }

    unsafe fn property_key(&mut self, key: WPARAM) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_UP};
        let Some(panel) = self.property_panel.as_mut() else {
            return false;
        };
        if panel.kind == PanelKind::EraserClear && key.0 == VK_RETURN.0 as usize {
            self.close_property(true);
            self.clear_annotations();
            return true;
        }
        if panel.kind == PanelKind::TextFont && ime_composing(panel.edit) {
            return false;
        }
        if panel.font_key(key) {
            self.poll_property();
            return true;
        }
        if key.0 == VK_ESCAPE.0 as usize || key.0 == VK_RETURN.0 as usize {
            self.close_property(key.0 == VK_RETURN.0 as usize);
            return true;
        }
        if panel.numeric() && (key.0 == VK_UP.0 as usize || key.0 == VK_DOWN.0 as usize) {
            panel.step(if key.0 == VK_UP.0 as usize { 1 } else { -1 });
            self.poll_property();
            return true;
        }
        false
    }
    unsafe fn poll_property(&mut self) {
        let event = self
            .property_panel
            .as_mut()
            .and_then(|panel| panel.event.take());
        match event {
            Some(PanelEvent::Preview) => self.preview_property(),
            Some(PanelEvent::Commit) => self.close_property(true),
            Some(PanelEvent::Cancel) => self.close_property(false),
            Some(PanelEvent::ClearAnnotations) => {
                self.close_property(true);
                self.clear_annotations();
            }
            Some(PanelEvent::Open(kind)) => {
                if let Some(anchor) = self.property_edit.as_ref().map(|edit| edit.anchor) {
                    self.close_property(true);
                    let _ = self.open_property(kind, anchor);
                }
            }
            Some(PanelEvent::Shape(tool)) => {
                self.close_property(true);
                self.switch_geometry(tool);
            }
            Some(PanelEvent::Sample(fill)) => {
                self.close_property(true);
                self.sample_fill = Some(fill);
                self.sampling_geometry_color = true;
            }
            _ => {}
        }
    }

    fn clear_annotations(&mut self) {
        self.selected_id = None;
        if let Some(doc) = self.doc.as_mut().filter(|doc| !doc.annotations.is_empty()) {
            self.history.clear(doc);
            let _ = self.rebuild_preview();
        }
    }

    fn refresh_eraser_bar(&mut self) {
        let area = self.layout.window;
        unsafe {
            let monitor = MonitorFromPoint(
                POINT {
                    x: area.left,
                    y: area.top,
                },
                MONITOR_DEFAULTTONEAREST,
            );
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                let _ = self.sync_props_bar(info.rcMonitor);
            }
        }
        invalidate(self.props.hwnd);
    }

    fn start_geometry_edit(&mut self, p: POINT) -> bool {
        let position = geometry_edit::at(p);
        let tolerance = toolbar_layout::scale(7, self.dpi) as f32;
        let mosaic = self.tool == Some(Tool::Mosaic);
        let selected = if mosaic {
            self.selected_mosaic()
        } else {
            self.selected_geometry()
        };
        let existing = selected
            .and_then(|object| {
                geometry_edit::grip_at(object, position, tolerance)
                    .or_else(|| {
                        geometry_edit::hit(object, position, tolerance, true).then_some(Grip::Move)
                    })
                    .map(|grip| (object.clone(), grip))
            })
            .or_else(|| {
                let doc = self.doc.as_ref()?;
                doc.annotations
                    .iter()
                    .rev()
                    .find(|object| {
                        (if mosaic {
                            object.annotation_type == Tool::Mosaic && object.points.is_empty()
                        } else {
                            is_geometry(object.annotation_type)
                        }) && geometry_edit::hit(object, position, 4.0, false)
                    })
                    .map(|object| (object.clone(), Grip::Move))
            });
        let Some((object, grip)) = existing else {
            self.selected_id = None;
            return false;
        };
        self.selected_id = Some(object.annotation_id);
        if mosaic {
            self.load_mosaic_style(&object);
        } else {
            self.load_geometry_style(&object);
        }
        self.geometry_drag = Some(GeometryDrag::new(object, grip, position));
        invalidate(self.canvas);
        true
    }

    fn update_geometry_drag(&mut self, p: POINT, shift: bool) {
        if let (Some(drag), Some(doc)) = (&mut self.geometry_drag, &mut self.doc) {
            if let Some(index) = doc.find_index(drag.original.annotation_id) {
                let object = drag.preview(geometry_edit::at(p), shift, alt_down());
                let previous = &doc.annotations[index];
                if previous.geometry.normalized() == object.geometry.normalized()
                    && previous.geometry_options == object.geometry_options
                {
                    return;
                }
                doc.annotations[index] = object;
                drag.changed = true;
                doc.revision += 1;
                let _ = self.rebuild_preview();
            }
        }
    }

    fn end_geometry_drag(&mut self, commit: bool) {
        let Some(drag) = self.geometry_drag.take().filter(|drag| drag.changed) else {
            return;
        };
        let Some(doc) = &mut self.doc else {
            return;
        };
        let id = drag.original.annotation_id;
        let Some(index) = doc.find_index(id) else {
            return;
        };
        let original = drag.original;
        let current = std::mem::replace(&mut doc.annotations[index], original.clone());
        doc.revision += 1;
        if commit {
            if original.geometry.normalized() != current.geometry.normalized()
                || original.geometry_options != current.geometry_options
            {
                let _ = self.history.update(doc, id, current.clone());
            }
            if current.annotation_type == Tool::Mosaic {
                self.load_mosaic_style(&current);
            } else {
                self.load_geometry_style(&current);
            }
        } else if original.annotation_type == Tool::Mosaic {
            self.load_mosaic_style(&original);
        } else {
            self.load_geometry_style(&original);
        }
        let _ = self.rebuild_preview();
    }

    fn duplicate_geometry(&mut self) {
        let Some(mut object) = self.selected_geometry().map(AnnotationObject::duplicate) else {
            return;
        };
        geometry_edit::translate(&mut object, 12.0, 12.0);
        self.selected_id = Some(object.annotation_id);
        if let Some(doc) = &mut self.doc {
            self.history.add(doc, object);
            let _ = self.rebuild_preview();
        }
    }

    fn frozen_color_at(&self, p: POINT) -> Option<[u8; 4]> {
        let doc = self.doc.as_ref()?;
        let (x, y) = (u32::try_from(p.x).ok()?, u32::try_from(p.y).ok()?);
        if x >= doc.image_width || y >= doc.image_height {
            return None;
        }
        let at = (y as usize * doc.image_width as usize + x as usize) * 4;
        let [b, g, r, _] = <[u8; 4]>::try_from(doc.original_image.get(at..at + 4)?).ok()?;
        Some([b, g, r, 255])
    }

    unsafe fn end_geometry_sample(&mut self) {
        self.sample_fill = None;
        if std::mem::take(&mut self.sampling_geometry_color) {
            if let Some(tooltip) = &self.tooltip {
                tooltip.hide();
            }
        }
    }

    unsafe fn position_toolbar(&mut self, r: NormRect, paint: bool) -> Result<(), String> {
        let monitor = MonitorFromPoint(
            POINT {
                x: r.right - 1,
                y: r.bottom - 1,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return Err("toolbar monitor unavailable".into());
        }
        let (mut dpi, mut dpi_y) = (96, 96);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y)
            .map_err(|e| e.to_string())?;
        for _ in 0..2 {
            self.dpi = dpi;
            self.layout = toolbar_layout::layout(r, info.rcMonitor, dpi, self.ocr_visible);
            let b = self.layout.window;
            SetWindowPos(
                self.toolbar,
                Some(HWND_TOPMOST),
                b.left,
                b.top,
                b.right - b.left,
                b.bottom - b.top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .map_err(|e| e.to_string())?;
            let actual = GetDpiForWindow(self.toolbar);
            if actual == 0 || actual == dpi {
                break;
            }
            dpi = actual;
        }
        // Soft alpha corners via layered present — avoid CreateRoundRectRgn jaggies.
        let _ = SetWindowRgn(self.toolbar, None, false);
        if let Some(tooltip) = &self.tooltip {
            tooltip.hide();
        }
        invalidate(self.toolbar);
        self.sync_props_bar(info.rcMonitor)?;
        if paint {
            let _ = UpdateWindow(self.toolbar);
            if self.log.is_some() {
                let mut client = RECT::default();
                GetClientRect(self.toolbar, &mut client).map_err(|e| e.to_string())?;
                let fits = self.layout.buttons.iter().all(|b| {
                    b.left >= 0
                        && b.top >= 0
                        && b.right <= client.right
                        && b.bottom <= client.bottom
                });
                let layout = format!("{:?}", self.layout);
                self.trace(|| format!("qpc={} toolbar_layout dpi={dpi} client={client:?} all_buttons_fit={fits} {layout}",qpc()));
            }
        }
        Ok(())
    }

    unsafe fn sync_canvas(&mut self, frozen: &[FrozenOutput], r: NormRect) -> Result<(), String> {
        if self.tool.is_some() || self.eraser || self.count() > 0 {
            self.load_crop(frozen, r)?;
            SetWindowPos(
                self.canvas,
                Some(HWND_TOPMOST),
                r.left,
                r.top,
                r.width(),
                r.height(),
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .map_err(|e| e.to_string())?;
            invalidate(self.canvas);
        } else {
            let _ = ShowWindow(self.canvas, SW_HIDE);
        }
        Ok(())
    }

    fn selected_serial(&self) -> Option<&AnnotationObject> {
        let doc = self.doc.as_ref()?;
        let index = doc.find_index(self.selected_id?)?;
        let item = &doc.annotations[index];
        (item.annotation_type == Tool::Serial).then_some(item)
    }

    fn end_serial_move(&mut self, commit: bool) {
        let Some((original, _)) = self.serial_move.take() else {
            return;
        };
        let Some(doc) = self.doc.as_mut() else {
            return;
        };
        let Some(index) = doc.find_index(original.annotation_id) else {
            return;
        };
        if doc.annotations[index].geometry == original.geometry {
            return;
        }
        let current = std::mem::replace(&mut doc.annotations[index], original);
        if commit {
            let _ = self.history.update(doc, current.annotation_id, current);
        } else {
            doc.revision += 1;
        }
        let _ = self.rebuild_preview();
    }

    unsafe fn discard_draft(&mut self) {
        self.end_serial_move(false);
        self.serial_hover = None;
        self.draft = None;
        self.end_geometry_drag(false);
        self.paint_start = None;
        invalidate(self.canvas);
    }

    fn refresh_text_style(&mut self) {
        if let Some(edit) = self.edit.as_mut() {
            unsafe {
                edit.set_style(&self.attrs.text);
            }
        }
    }

    unsafe fn end_text(&mut self, commit: bool) -> Result<(), String> {
        let Some(mut edit) = self.edit.take() else {
            return Ok(());
        };
        let text = if commit {
            let length = GetWindowTextLengthW(edit.hwnd).max(0) as usize;
            let mut buffer = vec![0u16; length + 1];
            let count = GetWindowTextW(edit.hwnd, &mut buffer).max(0) as usize;
            String::from_utf16_lossy(&buffer[..count])
        } else {
            String::new()
        };
        let geo = edit.bounds.clone();
        let original = edit.original.take();
        drop(edit);
        let _ = SetFocus(Some(self.canvas));
        if !commit {
            return Ok(());
        }
        let doc = self.doc.as_mut().ok_or("missing text image")?;
        if text.trim().is_empty() {
            if let Some(item) = original {
                self.history.remove(doc, item.annotation_id)?;
                self.rebuild_preview()?;
            }
            return Ok(());
        }
        let attrs = &self.attrs.text;
        let mut item = original
            .clone()
            .unwrap_or_else(|| AnnotationObject::new_shape(Tool::Text, geo.clone()));
        item.geometry = geo.clone();
        item.text = Some(TextProps {
            text,
            font_family: attrs.font_family.clone(),
            font_size: attrs.font_size,
            font_weight: attrs.font_weight,
            italic: attrs.text_italic,
            outline: attrs.text_outline,
            background: attrs.text_background.then_some([42, 35, 28, 218]),
            text_color: attrs.color,
            text_bounds: geo,
        });
        if let Some((width, height)) = item
            .text
            .as_ref()
            .and_then(|style| self.renderer.as_ref()?.text_extent(style))
        {
            item.geometry.x1 = item.geometry.x0 + width;
            item.geometry.y1 = item.geometry.y0 + height;
        }
        if let Some(original) = original {
            if let (Some(before), Some(after)) = (&original.text, &item.text) {
                if before.text == after.text
                    && before.font_family == after.font_family
                    && before.font_size == after.font_size
                    && before.font_weight == after.font_weight
                    && before.italic == after.italic
                    && before.outline == after.outline
                    && before.background == after.background
                    && before.text_color == after.text_color
                {
                    return Ok(());
                }
            }
            self.history.update(doc, original.annotation_id, item)?;
        } else {
            self.history.add(doc, item);
        }
        self.rebuild_preview()
    }

    unsafe fn command(
        &mut self,
        id: usize,
        frozen: &[FrozenOutput],
    ) -> Result<Option<AnnotateOutcome>, String> {
        let Some(r) = self.selection else {
            return Ok(None);
        };
        if id == CANCEL {
            return Ok(Some(AnnotateOutcome::Cancelled));
        }
        self.end_text(true)?;
        self.close_property(true);
        self.end_geometry_sample();
        self.discard_draft();
        if id == toolbar_layout::ERASER || id == toolbar_layout::SERIAL || id < TOOLS.len() {
            let next = if id == toolbar_layout::SERIAL {
                Some(Tool::Serial)
            } else {
                TOOLS.get(id).copied()
            }
            .map(|tool| if id == 0 { self.geometry_tool } else { tool })
            .filter(|tool| self.tool != Some(*tool));
            self.eraser = id == toolbar_layout::ERASER && !self.eraser;
            if next.is_some() && self.renderer.is_none() {
                self.renderer = Some(AnnotationRenderer::new()?);
            }
            self.tool = next;
            self.selected_id = None;
            if let Some(tooltip) = &self.tooltip {
                tooltip.hide();
            }
            self.sync_canvas(frozen, r)?;
            self.position_toolbar(r, true)?;
            return Ok(None);
        }
        if id == UNDO || id == REDO {
            if let Some(doc) = &mut self.doc {
                if id == UNDO {
                    let _ = self.history.undo(doc);
                } else {
                    let _ = self.history.redo(doc);
                }
                self.rebuild_preview()?;
                invalidate(self.props.hwnd);
                if let Some(object) = self.selected_mosaic().cloned() {
                    if self.tool == Some(Tool::Mosaic) {
                        self.load_mosaic_style(&object);
                    }
                }
                if let Some(object) = self.selected_geometry().cloned() {
                    if self.tool.is_some_and(is_geometry) {
                        self.load_geometry_style(&object);
                    }
                }
            }
            return Ok(None);
        }
        if id == toolbar_layout::COPY_TEXT && self.ocr.is_some() {
            return Ok(None);
        }
        self.load_crop(frozen, r)?;
        if self
            .doc
            .as_ref()
            .is_some_and(|doc| self.rendered_revision != Some(doc.revision))
        {
            self.rebuild_preview()?;
        }
        let doc = self.doc.as_ref().ok_or("missing selection image")?;
        let image = OwnedImage::from_bgra(
            doc.image_width,
            doc.image_height,
            self.preview.clone(),
            SourceType::AnnotatedComposite,
        )?;
        match id {
            toolbar_layout::COPY_TEXT => {
                let anchor = POINT {
                    x: r.left + r.width() / 2,
                    y: r.top,
                };
                self.ocr = Some(super::ocr::Request::start(
                    self.toolbar,
                    anchor,
                    image,
                    self.ocr_language.clone(),
                )?);
                Ok(None)
            }
            COPY | FINISH => {
                copy_image_for_window(self.toolbar, &image, default_clipboard_combo())?;
                Ok(Some(AnnotateOutcome::Copied(POINT {
                    x: r.left + r.width() / 2,
                    y: r.top,
                })))
            }
            QUICK_SAVE => Ok(Some(AnnotateOutcome::Saved(quick_save(&image)?))),
            SAVE => Ok(save_image_as(self.toolbar, &image)?.map(AnnotateOutcome::Saved)),
            PIN => Ok(Some(AnnotateOutcome::Pinned {
                x: r.left,
                y: r.top,
                image,
            })),
            _ => Ok(None),
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        drop(self.edit.take());
        self.tooltip.take();
        unsafe {
            for hwnd in [self.props.hwnd, self.toolbar, self.canvas] {
                if !hwnd.0.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    let _ = DestroyWindow(hwnd);
                }
            }
            self.props.hwnd = HWND::default();
        }
    }
}

fn arrow_delta(key: usize) -> Option<(f32, f32)> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_LEFT, VK_RIGHT, VK_UP};
    [
        (VK_UP, (0.0, -1.0)),
        (VK_DOWN, (0.0, 1.0)),
        (VK_LEFT, (-1.0, 0.0)),
        (VK_RIGHT, (1.0, 0.0)),
    ]
    .into_iter()
    .find_map(|(code, delta)| (key == code.0 as usize).then_some(delta))
}

fn is_geometry(tool: Tool) -> bool {
    matches!(tool, Tool::Rect | Tool::Ellipse)
}
fn tool_index(tool: Tool) -> Option<usize> {
    if tool == Tool::Serial {
        Some(toolbar_layout::SERIAL)
    } else if is_geometry(tool) {
        Some(0)
    } else {
        TOOLS.iter().position(|&item| item == tool)
    }
}
fn alt_down() -> bool {
    unsafe { GetKeyState(windows::Win32::UI::Input::KeyboardAndMouse::VK_MENU.0 as i32) < 0 }
}

/// Right-click menu for a selected geometry object, grouped by intent.
fn geometry_menu(owner: HWND) -> Option<usize> {
    use crate::editor::popup_menu::Entry;
    let entries = [
        Entry::new(0, "复制图形"),
        Entry::new(1, "删除图形").danger(),
        Entry::new(2, "置于顶层").after_rule(),
        Entry::new(3, "上移一层"),
        Entry::new(4, "下移一层"),
        Entry::new(5, "置于底层"),
        Entry::new(6, "顺时针旋转 90°").after_rule(),
        Entry::new(7, "逆时针旋转 90°"),
        Entry::new(8, "重置旋转"),
        Entry::new(9, "恢复默认样式").after_rule(),
    ];
    unsafe { crate::editor::popup_menu::show(owner, &entries, |_, _, _, _, _| {}) }
}

fn apply_prop(attrs: &mut AttrStore, tool: Tool, kind: PropKind, owner: HWND) {
    let a = attrs.get_mut(tool);
    match kind {
        PropKind::Color(i) => {
            let alpha = a.color[3];
            a.color = PRESET_COLORS[i];
            if is_geometry(tool)
                || matches!(
                    tool,
                    Tool::Line | Tool::Arrow | Tool::Pen | Tool::Highlighter
                )
            {
                a.color[3] = alpha;
            }
        }
        PropKind::CustomColor => {
            if let Some(mut color) = pick_color(owner, a.color) {
                if is_geometry(tool) {
                    color[3] = a.color[3];
                }
                a.color = color;
            }
        }
        PropKind::Width(i) => a.stroke_width = widths_for(tool)[i],
        PropKind::FillStroke => a.fill_mode = FillMode::Stroke,
        PropKind::FillSolid => a.fill_mode = FillMode::Filled,
        PropKind::FontSize(i) => a.font_size = FONT_SIZES[i],
        PropKind::FontRegular => a.font_weight = 400,
        PropKind::FontBold => a.font_weight = if a.font_weight >= 600 { 400 } else { 700 },
        PropKind::TextItalic => a.text_italic = !a.text_italic,
        PropKind::TextOutline => a.text_outline = !a.text_outline,
        PropKind::TextBackground => a.text_background = !a.text_background,
        PropKind::HlAlpha(i) => a.geometry.opacity = HIGHLIGHTER_ALPHAS[i],
        PropKind::Mosaic(i) => a.mosaic_block = MOSAIC_BLOCKS[i],
        PropKind::BlockBlack => a.block_color = [40, 40, 40, 255],
        PropKind::BlockWhite => a.block_color = [255, 255, 255, 255],
        PropKind::BlockColor(i) => a.block_color = PRESET_COLORS[i],
        PropKind::FillAlpha(i) => {
            a.fill_mode = FillMode::Filled;
            a.fill_color[3] = super::attrs::FILL_ALPHAS[i];
        }
        PropKind::PenSmoothing => a.smooth_pen = !a.smooth_pen,
        PropKind::Reset => *a = AttrStore::default().get(tool).clone(),
        PropKind::EraserBrush | PropKind::EraserRect | PropKind::EraserClear => {}
        PropKind::BlockCustom => {
            if let Some(color) = pick_color(owner, a.block_color) {
                a.block_color = color;
            }
        }
        PropKind::GeoMode
        | PropKind::MosaicRect
        | PropKind::MosaicBrush
        | PropKind::MosaicEffect
        | PropKind::MosaicStrength
        | PropKind::TextFont
        | PropKind::TextSize
        | PropKind::HighlightMode
        | PropKind::ArrowHead
        | PropKind::GeoDash
        | PropKind::GeoWidth
        | PropKind::GeoOpacity
        | PropKind::GeoFillColor
        | PropKind::GeoAlpha
        | PropKind::GeoRect
        | PropKind::GeoEllipse
        | PropKind::GeoSample
        | PropKind::GeoMore
        | PropKind::SerialNumber
        | PropKind::SerialStyle => {}
    }
}

fn pick_color(owner: HWND, current: [u8; 4]) -> Option<[u8; 4]> {
    unsafe { super::color_picker::pick_color(owner, current) }
}

fn hit_annotation(doc: &AnnotationDocument, x: f32, y: f32) -> Option<u64> {
    let tol = 6.0_f32;
    for object in doc.annotations.iter().rev() {
        let (l, t, r, b) = object.geometry.normalized();
        let inside = match object.annotation_type {
            Tool::Eraser => false,
            Tool::Line | Tool::Arrow => {
                let dx = object.geometry.x1 - object.geometry.x0;
                let dy = object.geometry.y1 - object.geometry.y0;
                let len2 = dx * dx + dy * dy;
                if len2 < 1.0 {
                    false
                } else {
                    let tparam =
                        ((x - object.geometry.x0) * dx + (y - object.geometry.y0) * dy) / len2;
                    let tparam = tparam.clamp(0.0, 1.0);
                    let px = object.geometry.x0 + tparam * dx;
                    let py = object.geometry.y0 + tparam * dy;
                    (x - px).hypot(y - py) <= tol + object.stroke_width * 0.5
                }
            }
            Tool::Highlighter if object.highlighter_shape == HighlighterShape::Rectangle => {
                x >= l && x <= r && y >= t && y <= b
            }
            Tool::Highlighter if object.highlighter_shape == HighlighterShape::Line => {
                let dx = object.geometry.x1 - object.geometry.x0;
                let dy = object.geometry.y1 - object.geometry.y0;
                let t = (((x - object.geometry.x0) * dx + (y - object.geometry.y0) * dy)
                    / (dx * dx + dy * dy).max(1.0))
                .clamp(0.0, 1.0);
                (x - object.geometry.x0 - t * dx).hypot(y - object.geometry.y0 - t * dy)
                    <= tol + object.stroke_width * 0.5
            }
            Tool::Pen | Tool::Highlighter => object
                .points
                .iter()
                .any(|&(px, py)| (x - px).hypot(y - py) <= tol + object.stroke_width * 0.5),
            _ => x >= l - tol && x <= r + tol && y >= t - tol && y <= b + tol,
        };
        if inside {
            return Some(object.annotation_id);
        }
    }
    None
}

fn same_rect(a: Option<NormRect>, b: Option<NormRect>) -> bool {
    a.map(NormRect::to_rect) == b.map(NormRect::to_rect)
}

fn invalidate(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn point(l: LPARAM) -> POINT {
    POINT {
        x: l.0 as i16 as i32,
        y: (l.0 >> 16) as i16 as i32,
    }
}

pub fn run_annotate_session(
    host: &mut OverlayHost,
    frozen: &mut Vec<FrozenOutput>,
    dir: &Path,
    start_long: bool,
    mut recapture: impl FnMut() -> Result<Vec<FrozenOutput>, String>,
) -> Result<(AnnotateOutcome, EditorTimings), String> {
    let mut session = Box::new(Session::new());
    set_host_ptr(host as *mut OverlayHost as usize);
    let result = unsafe { pump(&mut session, host, frozen, start_long, &mut recapture) };
    set_host_ptr(0);
    if let Some(log) = session.log.take() {
        let path = dir.parent().unwrap_or(dir).join("mouse_events.log");
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(file, "session qpc_hz={}", qpc_freq());
            for line in log {
                let _ = writeln!(file, "{line}");
            }
        }
    }
    result.map(|outcome| (outcome, std::mem::take(&mut session.metrics)))
}

unsafe fn pump(
    s: &mut Session,
    host: &mut OverlayHost,
    frozen: &mut Vec<FrozenOutput>,
    mut start_long: bool,
    recapture: &mut dyn FnMut() -> Result<Vec<FrozenOutput>, String>,
) -> Result<AnnotateOutcome, String> {
    let config = crate::config::AppConfig::load();
    s.geometry_tool = if config.geometry_ellipse {
        Tool::Ellipse
    } else {
        Tool::Rect
    };
    // One source of truth for every tool's defaults (settings centre → capture).
    s.attrs.apply_config(&config);
    s.ocr_visible = config.ocr_visible;
    s.ocr_language.clone_from(&config.ocr_language);
    if config.capture_detection != 1 {
        host.set_detection(if config.capture_detection == 2 {
            DetectionMode::Element
        } else {
            DetectionMode::Off
        });
        host.present_all()?;
    }
    s.create_windows()?;
    if !config.toolbar_hints {
        s.tooltip.take();
    }
    for window in [s.canvas, s.toolbar, s.props.hwnd] {
        let _ = SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
    }
    let mut last_click = None::<(u32, POINT)>;
    let mut click_origin = None::<POINT>;
    let mut toolbar_visible = true;
    let mut select_all_next = false;
    let mut region_index = None::<usize>;
    let mut decimal_color = config.capture_rgb;
    let mut last_refresh = None::<Instant>;
    let mut msg = MSG::default();
    loop {
        match GetMessageW(&mut msg, None, 0, 0).0 {
            -1 => return Err("screenshot GetMessageW failed".into()),
            0 => {
                PostQuitMessage(msg.wParam.0 as i32);
                return Ok(AnnotateOutcome::Cancelled);
            }
            _ => {}
        }
        if msg.message == super::ocr::READY && msg.hwnd == s.toolbar {
            if let Some((anchor, result)) = s.ocr.as_ref().and_then(super::ocr::Request::take_ready)
            {
                s.ocr = None;
                match result.and_then(|text| copy_position_text(s.toolbar, &text)) {
                    Ok(()) => {
                        if let Some(rect) = s.selection {
                            remember_region(rect, config.region_history as usize);
                        }
                        return Ok(AnnotateOutcome::TextCopied(anchor));
                    }
                    Err(error) => message_tip("复制文字", &error),
                }
            }
            continue;
        }
        if let Some(panel) = s.property_panel.as_ref() {
            let local = panel.owns(msg.hwnd);
            let font_wheel = panel.kind == PanelKind::TextFont && msg.message == WM_MOUSEWHEEL;
            if msg.message == WM_KEYDOWN {
                if s.property_key(msg.wParam) || !local {
                    continue;
                }
            }
            if !local
                && matches!(
                    msg.message,
                    WM_LBUTTONDOWN
                        | WM_RBUTTONDOWN
                        | WM_MBUTTONDOWN
                        | WM_NCLBUTTONDOWN
                        | WM_NCRBUTTONDOWN
                )
            {
                s.close_property(true);
                if msg.hwnd != s.toolbar && msg.hwnd != s.props.hwnd {
                    // Swallow the outside click so it cannot create a mark.
                    continue;
                }
            } else if local {
                if font_wheel {
                    let direction = ((msg.wParam.0 >> 16) as i16).signum() as i32;
                    if let Some(panel) = s.property_panel.as_mut() {
                        panel.scroll_fonts(-direction * 3);
                    }
                    continue;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                s.poll_property();
                continue;
            }
        }
        let alt = alt_down();
        let aid_active =
            config.capture_magnifier && alt && s.edit.is_none() && s.property_panel.is_none();
        if aid_active
            && msg.message == WM_KEYDOWN
            && msg.wParam.0 == VK_SHIFT.0 as usize
            && msg.lParam.0 & (1 << 30) == 0
        {
            decimal_color = !decimal_color;
        }
        let previous = host.aid;
        if aid_active {
            let mut cursor = POINT::default();
            if GetCursorPos(&mut cursor).is_ok() {
                if let Some(aid) = host.aid.filter(|aid| aid.cursor == cursor) {
                    host.aid = Some(PositionAid {
                        decimal: decimal_color,
                        ..aid
                    });
                } else if let Ok((frame, _)) = readback_selection(
                    frozen,
                    NormRect::from_points(cursor.x, cursor.y, cursor.x + 1, cursor.y + 1),
                ) {
                    let p = frame.pixels;
                    host.aid = Some(PositionAid {
                        cursor,
                        rgb: [p[2], p[1], p[0]],
                        decimal: decimal_color,
                    });
                }
            }
        } else {
            host.aid = None;
        }
        if previous != host.aid {
            host.present_all()?;
        }
        if matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN)
            && msg.wParam.0 == b'C' as usize
            && msg.lParam.0 & (1 << 30) == 0
        {
            if let Some(aid) = host.aid {
                let value = if msg.message == WM_SYSKEYDOWN
                    && GetKeyState(VK_SHIFT.0 as i32) >= 0
                    && GetKeyState(VK_CONTROL.0 as i32) >= 0
                {
                    format!("{}, {}", aid.cursor.x, aid.cursor.y)
                } else {
                    aid.color()
                };
                if let Err(error) = copy_position_text(msg.hwnd, &value) {
                    message_tip("复制定位信息", &error);
                }
                continue;
            }
        }
        let before = host.selection.lock().unwrap().clone();
        let state = s.state(&before);
        let count = s.count();
        let at = qpc();
        let mut consumed = false;
        let mut refresh = false;
        let plain_canvas = s.tool.is_none() && !s.eraser && s.edit.is_none();
        let on_selected = before.rect.is_some_and(|rect| {
            msg.pt.x >= rect.left
                && msg.pt.x < rect.right
                && msg.pt.y >= rect.top
                && msg.pt.y < rect.bottom
        });
        let over_surface =
            msg.hwnd == s.canvas || host.windows.iter().any(|window| window.hwnd == msg.hwnd);
        if plain_canvas && over_surface {
            let near = |a: POINT, b: POINT| {
                (a.x - b.x).abs() <= GetSystemMetrics(SM_CXDOUBLECLK) / 2
                    && (a.y - b.y).abs() <= GetSystemMetrics(SM_CYDOUBLECLK) / 2
            };
            match msg.message {
                WM_LBUTTONDOWN => click_origin = Some(msg.pt),
                WM_LBUTTONUP => {
                    if click_origin.take().is_some_and(|point| near(point, msg.pt)) {
                        if on_selected
                            && last_click.is_some_and(|(time, point)| {
                                msg.time.wrapping_sub(time) <= GetDoubleClickTime()
                                    && near(point, msg.pt)
                            })
                        {
                            s.command = Some(COPY);
                        }
                        last_click = Some((msg.time, msg.pt));
                    } else {
                        last_click = None;
                    }
                }
                WM_MBUTTONUP if on_selected && !before.dragging => {
                    s.command = Some(PIN);
                    consumed = true;
                }
                WM_MOUSEWHEEL if on_selected && !before.dragging && s.count() == 0 => {
                    let detents = f64::from((msg.wParam.0 >> 16) as i16) / 120.0;
                    if detents != 0.0 {
                        host.selection
                            .lock()
                            .unwrap()
                            .scale_center(1.08_f64.powf(detents), host.desktop_bounds);
                    }
                    consumed = true;
                }
                _ => {}
            }
        }
        let ocr_key = config.ocr_hotkey != 0
            && matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN)
            && (over_surface || msg.hwnd == s.toolbar || msg.hwnd == s.props.hwnd)
            && s.selection.is_some()
            && s.edit.is_none()
            && s.property_panel.is_none()
            && !before.dragging
            && {
                use windows::Win32::UI::Input::KeyboardAndMouse::{
                    MOD_ALT, MOD_CONTROL, MOD_SHIFT,
                };
                let modifiers = u32::from(alt) * MOD_ALT.0
                    | u32::from(GetKeyState(VK_CONTROL.0 as i32) < 0) * MOD_CONTROL.0
                    | u32::from(GetKeyState(VK_SHIFT.0 as i32) < 0) * MOD_SHIFT.0;
                ((modifiers << 16) | msg.wParam.0 as u32) == config.ocr_hotkey
            };
        if ocr_key {
            if msg.lParam.0 & (1 << 30) == 0 {
                s.command = Some(toolbar_layout::COPY_TEXT);
            }
            consumed = true;
        } else if msg.message == WM_KEYDOWN {
            let key = msg.wParam.0;
            let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            if let Some(editor) = s.edit.as_mut() {
                if !ime_composing(editor.hwnd) {
                    if key == VK_ESCAPE.0 as usize {
                        s.end_text(true)?;
                        consumed = true;
                    } else if key == VK_RETURN.0 as usize && ctrl {
                        s.end_text(true)?;
                        consumed = true;
                    } else if ctrl && (key == VK_ADD.0 as usize || key == VK_OEM_PLUS.0 as usize) {
                        s.attrs.text.font_size = (s.attrs.text.font_size + 2.0).min(96.0);
                        s.refresh_text_style();
                        invalidate(s.props.hwnd);
                        consumed = true;
                    } else if ctrl
                        && (key == VK_SUBTRACT.0 as usize || key == VK_OEM_MINUS.0 as usize)
                    {
                        s.attrs.text.font_size = (s.attrs.text.font_size - 2.0).max(10.0);
                        s.refresh_text_style();
                        invalidate(s.props.hwnd);
                        consumed = true;
                    } else if ctrl && shift && key == b'C' as usize {
                        if let Some((_, cell)) = s
                            .props
                            .layout
                            .items
                            .iter()
                            .find(|(kind, _)| *kind == PropKind::CustomColor)
                            .copied()
                        {
                            s.open_anchored_property(PanelKind::Color, cell);
                        }
                        consumed = true;
                    }
                }
            } else if key == VK_ESCAPE.0 as usize {
                if s.mosaic_slider.take().is_some() {
                    s.close_property(false);
                    if GetCapture() == s.props.hwnd {
                        let _ = ReleaseCapture();
                    }
                } else if s.sampling_geometry_color {
                    s.end_geometry_sample();
                } else if s.draft.is_some() || s.geometry_drag.is_some() || s.serial_move.is_some()
                {
                    s.discard_draft();
                    if GetCapture() == s.canvas {
                        let _ = ReleaseCapture();
                    }
                } else if s.selected_id.take().is_some() {
                    invalidate(s.canvas);
                } else if s.tool.take().is_some() || std::mem::take(&mut s.eraser) {
                    if let Some(rect) = s.selection {
                        let _ = s.position_toolbar(rect, true);
                    }
                } else {
                    return Ok(AnnotateOutcome::Cancelled);
                }
                consumed = true;
            } else if key == windows::Win32::UI::Input::KeyboardAndMouse::VK_TAB.0 as usize
                && s.tool.is_some_and(is_geometry)
                && s.draft.is_none()
            {
                s.switch_geometry(if s.geometry_tool == Tool::Rect {
                    Tool::Ellipse
                } else {
                    Tool::Rect
                });
                consumed = true;
            } else if ((ctrl && key == b'A' as usize) || (!ctrl && key == b'F' as usize))
                && !before.dragging
                && s.count() == 0
            {
                let mut cursor = POINT::default();
                let _ = GetCursorPos(&mut cursor);
                let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
                let mut info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(monitor, &mut info).as_bool() {
                    let all = ctrl && select_all_next;
                    let r = if all {
                        host.desktop_bounds
                    } else {
                        info.rcMonitor
                    };
                    host.selection.lock().unwrap().rect =
                        Some(NormRect::from_points(r.left, r.top, r.right, r.bottom));
                    select_all_next = ctrl && !all;
                }
                consumed = true;
            } else if key == windows::Win32::UI::Input::KeyboardAndMouse::VK_TAB.0 as usize
                && !before.dragging
                && s.selection.is_none()
                && msg.lParam.0 & (1 << 30) == 0
            {
                let next = match (host.detection_mode(), ctrl) {
                    (DetectionMode::Off, _) => DetectionMode::Window,
                    (DetectionMode::Window, _) => DetectionMode::Element,
                    (DetectionMode::Element, true) => DetectionMode::Off,
                    (DetectionMode::Element, false) => DetectionMode::Window,
                };
                host.set_detection(next);
                host.present_all()?;
                consumed = true;
            } else if key == windows::Win32::UI::Input::KeyboardAndMouse::VK_F5.0 as usize
                && !before.dragging
            {
                let initial = msg.lParam.0 & (1 << 30) == 0;
                refresh = initial
                    || (GetAsyncKeyState(key as i32) < 0
                        && last_refresh
                            .is_none_or(|time| time.elapsed() >= Duration::from_millis(220)));
                consumed = true;
            } else if key == windows::Win32::UI::Input::KeyboardAndMouse::VK_F1.0 as usize
                && !before.dragging
                && msg.lParam.0 & (1 << 30) == 0
            {
                let shortcuts = w!("框选：拖动；单击吸附窗口；按住 Shift 悬停整屏。
精调：方向键移动；Shift 收缩，Ctrl 扩展；WASD 微调鼠标。
鼠标：双击复制；中键贴图；滚轮缩放选区。
快捷键：Ctrl+A 选当前屏幕／全部屏幕；R 或 Shift+R 浏览选区；空格隐藏工具栏；按住 F5 连续刷新。
定位：Tab 切换窗口／控件，Ctrl+Tab 可关闭；Alt 显示放大镜。
输出：Enter 或 Ctrl+C 复制；Ctrl+T 贴图；Ctrl+S 另存为；Ctrl+Shift+S 快速保存。");
                let _ = MessageBoxW(Some(msg.hwnd), shortcuts, w!("截图快捷键"), MB_OK);
                consumed = true;
            } else if ctrl && key == b'T' as usize && s.selection.is_some() && !before.dragging {
                s.command = Some(PIN);
                consumed = true;
            } else if !ctrl
                && key == VK_SPACE.0 as usize
                && s.selection.is_some()
                && !before.dragging
            {
                toolbar_visible = !toolbar_visible;
                if toolbar_visible {
                    s.position_toolbar(s.selection.unwrap(), true)?;
                } else {
                    let _ = ShowWindow(s.toolbar, SW_HIDE);
                    let _ = ShowWindow(s.props.hwnd, SW_HIDE);
                }
                if let Some(tip) = &s.tooltip {
                    tip.hide();
                }
                consumed = true;
            } else if plain_canvas && !ctrl && matches!(key, 0x57 | 0x41 | 0x53 | 0x44) {
                let (x, y) = match key {
                    0x57 => (0, -1),
                    0x41 => (-1, 0),
                    0x53 => (0, 1),
                    _ => (1, 0),
                };
                let mut cursor = POINT::default();
                if GetCursorPos(&mut cursor).is_ok() {
                    let _ = SetCursorPos(cursor.x + x, cursor.y + y);
                }
                consumed = true;
            } else if !ctrl && key == b'R' as usize && !before.dragging && s.count() == 0 {
                let regions = REGIONS.lock().unwrap();
                if config.region_history > 0 && !regions.is_empty() {
                    let last = regions.len() - 1;
                    let index = if shift {
                        region_index.map_or(last, |i| (i + 1).min(last))
                    } else {
                        region_index.map_or(last, |i| i.saturating_sub(1))
                    };
                    let rect = regions[index].clamp_to(host.desktop_bounds);
                    if rect.area() > 0 {
                        host.selection.lock().unwrap().rect = Some(rect);
                        region_index = Some(index);
                        select_all_next = false;
                    }
                }
                consumed = true;
            } else if !ctrl && key == b'L' as usize && s.selection.is_some() {
                s.command = Some(toolbar_layout::LONG_CAPTURE);
                consumed = true;
            } else if key == VK_RETURN.0 as usize && s.selection.is_some() {
                s.command = Some(FINISH);
                consumed = true;
            } else if ctrl && key == b'Z' as usize {
                s.command = Some(if shift { REDO } else { UNDO });
                consumed = true;
            } else if ctrl && key == b'Y' as usize {
                s.command = Some(REDO);
                consumed = true;
            } else if ctrl && key == b'C' as usize {
                s.command = Some(COPY);
                consumed = true;
            } else if ctrl && key == b'S' as usize {
                s.command = Some(if shift { QUICK_SAVE } else { SAVE });
                consumed = true;
            } else if !ctrl && shift && key == b'4' as usize && s.selection.is_some() {
                s.command = Some(toolbar_layout::SERIAL);
                consumed = true;
            } else if !ctrl && s.tool == Some(Tool::Serial) && matches!(key, 0x5A | 0x58) {
                let step = if key == 0x5A { 1 } else { -1 };
                if let Some(mut item) = s.selected_serial().cloned() {
                    if let (Some(mut mark), Some(doc)) = (item.serial, s.doc.as_mut()) {
                        mark.number = mark.number.saturating_add_signed(step).clamp(1, 9999);
                        item.serial = Some(mark);
                        let _ = s.history.update(doc, item.annotation_id, item);
                        let _ = s.rebuild_preview();
                    }
                } else {
                    let n = &mut s.attrs.serial.serial_number;
                    *n = n.saturating_add_signed(step).clamp(1, 9999);
                }
                invalidate(s.props.hwnd);
                invalidate(s.canvas);
                consumed = true;
            } else if !ctrl
                && (key == b'E' as usize || (shift && key == b'9' as usize))
                && s.selection.is_some()
            {
                s.command = Some(toolbar_layout::ERASER);
                consumed = true;
            } else if ctrl && key == b'D' as usize && s.selected_geometry().is_some() {
                s.duplicate_geometry();
                consumed = true;
            } else if let Some((dx, dy)) = arrow_delta(key).filter(|_| s.geometry_drag.is_none()) {
                if let Some(mut object) = s.selected_geometry().cloned() {
                    let step = if shift { 10.0 } else { 1.0 };
                    geometry_edit::translate(&mut object, dx * step, dy * step);
                    s.replace_geometry(object);
                    consumed = true;
                } else if s.tool.is_none() && !s.eraser && s.count() == 0 {
                    let mut sel = host.selection.lock().unwrap();
                    if sel.rect.is_some() && !sel.dragging {
                        sel.nudge(
                            dx as i32,
                            dy as i32,
                            shift && !ctrl,
                            ctrl,
                            host.desktop_bounds,
                        );
                        consumed = true;
                    }
                }
            } else if key == VK_DELETE.0 as usize {
                if let (Some(id), Some(doc)) = (s.selected_id.take(), s.doc.as_mut()) {
                    let _ = s.history.remove(doc, id);
                    let _ = s.rebuild_preview();
                }
                consumed = true;
            }
        }
        if !consumed {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if host.is_finished() {
            return Ok(AnnotateOutcome::Cancelled);
        }
        if refresh {
            last_refresh = Some(Instant::now());
            if let Some(tip) = &s.tooltip {
                tip.hide();
            }
            match recapture().and_then(|fresh| {
                host.replace_frozen(&fresh)?;
                *frozen = fresh;
                Ok(())
            }) {
                Ok(()) => {
                    s.crop = None;
                    if let Some(rect) = s.selection {
                        s.sync_canvas(frozen, rect)?;
                    }
                    host.present_all()?;
                }
                Err(error) => message_tip("刷新截图", &error),
            }
        }
        let after = host.selection.lock().unwrap().clone();
        if s.log.is_some()
            && matches!(
                msg.message,
                WM_LBUTTONDOWN
                    | WM_LBUTTONUP
                    | WM_MOUSEMOVE
                    | WM_CAPTURECHANGED
                    | WM_CANCELMODE
                    | WM_KILLFOCUS
                    | WM_ACTIVATE
                    | WM_NCHITTEST
                    | WM_KEYDOWN
            )
        {
            let (tool, draft, committed, total) = (
                s.tool,
                s.draft.is_some(),
                s.count().saturating_sub(count),
                s.count(),
            );
            let next = s.state(&after);
            let mut client = msg.pt;
            let _ = ScreenToClient(msg.hwnd, &mut client);
            let module = if msg.hwnd == s.toolbar {
                "toolbar"
            } else if msg.hwnd == s.canvas {
                "canvas"
            } else if host.windows.iter().any(|win| win.hwnd == msg.hwnd) {
                "overlay"
            } else {
                "edit/host"
            };
            s.trace(|| format!("qpc={at} hwnd={:?} module={module} msg=0x{:04x} screen={:?} client={client:?} capture={:?} state={state}->{next} tool={tool:?} draft={draft} committed={committed} count={total}",
                msg.hwnd.0, msg.message, msg.pt, GetCapture().0));
        }
        let changed = !same_rect(before.rect, after.rect);
        if changed && msg.message == WM_LBUTTONUP {
            select_all_next = false;
            region_index = None;
        }
        if after.dragging && s.selection.is_some() {
            let _ = ShowWindow(s.canvas, SW_HIDE);
            if changed && toolbar_visible {
                if let Some(rect) = after.rect.filter(|r| r.area() > 0) {
                    s.position_toolbar(rect, false)?;
                }
            }
        }
        if changed || before.dragging != after.dragging {
            host.present_all()?;
        }
        if !after.dragging && (before.dragging || !same_rect(s.selection, after.rect)) {
            if let Some(rect) = after.rect.filter(|r| r.area() > 0) {
                let first = s.selection.is_none();
                let enter_long = first && std::mem::take(&mut start_long);
                if enter_long {
                    s.command = Some(toolbar_layout::LONG_CAPTURE);
                }
                s.selection = Some(rect);
                s.sync_canvas(frozen, rect)?;
                if toolbar_visible && !enter_long {
                    s.position_toolbar(rect, true)?;
                }
                if first && msg.message == WM_LBUTTONUP {
                    s.metrics.release_to_toolbar_ms = Some(qpc_ms(at, qpc(), qpc_freq()));
                }
            }
        }
        if let Some(id) = s.command.take() {
            if id == toolbar_layout::LONG_CAPTURE {
                let Some(rect) = s.selection else {
                    continue;
                };
                s.close_property(true);
                if let Some(tip) = &s.tooltip {
                    tip.hide();
                }
                for window in [s.canvas, s.toolbar, s.props.hwnd] {
                    let _ = ShowWindow(window, SW_HIDE);
                }
                for window in &host.windows {
                    let _ = ShowWindow(window.hwnd, SW_HIDE);
                }
                let outcome = super::long_capture::run(rect);
                match outcome {
                    Ok(Some(outcome)) => {
                        remember_region(rect, config.region_history as usize);
                        return Ok(outcome);
                    }
                    Ok(None) => {}
                    Err(error) => message_tip("长截图", &error),
                }
                for window in &host.windows {
                    let _ = ShowWindow(window.hwnd, SW_SHOW);
                }
                host.present_all()?;
                s.sync_canvas(frozen, rect)?;
                if toolbar_visible {
                    s.position_toolbar(rect, true)?;
                }
                continue;
            }
            match s.command(id, frozen) {
                Ok(Some(outcome)) => {
                    if !matches!(outcome, AnnotateOutcome::Cancelled) {
                        if let Some(rect) = s.selection {
                            remember_region(rect, config.region_history as usize);
                        }
                    }
                    return Ok(outcome);
                }
                Ok(None) => {}
                Err(e) => message_tip("Tacklume", &e),
            }
            if !toolbar_visible {
                let _ = ShowWindow(s.toolbar, SW_HIDE);
                let _ = ShowWindow(s.props.hwnd, SW_HIDE);
            }
            let tool = s.tool;
            let total = s.count();
            s.trace(|| {
                format!(
                    "qpc={} module=toolbar action={} tool={tool:?} count={total}",
                    qpc(),
                    LABELS.get(id).copied().unwrap_or("快速保存")
                )
            });
        }
    }
}

unsafe extern "system" fn canvas_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Session;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        #[cfg(test)]
        WM_PRINTCLIENT => {
            // Verification reads the last submitted frame without repainting it.
            if let Some(buffer) = &(*ptr).canvas_buffer {
                let _ = BitBlt(
                    HDC(w.0 as *mut _),
                    0,
                    0,
                    buffer.width,
                    buffer.height,
                    Some(buffer.dc),
                    0,
                    0,
                    SRCCOPY,
                );
            }
            LRESULT(0)
        }
        WM_COMMAND if (w.0 >> 16) as u32 == EN_CHANGE => {
            if let Some(editor) = &(*ptr).edit {
                if editor.hwnd.0 as isize == l.0 {
                    editor.fit_height();
                }
            }
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            if let Some(editor) = &(*ptr).edit {
                let dc = HDC(w.0 as *mut _);
                let [blue, green, red, _] = editor.color;
                SetTextColor(
                    dc,
                    COLORREF(u32::from(red) | (u32::from(green) << 8) | (u32::from(blue) << 16)),
                );
                let dark = u32::from(red) * 2126 + u32::from(green) * 7152 + u32::from(blue) * 722
                    > 1_650_000;
                SetBkColor(dc, COLORREF(if dark { 0 } else { 0x00ffffff }));
                return LRESULT(
                    GetStockObject(if dark { BLACK_BRUSH } else { WHITE_BRUSH }).0 as isize,
                );
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_NCHITTEST => {
            let p = point(l);
            let selection = SelectionModel {
                rect: (*ptr).selection,
                ..Default::default()
            };
            if selection.hit_test(p.x, p.y) != HitZone::Inside {
                return LRESULT(HTTRANSPARENT as isize);
            }
            if (*ptr).tool.is_none() && !(*ptr).eraser && (*ptr).count() == 0 {
                return LRESULT(HTTRANSPARENT as isize);
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN => {
            let p = point(l);
            let s = &mut *ptr;
            if s.sampling_geometry_color {
                if let (Some(color), Some(tool)) = (s.frozen_color_at(p), s.tool) {
                    let attrs = s.attrs.get_mut(tool);
                    if s.sample_fill.take().unwrap_or(
                        attrs.geometry.paint == tacklume_annotations::doc::GeometryPaint::Fill,
                    ) {
                        let alpha = attrs.geometry.fill_color[3];
                        attrs.geometry.fill_color = color;
                        attrs.geometry.fill_color[3] = alpha;
                    } else {
                        let alpha = attrs.color[3];
                        attrs.color = color;
                        attrs.color[3] = alpha;
                    }
                    s.remember_color(color);
                    if is_geometry(tool) {
                        s.apply_geometry_style();
                    } else if tool == Tool::Text {
                        s.refresh_text_style();
                    }
                    invalidate(s.props.hwnd);
                }
                s.end_geometry_sample();
            } else if s.tool == Some(Tool::Serial) {
                s.serial_hover = None;
                let hit = s
                    .doc
                    .as_ref()
                    .and_then(|doc| {
                        doc.annotations.iter().rev().find(|item| {
                            if item.annotation_type != Tool::Serial {
                                return false;
                            }
                            let (l, t, r, b) = item.geometry.normalized();
                            let (x, y) = (p.x as f32, p.y as f32);
                            x >= l && x <= r && y >= t && y <= b
                        })
                    })
                    .cloned();
                if let Some(item) = hit {
                    s.selected_id = Some(item.annotation_id);
                    s.serial_move = Some((item, p));
                } else {
                    s.selected_id = None;
                    s.draft = Some(Draft::new(Tool::Serial, p));
                }
                SetCapture(hwnd);
                invalidate(s.props.hwnd);
                invalidate(hwnd);
            } else if s.eraser {
                s.selected_id = None;
                let mut draft = Draft::new(Tool::Eraser, p);
                draft.path_mask = !s.attrs.eraser.eraser_rect;
                s.draft = Some(draft);
                SetCapture(hwnd);
                invalidate(hwnd);
            } else if (s.tool.is_some_and(is_geometry)
                || (s.tool == Some(Tool::Mosaic) && !s.attrs.mosaic.mosaic_brush))
                && s.start_geometry_edit(p)
            {
                SetCapture(hwnd);
            } else if let Some(tool) = s.tool {
                if tool == Tool::Text {
                    if let Err(e) = s.end_text(true).and_then(|_| start_text(ptr, p)) {
                        eprintln!("text input: {e}");
                    }
                } else {
                    let mut draft = Draft::new(tool, p);
                    if tool == Tool::Mosaic {
                        s.selected_id = None;
                        draft.path_mask = s.attrs.mosaic.mosaic_brush;
                    }
                    if tool == Tool::Highlighter {
                        draft.highlighter_shape = s.attrs.highlighter.highlighter_shape;
                    }
                    s.draft = Some(draft);
                    SetCapture(hwnd);
                }
            } else if let Some(doc) = s.doc.as_ref() {
                s.selected_id = hit_annotation(doc, p.x as f32, p.y as f32);
                if s.selected_id.is_some() {
                    s.moving_selected = true;
                    s.move_last = p;
                    SetCapture(hwnd);
                }
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let s = &mut *ptr;
            let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
            if s.sampling_geometry_color {
                let mut anchor = point(l);
                if let (Some([b, g, r, _]), Some(tip)) = (s.frozen_color_at(anchor), &s.tooltip) {
                    let _ = ClientToScreen(hwnd, &mut anchor);
                    tip.show_text(&format!("#{r:02X}{g:02X}{b:02X}"), anchor, s.dpi);
                }
            } else if let Some((original, start)) = &s.serial_move {
                let p = clamp_point(s.selection, point(l));
                let (dx, dy) = ((p.x - start.x) as f32, (p.y - start.y) as f32);
                if let Some(doc) = s.doc.as_mut() {
                    if let Some(i) = doc.find_index(original.annotation_id) {
                        let mut item = original.clone();
                        item.geometry.x0 += dx;
                        item.geometry.x1 += dx;
                        item.geometry.y0 += dy;
                        item.geometry.y1 += dy;
                        if let Some(tip) = item.serial.as_mut().and_then(|m| m.tip.as_mut()) {
                            tip.0 += dx;
                            tip.1 += dy;
                        }
                        if item.geometry != doc.annotations[i].geometry {
                            doc.annotations[i] = item;
                            doc.revision += 1;
                            let _ = s.rebuild_preview();
                        }
                    }
                }
            } else if s.tool == Some(Tool::Serial) && s.draft.is_none() {
                let p = point(l);
                s.serial_hover = Some(p);
                let mut tracking = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tracking);
                invalidate(hwnd);
            } else if s.geometry_drag.is_some() {
                s.update_geometry_drag(point(l), shift);
            } else if let Some(draft) = &mut s.draft {
                draft.update(clamp_point(s.selection, point(l)), shift, alt_down());
                s.paint_start = Some(qpc());
                invalidate(hwnd);
            } else if s.moving_selected {
                if let (Some(id), Some(doc)) = (s.selected_id, s.doc.as_mut()) {
                    let p = clamp_point(s.selection, point(l));
                    let dx = (p.x - s.move_last.x) as f32;
                    let dy = (p.y - s.move_last.y) as f32;
                    if (dx != 0.0 || dy != 0.0) {
                        if let Some(i) = doc.find_index(id) {
                            let object = &mut doc.annotations[i];
                            object.geometry.x0 += dx;
                            object.geometry.y0 += dy;
                            object.geometry.x1 += dx;
                            object.geometry.y1 += dy;
                            for pt in &mut object.points {
                                pt.0 += dx;
                                pt.1 += dy;
                            }
                            if let Some(text) = &mut object.text {
                                text.text_bounds.x0 += dx;
                                text.text_bounds.y0 += dy;
                                text.text_bounds.x1 += dx;
                                text.text_bounds.y1 += dy;
                            }
                            if let Some(mosaic) = &mut object.mosaic {
                                mosaic.region.x0 += dx;
                                mosaic.region.y0 += dy;
                                mosaic.region.x1 += dx;
                                mosaic.region.y1 += dy;
                            }
                            s.move_last = p;
                            doc.revision += 1;
                            let _ = s.rebuild_preview();
                        }
                    }
                }
            }
            LRESULT(0)
        }
        MOUSE_LEAVE if (*ptr).tool == Some(Tool::Serial) => {
            (*ptr).serial_hover = None;
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let s = &mut *ptr;
            s.end_serial_move(true);
            let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
            s.end_geometry_drag(true);
            if let Some(mut draft) = s.draft.take() {
                draft.update(clamp_point(s.selection, point(l)), shift, alt_down());
                if let (Some(object), Some(doc)) = (draft.object(&s.attrs), s.doc.as_mut()) {
                    if is_geometry(object.annotation_type)
                        || (object.annotation_type == Tool::Mosaic && object.points.is_empty())
                    {
                        s.selected_id = Some(object.annotation_id);
                    }
                    let serial = object.annotation_type == Tool::Serial;
                    s.history.add(doc, object);
                    if serial {
                        let next = &mut s.attrs.serial.serial_number;
                        *next = next.saturating_add(1).min(9999);
                        invalidate(s.props.hwnd);
                    }
                    if let Err(e) = s.rebuild_preview() {
                        eprintln!("annotation preview: {e}");
                    }
                }
                s.paint_start = None;
                invalidate(hwnd);
            }
            if s.moving_selected {
                s.moving_selected = false;
                // Commit move as a single history entry would need before/after snapshot;
                // preview already updated. Minimal MVP: revision already bumped during drag.
            }
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
            LRESULT(0)
        }
        WM_SETCURSOR if (*ptr).sampling_geometry_color => {
            if let Ok(cursor) = LoadCursorW(None, IDC_CROSS) {
                SetCursor(Some(cursor));
            }
            LRESULT(1)
        }
        WM_MOUSEWHEEL if (*ptr).eraser && !(*ptr).attrs.eraser.eraser_rect => {
            let s = &mut *ptr;
            let delta = ((w.0 >> 16) as i16).signum() as f32;
            s.attrs.eraser.stroke_width = (s.attrs.eraser.stroke_width + delta).clamp(1.0, 100.0);
            invalidate(s.props.hwnd);
            LRESULT(0)
        }
        WM_MOUSEWHEEL if (*ptr).tool == Some(Tool::Serial) => {
            let s = &mut *ptr;
            let direction = ((w.0 >> 16) as i16).signum() as f32;
            s.attrs.serial.stroke_width =
                (s.attrs.serial.stroke_width + direction * 2.0).clamp(14.0, 100.0);
            invalidate(s.props.hwnd);
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_MOUSEWHEEL if (*ptr).tool == Some(Tool::Text) => {
            let s = &mut *ptr;
            let direction = ((w.0 >> 16) as i16).signum() as f32;
            s.attrs.text.font_size = (s.attrs.text.font_size + direction).clamp(10.0, 96.0);
            s.refresh_text_style();
            invalidate(s.props.hwnd);
            LRESULT(0)
        }
        WM_MOUSEWHEEL
            if (*ptr)
                .tool
                .is_some_and(|tool| matches!(tool, Tool::Pen | Tool::Highlighter)) =>
        {
            let s = &mut *ptr;
            let attrs = s.attrs.get_mut(s.tool.unwrap());
            let direction = ((w.0 >> 16) as i16).signum() as f32;
            if GetKeyState(VK_CONTROL.0 as i32) < 0 {
                attrs.geometry.opacity =
                    (attrs.geometry.opacity + direction * 0.05).clamp(0.0, 1.0);
            } else if s.tool != Some(Tool::Highlighter)
                || attrs.highlighter_shape != HighlighterShape::Rectangle
            {
                attrs.stroke_width = (attrs.stroke_width + direction).clamp(1.0, 100.0);
            }
            invalidate(s.props.hwnd);
            LRESULT(0)
        }
        WM_MOUSEWHEEL
            if (*ptr).tool.is_some_and(is_geometry) && GetKeyState(VK_CONTROL.0 as i32) < 0 =>
        {
            let s = &mut *ptr;
            if let Some(tool) = s.tool {
                let direction = ((w.0 >> 16) as i16).signum() as f32;
                let style = &mut s.attrs.get_mut(tool).geometry;
                style.opacity = (style.opacity + direction * 0.05).clamp(0.0, 1.0);
                s.apply_geometry_style();
                invalidate(s.props.hwnd);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP if (*ptr).tool.is_some_and(is_geometry) => {
            let s = &mut *ptr;
            let p = geometry_edit::at(point(l));
            if let Some(doc) = &s.doc {
                if let Some(object) = doc
                    .annotations
                    .iter()
                    .rev()
                    .find(|object| {
                        is_geometry(object.annotation_type)
                            && geometry_edit::hit(
                                object,
                                p,
                                4.0,
                                s.selected_id == Some(object.annotation_id),
                            )
                    })
                    .cloned()
                {
                    s.selected_id = Some(object.annotation_id);
                    s.load_geometry_style(&object);
                    invalidate(hwnd);
                    let id = object.annotation_id;
                    match geometry_menu(hwnd) {
                        Some(0) => s.duplicate_geometry(),
                        Some(1) => {
                            if let Some(doc) = &mut s.doc {
                                let _ = s.history.remove(doc, id);
                                s.selected_id = None;
                                let _ = s.rebuild_preview();
                            }
                        }
                        Some(action @ 2..=5) => {
                            if let Some(doc) = &mut s.doc {
                                if let Some(index) = doc.find_index(id) {
                                    let next = match action {
                                        2 => doc.annotations.len() - 1,
                                        3 => index + 1,
                                        4 => index.saturating_sub(1),
                                        _ => 0,
                                    };
                                    s.history.reorder(doc, id, next);
                                    let _ = s.rebuild_preview();
                                }
                            }
                        }
                        Some(action @ 6..=8) => {
                            let mut object = object;
                            let style =
                                object.geometry_options.get_or_insert_with(Default::default);
                            style.rotation = match action {
                                6 => style.rotation + 90.0,
                                7 => style.rotation - 90.0,
                                _ => 0.0,
                            }
                            .rem_euclid(360.0);
                            s.replace_geometry(object);
                        }
                        Some(9) => {
                            *s.attrs.get_mut(object.annotation_type) =
                                AttrStore::default().get(object.annotation_type).clone();
                            s.apply_geometry_style();
                            invalidate(s.props.hwnd);
                        }
                        _ => {}
                    }
                }
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            let s = &mut *ptr;
            let had_draft = s.draft.is_some();
            s.discard_draft();
            s.trace(|| format!("qpc={} hwnd={:?} module=canvas msg=0x{msg:04x} capture={:?} draft_discarded={had_draft}", qpc(), hwnd.0, GetCapture().0));
            if msg == WM_CANCELMODE && GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
            LRESULT(0)
        }
        WM_PAINT => {
            paint_canvas(hwnd, &mut *ptr);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

fn clamp_point(rect: Option<NormRect>, p: POINT) -> POINT {
    if let Some(r) = rect {
        POINT {
            x: p.x.clamp(0, r.width() - 1),
            y: p.y.clamp(0, r.height() - 1),
        }
    } else {
        p
    }
}

unsafe fn start_text(ptr: *mut Session, p: POINT) -> Result<(), String> {
    let r = (*ptr).selection.ok_or("missing selection")?;
    let canvas = (*ptr).canvas;
    let dpi = GetDpiForWindow(canvas).max(96);
    let scale = |dip| toolbar_layout::scale(dip, dpi);
    let original = (*ptr).doc.as_ref().and_then(|doc| {
        doc.annotations
            .iter()
            .rev()
            .find(|item| {
                item.text.as_ref().is_some_and(|_| {
                    let (l, t, right, bottom) = item.geometry.normalized();
                    (p.x as f32) >= l
                        && (p.x as f32) <= right
                        && (p.y as f32) >= t
                        && (p.y as f32) <= bottom
                })
            })
            .cloned()
    });
    let previous = original.as_ref().and_then(|item| item.text.as_ref());
    if let Some(style) = previous {
        let attrs = &mut (*ptr).attrs.text;
        attrs.color = style.text_color;
        if attrs.font_family != style.font_family {
            attrs.font_label = super::system_fonts::installed_families()
                .ok()
                .and_then(|fonts| {
                    fonts
                        .into_iter()
                        .find(|font| font.name == style.font_family)
                })
                .map_or_else(|| style.font_family.clone(), |font| font.label);
            attrs.font_family.clone_from(&style.font_family);
        }
        attrs.font_size = style.font_size;
        attrs.font_weight = style.font_weight;
        attrs.text_italic = style.italic;
        attrs.text_outline = style.outline;
        attrs.text_background = style.background.is_some();
        invalidate((*ptr).props.hwnd);
    }
    let margin = scale(5).min((r.width() - 1) / 2);
    let height = r.height().min(scale(42));
    let x = previous.map_or(p.x.min((r.width() - scale(80)).max(0)), |style| {
        (style.text_bounds.x0 as i32 - margin - 1).max(0)
    });
    let y = previous.map_or(p.y.min(r.height() - height), |style| {
        (style.text_bounds.y0 as i32 - 1).max(0)
    });
    let width = previous.map_or(r.width() - x, |style| {
        (style.text_bounds.x1 as i32 + margin - x).clamp(1, r.width() - x)
    });
    let attrs = &(*ptr).attrs.text;
    let font_size = attrs.font_size.round().clamp(10.0, 96.0) as i32;
    let text = crate::platform::tray::to_wide(&previous.map_or_else(String::new, |style| {
        style.text.replace("\r\n", "\n").replace("\n", "\r\n")
    }));
    let module = GetModuleHandleW(None).map_err(|e| e.to_string())?;
    let edit = CreateWindowExW(
        Default::default(),
        w!("EDIT"),
        PCWSTR(text.as_ptr()),
        WS_CHILD
            | WS_VISIBLE
            | WS_BORDER
            | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32),
        x,
        y,
        width,
        height,
        Some(canvas),
        None,
        Some(module.into()),
        None,
    )
    .map_err(|e| e.to_string())?;
    let font = text_editor_font(attrs);
    SendMessageW(
        edit,
        WM_SETFONT,
        Some(WPARAM(font.0 as usize)),
        Some(LPARAM(1)),
    );
    // EM_SETMARGINS (left and right), in physical client pixels.
    SendMessageW(
        edit,
        0x00d3,
        Some(WPARAM(3)),
        Some(LPARAM((margin | (margin << 16)) as isize)),
    );
    (*ptr).edit = Some(TextEditor {
        hwnd: edit,
        bounds: Geometry {
            x0: (x + margin + 1).min(r.width() - 1) as f32,
            y0: (y + 1).min(r.height() - 1) as f32,
            x1: (x + width - margin) as f32,
            y1: r.height() as f32,
        },
        font,
        font_size,
        font_family: attrs.font_family.clone(),
        font_weight: attrs.font_weight,
        italic: attrs.text_italic,
        original,
        max_height: r.height() - y,
        color: (*ptr).attrs.text.color,
    });
    (*ptr).refresh_text_style();
    (*ptr).edit.as_ref().unwrap().fit_height();
    let _ = SetForegroundWindow(canvas);
    let _ = SetFocus(Some(edit));
    SendMessageW(edit, 0x00b1, Some(WPARAM(usize::MAX)), Some(LPARAM(-1)));
    Ok(())
}

unsafe fn fill(hdc: HDC, r: RECT, color: u32) {
    let brush = CreateSolidBrush(COLORREF(color));
    let _ = FillRect(hdc, &r, brush);
    let _ = DeleteObject(brush.into());
}

fn dib_info(width: i32, height: i32) -> BITMAPINFO {
    BITMAPINFO {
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
    }
}

unsafe fn paint_geometry_handles(dc: HDC, object: &AnnotationObject, dpi: u32) {
    let dip = |size| toolbar_layout::scale(size, dpi);
    let spacing = dip(7) as f32;
    let style = object.geometry_options.unwrap_or_default();
    let center = geometry_edit::center(&object.geometry);
    let (l, t, r, b) = object.geometry.normalized();
    let as_point = |(x, y): (f32, f32)| POINT {
        x: x.round() as i32,
        y: y.round() as i32,
    };
    let world = |p| as_point(geometry_edit::rotate(p, center, style.rotation));
    let pen = CreatePen(
        PS_SOLID,
        dip(1).max(1),
        COLORREF(super::theme::ToolbarTheme::BLUE),
    );
    let old_pen = SelectObject(dc, pen.into());
    let old_brush = SelectObject(dc, GetStockObject(WHITE_BRUSH));
    let _ = Polyline(
        dc,
        &[
            world((l, t)),
            world((r, t)),
            world((r, b)),
            world((l, b)),
            world((l, t)),
        ],
    );
    for (grip, p) in geometry_edit::handles(object, spacing) {
        let POINT { x, y } = as_point(p);
        if matches!(grip, Grip::Resize(..)) {
            let half = dip(3).max(1);
            let _ = Rectangle(dc, x - half, y - half, x + half + 1, y + half + 1);
        } else {
            let half = dip(4);
            if grip == Grip::Rotate {
                let _ = Polyline(dc, &[world((center.0, t)), as_point(p)]);
            }
            let _ = Ellipse(dc, x - half, y - half, x + half + 1, y + half + 1);
        }
    }
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    let _ = DeleteObject(pen.into());
}

struct CanvasBuffer {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    width: i32,
    height: i32,
}

impl CanvasBuffer {
    unsafe fn new(reference: HDC, width: i32, height: i32) -> Option<Self> {
        let dc = CreateCompatibleDC(Some(reference));
        if dc.0.is_null() {
            return None;
        }
        let bitmap = CreateCompatibleBitmap(reference, width, height);
        if bitmap.0.is_null() {
            let _ = DeleteDC(dc);
            return None;
        }
        let previous = SelectObject(dc, bitmap.into());
        Some(Self {
            dc,
            bitmap,
            previous,
            width,
            height,
        })
    }
}

impl Drop for CanvasBuffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

unsafe fn present_canvas(destination: HDC, s: &mut Session) {
    let Some(doc) = &s.doc else {
        return;
    };
    let (width, height) = (doc.image_width as i32, doc.image_height as i32);
    if !s
        .canvas_buffer
        .as_ref()
        .is_some_and(|b| b.width == width && b.height == height)
    {
        s.canvas_buffer = CanvasBuffer::new(destination, width, height);
    }
    let Some(dc) = s.canvas_buffer.as_ref().map(|buffer| buffer.dc) else {
        // On allocation failure keep the existing frame. Never expose stale pixels
        // after a redaction or fall back to a partially painted edit frame.
        fill(
            destination,
            RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            },
            crate::editor::theme::Palette::LIGHT.inverse,
        );
        return;
    };
    draw_canvas_frame(dc, s);
    let _ = BitBlt(destination, 0, 0, width, height, Some(dc), 0, 0, SRCCOPY);
}

unsafe fn paint_canvas(hwnd: HWND, s: &mut Session) {
    let mut paint = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut paint);
    present_canvas(dc, s);
    let _ = EndPaint(hwnd, &paint);
    if let Some(t0) = s.paint_start.take() {
        if s.metrics.preview_ms.len() < 4096 {
            s.metrics.preview_ms.push(qpc_ms(t0, qpc(), qpc_freq()));
        }
    }
}

unsafe fn draw_canvas_frame(dc: HDC, s: &mut Session) {
    if let Some(doc) = &s.doc {
        let (w, h) = (doc.image_width as i32, doc.image_height as i32);
        if s.rendered_revision != Some(doc.revision) {
            // A failed composition must not expose pixels behind an obscuring annotation.
            if doc
                .annotations
                .iter()
                .any(|object| matches!(object.annotation_type, Tool::Mosaic | Tool::SolidBlock))
            {
                fill(
                    dc,
                    RECT {
                        left: 0,
                        top: 0,
                        right: w,
                        bottom: h,
                    },
                    crate::editor::theme::Palette::LIGHT.inverse,
                );
                return;
            }
        }
        let base = if s.rendered_revision == Some(doc.revision) {
            &s.preview
        } else {
            &doc.original_image
        };
        let draft_object = s
            .draft
            .as_ref()
            .and_then(|draft| draft.object(&s.attrs))
            .or_else(|| {
                if s.tool != Some(Tool::Serial) {
                    return None;
                }
                let point = s.serial_hover?;
                if doc.annotations.iter().any(|item| {
                    if item.annotation_type != Tool::Serial {
                        return false;
                    }
                    let (l, t, r, b) = item.geometry.normalized();
                    (point.x as f32) >= l
                        && (point.x as f32) <= r
                        && (point.y as f32) >= t
                        && (point.y as f32) <= b
                }) {
                    return None;
                }
                let mut ghost = Draft::new(Tool::Serial, point).object(&s.attrs)?;
                ghost.opacity = 0.62;
                Some(ghost)
            });
        let pixels = if let Some(draft) = draft_object
            .as_ref()
            .filter(|o| o.annotation_type == Tool::Eraser)
        {
            s.scratch.clone_from(base);
            tacklume_annotations::composite::apply_eraser(
                &mut s.scratch,
                &doc.original_image,
                doc.image_width,
                doc.image_height,
                draft,
            );
            &s.scratch
        } else if let (Some(renderer), Some(draft)) = (&s.renderer, draft_object.as_ref()) {
            s.scratch.clone_from(base);
            match renderer.draft(&mut s.scratch, w as u32, h as u32, draft) {
                Ok(()) => &s.scratch,
                Err(error) => {
                    eprintln!("annotation draft: {error}");
                    base
                }
            }
        } else {
            base
        };
        let _ = StretchDIBits(
            dc,
            0,
            0,
            w,
            h,
            0,
            0,
            w,
            h,
            Some(pixels.as_ptr().cast()),
            &dib_info(w, h),
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        // A uniform background does not visibly change when pixelated.
        // Show the affected area while dragging, outside the export buffer.
        if let Some(draft) = draft_object.as_ref().filter(|object| {
            matches!(object.annotation_type, Tool::Mosaic | Tool::Eraser)
                && object.points.is_empty()
        }) {
            let (left, top, right, bottom) = draft.geometry.normalized();
            let rect = RECT {
                left: left.floor() as i32,
                top: top.floor() as i32,
                right: right.ceil() as i32,
                bottom: bottom.ceil() as i32,
            };
            let brush = CreateSolidBrush(COLORREF(toolbar_icons::ACCENT));
            let _ = FrameRect(dc, &rect, brush);
            let _ = DeleteObject(brush.into());
        }
        if let Some(id) = s.selected_id {
            if let Some(object) = s
                .doc
                .as_ref()
                .and_then(|doc| doc.annotations.iter().find(|o| o.annotation_id == id))
            {
                if is_geometry(object.annotation_type)
                    || (object.annotation_type == Tool::Mosaic && object.points.is_empty())
                {
                    paint_geometry_handles(dc, object, s.dpi);
                } else {
                    let (left, top, right, bottom) = object.geometry.normalized();
                    let rect = RECT {
                        left: left.floor() as i32 - 2,
                        top: top.floor() as i32 - 2,
                        right: right.ceil() as i32 + 2,
                        bottom: bottom.ceil() as i32 + 2,
                    };
                    let brush = CreateSolidBrush(COLORREF(crate::editor::theme::Palette::LIGHT.accent));
                    let _ = FrameRect(dc, &rect, brush);
                    let _ = DeleteObject(brush.into());
                }
            }
        }
        let brush = CreateSolidBrush(COLORREF(toolbar_icons::ACCENT));
        let _ = FrameRect(
            dc,
            &RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            },
            brush,
        );
        let _ = DeleteObject(brush.into());
        for (x, y) in [
            (0, 0),
            (w / 2, 0),
            (w, 0),
            (0, h / 2),
            (w, h / 2),
            (0, h),
            (w / 2, h),
            (w, h),
        ] {
            fill(
                dc,
                RECT {
                    left: x - 3,
                    top: y - 3,
                    right: x + 4,
                    bottom: y + 4,
                },
                crate::editor::theme::Palette::LIGHT.surface_raised,
            );
        }
    }
}

unsafe extern "system" fn toolbar_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Session;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    const TIP_TIMER: usize = 21;
    match msg {
        WM_TIMER if w.0 == TIP_TIMER => {
            let _ = KillTimer(Some(hwnd), TIP_TIMER);
            let s = &mut *ptr;
            if let (Some(tooltip), Some(index)) = (&mut s.tooltip, s.hover) {
                let button = s.layout.buttons[index];
                let mut cursor = POINT::default();
                let mut anchor = POINT {
                    x: (button.left + button.right) / 2,
                    y: s.layout.window.bottom - s.layout.window.top,
                };
                if GetCursorPos(&mut cursor).is_ok()
                    && ScreenToClient(hwnd, &mut cursor).as_bool()
                    && point_in_rect(cursor.x, cursor.y, &button)
                    && ClientToScreen(hwnd, &mut anchor).as_bool()
                    && GetCapture().0.is_null()
                {
                    tooltip.show(index, anchor, s.dpi);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE | MOUSE_LEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_CANCELMODE
        | WM_CAPTURECHANGED => {
            let s = &mut *ptr;
            let p = point(l);
            let button = s
                .layout
                .buttons
                .iter()
                .position(|r| point_in_rect(p.x, p.y, r));
            match msg {
                WM_MOUSEMOVE => {
                    if s.hover != button {
                        s.hover = button;
                        let _ = KillTimer(Some(hwnd), TIP_TIMER);
                        if let Some(tooltip) = &mut s.tooltip {
                            tooltip.hide();
                            if button.is_some() && s.pressed.is_none() {
                                SetTimer(
                                    Some(hwnd),
                                    TIP_TIMER,
                                    crate::editor::theme::ToolbarTheme::TIP_DELAY_MS,
                                    None,
                                );
                            }
                        }
                        invalidate(hwnd);
                    }
                    let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    });
                }
                MOUSE_LEAVE => {
                    s.hover = None;
                    let _ = KillTimer(Some(hwnd), TIP_TIMER);
                    if let Some(tooltip) = &mut s.tooltip {
                        tooltip.hide();
                    }
                    invalidate(hwnd);
                }
                WM_LBUTTONDOWN => {
                    let _ = KillTimer(Some(hwnd), TIP_TIMER);
                    if let Some(tooltip) = &mut s.tooltip {
                        tooltip.hide();
                    }
                    s.pressed = button;
                    invalidate(hwnd);
                    if button.is_some() {
                        SetCapture(hwnd);
                    }
                }
                WM_LBUTTONUP => {
                    let pressed = s.pressed.take();
                    if pressed.is_some() && pressed == button {
                        s.command = button;
                    }
                    invalidate(hwnd);
                    if GetCapture() == hwnd {
                        let _ = ReleaseCapture();
                    }
                }
                _ => {
                    s.pressed = None;
                    if msg == WM_CANCELMODE && GetCapture() == hwnd {
                        let _ = ReleaseCapture();
                    }
                }
            }
            LRESULT(0)
        }
        WM_SIZE | WM_DPICHANGED => {
            invalidate(hwnd);
            LRESULT(0)
        }
        #[cfg(test)]
        WM_PRINTCLIENT => {
            let s = &*ptr;
            let mut rect = RECT::default();
            let _ = GetClientRect(hwnd, &mut rect);
            toolbar_icons::paint_to_dc(
                HDC(w.0 as *mut _),
                rect,
                &s.layout.buttons,
                s.dpi,
                toolbar_icons::ButtonState {
                    active: s.tool.and_then(tool_index),
                    ellipse: s.geometry_tool == Tool::Ellipse,
                    hover: None,
                    pressed: None,
                },
            );
            LRESULT(0)
        }
        WM_PAINT => {
            let s = &*ptr;
            let mut paint = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut paint);
            let mut rect = RECT::default();
            let _ = GetClientRect(hwnd, &mut rect);
            toolbar_icons::paint(
                hwnd,
                rect,
                &s.layout.buttons,
                s.dpi,
                toolbar_icons::ButtonState {
                    active: if s.eraser {
                        Some(toolbar_layout::ERASER)
                    } else {
                        s.tool.and_then(tool_index)
                    },
                    ellipse: s.geometry_tool == Tool::Ellipse,
                    hover: s.hover,
                    pressed: s.pressed,
                },
            );
            let _ = EndPaint(hwnd, &paint);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

unsafe extern "system" fn props_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Session;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    const PROP_HINT_TIMER: usize = 1;
    match msg {
        WM_TIMER if w.0 == PROP_HINT_TIMER => {
            let _ = KillTimer(Some(hwnd), PROP_HINT_TIMER);
            let s = &*ptr;
            if let Some((kind, rect)) = s.props.hover.and_then(|i| s.props.layout.items.get(i)) {
                if let Some(tooltip) = &s.tooltip {
                    let mut anchor = POINT {
                        x: (rect.left + rect.right) / 2,
                        y: rect.bottom,
                    };
                    let _ = ClientToScreen(hwnd, &mut anchor);
                    tooltip.show_text(&kind.label(s.tool), anchor, s.dpi);
                }
            }
            LRESULT(0)
        }
        MOUSE_LEAVE | WM_CANCELMODE | WM_CAPTURECHANGED => {
            let s = &mut *ptr;
            if msg != MOUSE_LEAVE && s.mosaic_slider.take().is_some() {
                s.close_property(false);
            }
            if s.property_panel.is_some() {
                return LRESULT(0);
            }
            let _ = KillTimer(Some(hwnd), PROP_HINT_TIMER);
            if let Some(tooltip) = &s.tooltip {
                tooltip.hide();
            }
            s.props.hover = None;
            s.prop_click = None;
            invalidate(hwnd);
            if msg == WM_CANCELMODE && GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN => {
            let s = &mut *ptr;
            let _ = KillTimer(Some(hwnd), PROP_HINT_TIMER);
            if let Some(tooltip) = &s.tooltip {
                tooltip.hide();
            }
            let p = point(l);
            let hit = s.props.hit(p.x, p.y);
            if let Some((PropKind::MosaicStrength, cell)) =
                hit.and_then(|i| s.props.layout.items.get(i).copied())
            {
                s.close_property(true);
                s.property_edit = Some(PropertyEdit {
                    tool: Tool::Mosaic,
                    before: s.attrs.mosaic.clone(),
                    original: s.selected_mosaic().cloned(),
                    anchor: cell,
                });
                s.mosaic_slider = Some(cell);
                SetCapture(hwnd);
                s.set_mosaic_slider(cell, p.x);
                return LRESULT(0);
            }
            s.prop_click = hit;
            if s.prop_click.is_some() {
                SetCapture(hwnd);
            }
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let s = &mut *ptr;
            if let Some(cell) = s.mosaic_slider.take() {
                s.set_mosaic_slider(cell, point(l).x);
                s.close_property(true);
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
                return LRESULT(0);
            }
            let hit = s.props.hit(point(l).x, point(l).y);
            let pressed = s.prop_click.take();
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
            if let Some((kind, cell)) = pressed
                .filter(|&index| Some(index) == hit)
                .and_then(|index| s.props.layout.items.get(index).copied())
            {
                if s.eraser {
                    match kind {
                        PropKind::EraserRect | PropKind::EraserBrush => {
                            s.attrs.eraser.eraser_rect = kind == PropKind::EraserRect;
                            s.selected_id = None;
                            s.refresh_eraser_bar();
                            invalidate(s.canvas);
                        }
                        PropKind::GeoWidth => s.open_anchored_property(PanelKind::Width, cell),
                        PropKind::EraserClear => {
                            if s.doc
                                .as_ref()
                                .is_some_and(|doc| !doc.annotations.is_empty())
                            {
                                s.open_anchored_property(PanelKind::EraserClear, cell);
                            }
                        }
                        _ => {}
                    }
                } else if s.tool == Some(Tool::Mosaic) {
                    match kind {
                        PropKind::MosaicRect | PropKind::MosaicBrush => {
                            s.attrs.mosaic.mosaic_brush = kind == PropKind::MosaicBrush;
                            s.selected_id = None;
                            s.refresh_mosaic_bar();
                            invalidate(s.canvas);
                        }
                        PropKind::MosaicEffect => {
                            s.open_anchored_property(PanelKind::MosaicEffect, cell)
                        }
                        PropKind::GeoWidth => s.open_anchored_property(PanelKind::Width, cell),
                        _ => {}
                    }
                } else if s.tool == Some(Tool::Serial) {
                    match kind {
                        PropKind::SerialNumber => {
                            s.open_anchored_property(PanelKind::SerialNumber, cell)
                        }
                        PropKind::GeoWidth => s.open_anchored_property(PanelKind::SerialSize, cell),
                        PropKind::CustomColor => s.open_anchored_property(PanelKind::Color, cell),
                        PropKind::SerialStyle => {
                            use tacklume_annotations::doc::GeometryPaint::*;
                            let paint = &mut s.attrs.serial.geometry.paint;
                            *paint = match *paint {
                                Fill => Stroke,
                                Stroke => StrokeAndFill,
                                StrokeAndFill => Fill,
                            };
                        }
                        PropKind::Color(_) => apply_prop(&mut s.attrs, Tool::Serial, kind, hwnd),
                        _ => {}
                    }
                    invalidate(s.canvas);
                    invalidate(s.props.hwnd);
                } else if s.tool.is_some_and(is_geometry) {
                    s.geometry_action(kind, cell);
                } else if matches!(
                    s.tool,
                    Some(Tool::Line | Tool::Arrow | Tool::Pen | Tool::Highlighter | Tool::Text)
                ) && kind == PropKind::CustomColor
                {
                    s.open_anchored_property(PanelKind::Color, cell);
                } else if let Some(
                    tool @ (Tool::Line | Tool::Arrow | Tool::Pen | Tool::Highlighter),
                ) = s.tool
                {
                    let panel = match kind {
                        PropKind::ArrowHead => Some(PanelKind::ArrowHead),
                        PropKind::HighlightMode => Some(PanelKind::HighlightMode),
                        PropKind::GeoDash => Some(PanelKind::Dash),
                        PropKind::GeoWidth => Some(PanelKind::Width),
                        PropKind::GeoOpacity => Some(PanelKind::Opacity),
                        _ => None,
                    };
                    if let Some(panel) = panel {
                        s.open_anchored_property(panel, cell);
                    } else {
                        apply_prop(&mut s.attrs, tool, kind, hwnd);
                    }
                } else if s.tool == Some(Tool::Text) {
                    let panel = match kind {
                        PropKind::TextFont => Some(PanelKind::TextFont),
                        PropKind::TextSize => Some(PanelKind::TextSize),
                        _ => None,
                    };
                    if let Some(panel) = panel {
                        s.open_anchored_property(panel, cell);
                    } else {
                        apply_prop(&mut s.attrs, Tool::Text, kind, hwnd);
                        s.refresh_text_style();
                    }
                } else if let Some(tool) = s.tool {
                    apply_prop(&mut s.attrs, tool, kind, hwnd);
                }
            }
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_MOUSEWHEEL
            if (*ptr).tool.is_some_and(|tool| {
                is_geometry(tool) || matches!(tool, Tool::Arrow | Tool::Pen | Tool::Highlighter)
            }) =>
        {
            let s = &mut *ptr;
            let mut cursor = point(l);
            let _ = ScreenToClient(hwnd, &mut cursor);
            let kind = s
                .props
                .hit(cursor.x, cursor.y)
                .and_then(|i| s.props.layout.items.get(i).map(|item| item.0));
            if let Some(tool) = s.tool {
                let direction = ((w.0 >> 16) as i16).signum() as f32;
                let attrs = s.attrs.get_mut(tool);
                match kind {
                    Some(PropKind::GeoWidth)
                        if attrs.geometry.paint
                            != tacklume_annotations::doc::GeometryPaint::Fill =>
                    {
                        attrs.stroke_width = (attrs.stroke_width + direction).clamp(1.0, 100.0);
                    }
                    Some(PropKind::GeoOpacity) => {
                        attrs.geometry.opacity =
                            (attrs.geometry.opacity + direction * 0.05).clamp(0.0, 1.0);
                    }
                    _ => return LRESULT(0),
                }
                if is_geometry(tool) {
                    s.apply_geometry_style();
                }
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let s = &mut *ptr;
            if let Some(cell) = s.mosaic_slider {
                s.set_mosaic_slider(cell, point(l).x);
                return LRESULT(0);
            }
            let hit = s.props.hit(point(l).x, point(l).y);
            if s.props.hover != hit {
                let _ = KillTimer(Some(hwnd), PROP_HINT_TIMER);
                if let Some(tooltip) = &s.tooltip {
                    tooltip.hide();
                }
                if hit.is_some() && s.prop_click.is_none() {
                    let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    });
                    let _ = SetTimer(
                        Some(hwnd),
                        PROP_HINT_TIMER,
                        super::theme::ToolbarTheme::TIP_DELAY_MS,
                        None,
                    );
                }
                s.props.hover = hit;
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let s = &*ptr;
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            let mut rect = RECT::default();
            let _ = GetClientRect(hwnd, &mut rect);
            if s.eraser || s.tool.is_some() {
                let selected = if s.tool == Some(Tool::Serial) {
                    s.selected_serial().and_then(|item| item.serial)
                } else {
                    None
                };
                let mut displayed = None;
                if let Some(mark) = selected {
                    let mut attrs = s.attrs.clone();
                    attrs.serial.serial_number = mark.number;
                    displayed = Some(attrs);
                }
                props_bar::paint_props(
                    hwnd,
                    dc,
                    rect,
                    if s.eraser { Some(Tool::Eraser) } else { s.tool },
                    displayed.as_ref().unwrap_or(&s.attrs),
                    &s.props.layout,
                    s.dpi,
                    s.props.hover,
                    s.prop_click,
                );
            }
            let _ = EndPaint(hwnd, &paint);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

pub(crate) unsafe fn make_font(height: i32, weight: i32, family: PCWSTR) -> HFONT {
    font_with_quality(height, weight, family, CLEARTYPE_QUALITY)
}

pub(crate) unsafe fn make_ui_font(height: i32, weight: i32, family: PCWSTR) -> HFONT {
    font_with_quality(height, weight, family, ANTIALIASED_QUALITY)
}

unsafe fn font_with_quality(
    height: i32,
    weight: i32,
    family: PCWSTR,
    quality: FONT_QUALITY,
) -> HFONT {
    CreateFontW(
        -height,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        quality,
        DEFAULT_PITCH.0 as u32,
        family,
    )
}

fn preferred_save_dir(config: &crate::config::AppConfig) -> &Path {
    let recent = Path::new(&config.last_save_dir);
    if config.remember_dir && recent.is_dir() {
        recent
    } else {
        Path::new(&config.save_directory)
    }
}

fn quick_save(image: &OwnedImage) -> Result<PathBuf, String> {
    let config = crate::config::AppConfig::load();
    let saved = preferred_save_dir(&config);
    let directory = if saved.is_dir() {
        saved.to_path_buf()
    } else {
        std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .ok_or("找不到用户目录，请先使用另存为。")?
            .join("Pictures")
            .join("Tacklume")
    };
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let format = if config.default_save_format.eq_ignore_ascii_case("jpg") {
        ImageFormat::Jpeg
    } else {
        ImageFormat::Png
    };
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis();
    let sequence = SEQ.fetch_add(1, Ordering::Relaxed);
    let path = directory.join(format!(
        "Tacklume-{stamp}-{}-{sequence}.{}",
        std::process::id(),
        format.ext()
    ));
    write_saved_image(image, &path, format, config.jpeg_quality)?;
    Ok(path)
}

pub(crate) fn save_image_as(owner: HWND, image: &OwnedImage) -> Result<Option<PathBuf>, String> {
    let mut config = crate::config::AppConfig::load();
    let jpeg = ImageFormat::parse(&config.default_save_format) == ImageFormat::Jpeg;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let filename = format!("Tacklume_{stamp}_{seq:04}");
    let mut file = vec![0u16; 32768];
    for (slot, ch) in file.iter_mut().zip(filename.encode_utf16()) {
        *slot = ch;
    }
    let filter = crate::platform::tray::to_wide(
        "PNG 图片 (*.png)\0*.png\0JPEG 图片 (*.jpg;*.jpeg)\0*.jpg;*.jpeg\0",
    );
    let initial = preferred_save_dir(&config);
    let initial: Vec<_> = if initial.is_dir() {
        initial.as_os_str().encode_wide().chain([0]).collect()
    } else {
        vec![0]
    };
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrTitle: w!("另存为图像"),
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: if jpeg { 2 } else { 1 },
        lpstrInitialDir: if initial.len() > 1 {
            PCWSTR(initial.as_ptr())
        } else {
            PCWSTR::null()
        },
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        Flags: OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    loop {
        if !unsafe { GetSaveFileNameW(&mut dialog) }.as_bool() {
            let error = unsafe { CommDlgExtendedError() };
            return if error.0 == 0 {
                Ok(None)
            } else {
                Err(format!("无法打开保存对话框（错误 0x{:x}）", error.0))
            };
        }
        let end = file.iter().position(|&ch| ch == 0).unwrap_or(file.len());
        let chosen = PathBuf::from(std::ffi::OsString::from_wide(&file[..end]));
        let (path, format) = match save_destination(chosen, dialog.nFilterIndex) {
            Ok(target) => target,
            Err(error) => {
                message_tip("另存为", &error);
                continue;
            }
        };
        if path.exists() {
            let body = format!("文件已存在，是否替换？\n{}", path.display());
            if unsafe {
                !crate::editor::chrome::confirm(
                    Some(owner),
                    crate::editor::chrome::Card::ask("替换文件", &body, "替换"),
                )
            } {
                continue;
            }
        }
        write_saved_image(image, &path, format, config.jpeg_quality)?;
        if let Some(parent) = path.parent().filter(|_| config.remember_dir) {
            config.last_save_dir = parent.to_string_lossy().into_owned();
        }
        config.default_save_format = format.ext().into();
        config.save();
        return Ok(Some(path));
    }
}

fn save_destination(mut path: PathBuf, filter: u32) -> Result<(PathBuf, ImageFormat), String> {
    let format = match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("png") => ImageFormat::Png,
        Some(ext) if ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg") => {
            ImageFormat::Jpeg
        }
        None | Some("") => {
            let format = if filter == 2 {
                ImageFormat::Jpeg
            } else {
                ImageFormat::Png
            };
            path.set_extension(format.ext());
            format
        }
        _ => return Err("请选择 PNG 或 JPEG，或使用 .png、.jpg、.jpeg 扩展名。".into()),
    };
    Ok((path, format))
}

fn write_saved_image(
    image: &OwnedImage,
    path: &Path,
    format: ImageFormat,
    jpeg_quality: f32,
) -> Result<(), String> {
    use std::fs::{self, OpenOptions};
    let options = EncodeOptions {
        format,
        jpeg_quality,
    };
    let (bytes, _) = tacklume_output::encode::encode_bytes(image, &options)?;
    let sequence = SEQ.fetch_add(1, Ordering::Relaxed);
    let temp = path.with_file_name(format!(
        ".tacklume-{}-{sequence}.partial",
        std::process::id()
    ));
    let explain = |error| format!("无法保存到 {}：{error}", path.display());
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(explain)?;
    let write = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = write.and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result.map_err(explain)
}

pub(crate) unsafe fn copy_position_text(owner: HWND, text: &str) -> Result<(), String> {
    use windows::Win32::Foundation::GlobalFree;
    use windows::Win32::System::{
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
    };
    let text: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    OpenClipboard(Some(owner)).map_err(|e| e.to_string())?;
    let result = (|| {
        let data = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2).map_err(|e| e.to_string())?;
        let target = GlobalLock(data).cast::<u16>();
        if target.is_null() {
            let _ = GlobalFree(Some(data));
            return Err("无法写入剪贴板。".into());
        }
        std::ptr::copy_nonoverlapping(text.as_ptr(), target, text.len());
        let _ = GlobalUnlock(data);
        if let Err(error) = EmptyClipboard()
            .and_then(|()| SetClipboardData(13, Some(windows::Win32::Foundation::HANDLE(data.0))))
        {
            let _ = GlobalFree(Some(data));
            return Err(error.to_string());
        }
        Ok(())
    })();
    let _ = CloseClipboard();
    result
}

pub fn message_tip(title: &str, body: &str) {
    unsafe {
        crate::editor::chrome::notice(None, title, body);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_click_and_drag_share_number_and_marker_bounds() {
        let mut attrs = AttrStore::default();
        attrs.serial.serial_number = 48;
        let mut draft = Draft::new(Tool::Serial, POINT { x: 35, y: 40 });
        let mark = draft.object(&attrs).unwrap();
        assert_eq!(mark.serial.unwrap().number, 48);
        assert_eq!(mark.serial.unwrap().tip, None);
        assert_eq!(mark.geometry.normalized(), (20.0, 25.0, 50.0, 55.0));
        draft.update(POINT { x: 140, y: 96 }, false, false);
        let mark = draft.object(&attrs).unwrap();
        assert_eq!(mark.serial.unwrap().tip, Some((140.0, 96.0)));
    }

    #[test]
    fn save_uses_selected_format_and_replaces_confirmed_destination() {
        assert_eq!(
            save_destination(PathBuf::from("截图"), 2).unwrap(),
            (PathBuf::from("截图.jpg"), ImageFormat::Jpeg)
        );
        assert_eq!(
            save_destination(PathBuf::from("截图.PNG"), 2).unwrap().1,
            ImageFormat::Png
        );
        assert!(save_destination(PathBuf::from("截图.txt"), 1).is_err());

        let path = std::env::temp_dir().join(format!(
            "Tacklume-save-test-{}-{}.png",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let pixels = [30, 100, 180, 255].repeat(6);
        let image = OwnedImage::from_bgra(3, 2, pixels.clone(), SourceType::Synthetic).unwrap();
        write_saved_image(&image, &path, ImageFormat::Png, 0.90).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(
            tacklume_output::encode::decode_png_wh_pixels(&bytes).unwrap(),
            (3, 2, pixels)
        );
    }

    #[test]
    fn mosaic_brush_ignores_clicks_and_keeps_shift_segments_straight() {
        let attrs = AttrStore::default();
        let mut brush = Draft::new(Tool::Mosaic, POINT { x: 1, y: 1 });
        brush.path_mask = true;
        assert!(brush.object(&attrs).is_none());
        brush.update(POINT { x: 4, y: 7 }, false, false);
        brush.update(POINT { x: 8, y: 20 }, true, false);
        brush.update(POINT { x: 25, y: 10 }, true, false);
        assert_eq!(
            brush.object(&attrs).unwrap().points,
            [(1.0, 1.0), (4.0, 7.0), (25.0, 10.0)]
        );
    }

    #[test]
    fn pencil_shift_replaces_only_the_current_straight_segment() {
        let mut draft = Draft::new(Tool::Pen, POINT { x: 1, y: 1 });
        assert!(draft.object(&AttrStore::default()).is_some());
        for (x, y, shift) in [(4, 7, false), (8, 4, true), (20, 12, true), (25, 5, false)] {
            draft.update(POINT { x, y }, shift, false);
        }
        assert_eq!(
            draft.points,
            [(1.0, 1.0), (4.0, 7.0), (20.0, 12.0), (25.0, 5.0)]
        );
    }

    #[test]
    fn fresh_capture_resets_tools_and_session_styles() {
        let mut previous = Session::new();
        previous.tool = Some(Tool::Ellipse);
        previous.geometry_tool = Tool::Ellipse;
        previous.attrs.rect.stroke_width = 12.0;
        previous.attrs.rect.color = PRESET_COLORS[4];
        previous.attrs.ellipse.geometry.inner_ratio = 0.7;
        previous.attrs.ellipse.geometry.sweep_angle = 90.0;
        previous.attrs.highlighter.geometry.opacity = 0.8;
        previous.attrs.text.font_size = 48.0;
        previous.attrs.mosaic.mosaic_block = 32;
        previous.eraser = true;
        previous.attrs.eraser.stroke_width = 30.0;
        drop(previous);

        let next = Session::new();
        assert!(next.tool.is_none());
        assert_eq!(next.geometry_tool, Tool::Rect);
        assert_eq!(next.attrs.rect.stroke_width, 3.0);
        assert_eq!(next.attrs.rect.color, PRESET_COLORS[0]);
        assert_eq!(next.attrs.ellipse.geometry.inner_ratio, 0.0);
        assert_eq!(next.attrs.ellipse.geometry.sweep_angle, 360.0);
        assert_eq!(next.attrs.highlighter.geometry.opacity, 0.65);
        assert_eq!(next.attrs.text.font_size, 20.0);
        assert_eq!(next.attrs.mosaic.mosaic_block, 12);
        assert!(!next.eraser);
        assert_eq!(next.attrs.eraser.stroke_width, 12.0);
        assert!(next.doc.is_none());
        assert_eq!(next.history.undo_len(), 0);
        assert_eq!(next.history.redo_len(), 0);
    }

    #[test]
    fn rectangle_requires_a_nontrivial_two_dimensional_drag() {
        let attrs = AttrStore::default();
        let mut draft = Draft::new(Tool::Rect, POINT { x: 10, y: 10 });
        assert!(draft.object(&attrs).is_none());
        draft.update(POINT { x: 11, y: 11 }, false, false);
        assert!(draft.object(&attrs).is_none());
        draft.update(POINT { x: 16, y: 14 }, false, false);
        assert!(draft.object(&attrs).is_some());
    }
}

#[cfg(test)]
#[path = "ui_evidence.rs"]
pub(super) mod ui_evidence;
