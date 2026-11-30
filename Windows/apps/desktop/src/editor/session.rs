use crate::editor::icons as toolbar_icons;
use crate::editor::layout::{self as toolbar_layout, Layout, LABELS};
use crate::editor::renderer::AnnotationRenderer;
use crate::editor::tooltip::ToolbarTooltip;
use std::{
    io::Write,
    mem::size_of,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use tacklume_annotations::{
    command::History,
    doc::{
        AnnotationDocument, AnnotationObject, AnnotationType as Tool, Geometry, MosaicProps,
        TextProps,
    },
};
use tacklume_capture::{
    capture::FrozenOutput,
    coordinate::{point_in_rect, NormRect},
    overlay::OverlayHost,
    readback::readback_selection,
    selection::{DragMode, HitZone, SelectionModel},
    timing::{qpc, qpc_freq, qpc_ms},
};
use tacklume_output::{
    clipboard::copy_image,
    encode::{encode_to_file, EncodeOptions, ImageFormat},
    image::{OwnedImage, SourceType},
    output::default_clipboard_combo,
};
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, GCS_COMPSTR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_ADD, VK_CONTROL, VK_OEM_MINUS, VK_OEM_PLUS, VK_SHIFT, VK_SUBTRACT,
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
                GetCapture, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE,
                TRACKMOUSEEVENT, VK_ESCAPE, VK_RETURN,
            },
            WindowsAndMessaging::*,
        },
    },
};

const TOOLS: [Tool; 9] = [
    Tool::Rect,
    Tool::Ellipse,
    Tool::Line,
    Tool::Arrow,
    Tool::Pen,
    Tool::Highlighter,
    Tool::Text,
    Tool::Mosaic,
    Tool::SolidBlock,
];
const UNDO: usize = 9;
const REDO: usize = 10;
const PIN: usize = 11;
const COPY: usize = 12;
const SAVE: usize = 13;
const CANCEL: usize = 14;
const FINISH: usize = 15;
const MOUSE_LEAVE: u32 = 0x02A3;
static TRACE: AtomicBool = AtomicBool::new(false);
static SEQ: AtomicU32 = AtomicU32::new(0);

pub fn enable_trace() {
    TRACE.store(true, Ordering::Relaxed);
}

#[derive(Debug)]
pub enum AnnotateOutcome {
    Cancelled,
    Copied,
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
}

impl Draft {
    fn new(tool: Tool, p: POINT) -> Self {
        Self {
            tool,
            start: p,
            end: p,
            points: vec![(p.x as f32, p.y as f32)],
        }
    }

    fn update(&mut self, p: POINT) {
        if p == self.end {
            return;
        }
        self.end = p;
        if matches!(self.tool, Tool::Pen | Tool::Highlighter) {
            self.points.push((p.x as f32, p.y as f32));
        }
    }

    fn object(&self) -> Option<AnnotationObject> {
        let dx = (self.end.x - self.start.x).abs();
        let dy = (self.end.y - self.start.y).abs();
        let valid = match self.tool {
            Tool::Line | Tool::Arrow => dx.max(dy) >= 3,
            Tool::Pen | Tool::Highlighter => self.points.len() >= 2,
            Tool::Text => false,
            _ => dx >= 3 && dy >= 3,
        };
        if !valid {
            return None;
        }
        let geo = Geometry {
            x0: self.start.x as f32,
            y0: self.start.y as f32,
            x1: self.end.x as f32,
            y1: self.end.y as f32,
        };
        let mut item = AnnotationObject::new_shape(self.tool, geo.clone());
        match self.tool {
            Tool::Mosaic => {
                item.mosaic = Some(MosaicProps {
                    region: geo,
                    block_size: 12,
                    processing_mode: "pixelate".into(),
                })
            }
            Tool::SolidBlock => item.fill_color = [40, 40, 40, 255],
            Tool::Pen => item.points.clone_from(&self.points),
            Tool::Highlighter => {
                item.points.clone_from(&self.points);
                item.stroke_color = [0, 220, 255, 255];
                item.stroke_width = 12.0;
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
    unsafe fn set_size(&mut self, size: i32) {
        let size = size.clamp(10, 96);
        if size == self.font_size {
            return;
        }
        let font = make_font(size, 400, w!("Microsoft YaHei UI"));
        if !font.0.is_null() {
            SendMessageW(
                self.hwnd,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
            let _ = DeleteObject(std::mem::replace(&mut self.font, font).into());
            self.font_size = size;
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

    unsafe fn choose_color(&mut self) {
        let [blue, green, red, _] = self.color;
        let mut custom = [COLORREF(0); 16];
        let mut dialog = CHOOSECOLORW {
            lStructSize: size_of::<CHOOSECOLORW>() as u32,
            hwndOwner: self.hwnd,
            rgbResult: COLORREF(u32::from(red) | (u32::from(green) << 8) | (u32::from(blue) << 16)),
            lpCustColors: custom.as_mut_ptr(),
            Flags: CC_FULLOPEN | CC_RGBINIT,
            ..Default::default()
        };
        if ChooseColorW(&mut dialog).as_bool() {
            let rgb = dialog.rgbResult.0;
            self.color = [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255];
            invalidate(self.hwnd);
        }
    }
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

struct Session {
    doc: Option<AnnotationDocument>,
    history: History,
    tool: Option<Tool>,
    draft: Option<Draft>,
    selection: Option<NormRect>,
    crop: Option<NormRect>,
    canvas: HWND,
    toolbar: HWND,
    tooltip: Option<ToolbarTooltip>,
    layout: Layout,
    dpi: u32,
    hover: Option<usize>,
    pressed: Option<usize>,
    command: Option<usize>,
    edit: Option<TextEditor>,
    preview: Vec<u8>,
    renderer: Option<AnnotationRenderer>,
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
            draft: None,
            selection: None,
            crop: None,
            canvas: HWND::default(),
            toolbar: HWND::default(),
            tooltip: None,
            layout: Layout::default(),
            dpi: 96,
            hover: None,
            pressed: None,
            command: None,
            edit: None,
            preview: Vec::new(),
            renderer: None,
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
            DragMode::None if self.tool.is_some() => "Annotating",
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
        let classes: [(PCWSTR, WNDPROC, WNDCLASS_STYLES); 2] = [
            (
                w!("TacklumeE31Canvas"),
                Some(canvas_proc),
                WNDCLASS_STYLES(0),
            ),
            (w!("TacklumeE31Toolbar"), Some(toolbar_proc), CS_DROPSHADOW),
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
        let make = |class, title| {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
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
        self.canvas = make(w!("TacklumeE31Canvas"), w!("Tacklume annotation"))?;
        self.toolbar = make(w!("TacklumeE31Toolbar"), w!("Tacklume screenshot tools"))?;
        for hwnd in [self.canvas, self.toolbar] {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, self as *mut Self as isize);
        }
        self.tooltip = ToolbarTooltip::new(self.toolbar)
            .map_err(|err| eprintln!("Toolbar tooltip: {err}"))
            .ok();
        Ok(())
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
            self.layout = toolbar_layout::layout(r, info.rcMonitor, dpi);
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
        let b = self.layout.window;
        let radius = toolbar_layout::scale(toolbar_icons::PANEL_DIAMETER, self.dpi);
        let region = CreateRoundRectRgn(
            0,
            0,
            b.right - b.left + 1,
            b.bottom - b.top + 1,
            radius,
            radius,
        );
        if !region.0.is_null() && SetWindowRgn(self.toolbar, Some(region), true) == 0 {
            let _ = DeleteObject(region.into());
        }
        if let Some(tooltip) = &self.tooltip {
            tooltip.hide();
        }
        invalidate(self.toolbar);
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
        if self.tool.is_some() || self.count() > 0 {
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

    unsafe fn discard_draft(&mut self) {
        self.draft = None;
        self.paint_start = None;
        invalidate(self.canvas);
    }

    unsafe fn end_text(&mut self, commit: bool) -> Result<(), String> {
        let Some(edit) = self.edit.take() else {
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
        let (geo, font_size, color) = (edit.bounds.clone(), edit.font_size as f32, edit.color);
        drop(edit);
        let _ = SetFocus(Some(self.canvas));
        if text.is_empty() {
            return Ok(());
        }
        let doc = self.doc.as_mut().ok_or("missing text image")?;
        let mut item = AnnotationObject::new_shape(Tool::Text, geo.clone());
        item.text = Some(TextProps {
            text,
            font_family: "Microsoft YaHei UI".into(),
            font_size,
            font_weight: 400,
            text_color: color,
            text_bounds: geo,
        });
        self.history.add(doc, item);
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
        self.discard_draft();
        if let Some(&tool) = TOOLS.get(id) {
            let next = (self.tool != Some(tool)).then_some(tool);
            if next.is_some() && self.renderer.is_none() {
                self.renderer = Some(AnnotationRenderer::new()?);
            }
            self.tool = next;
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
            }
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
            COPY | FINISH => {
                copy_image(&image, default_clipboard_combo())?;
                Ok(Some(AnnotateOutcome::Copied))
            }
            SAVE => {
                let seq = SEQ.fetch_add(1, Ordering::Relaxed);
                let stamp = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis();
                let filename = format!("Tacklume_{stamp}_{seq:04}.png");
                let Some(path) = choose_save_path(self.toolbar, &filename)? else {
                    return Ok(None);
                };
                encode_to_file(
                    &image,
                    &path,
                    &EncodeOptions {
                        format: ImageFormat::Png,
                        ..Default::default()
                    },
                )?;
                Ok(Some(AnnotateOutcome::Saved(path)))
            }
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
            for hwnd in [self.toolbar, self.canvas] {
                if !hwnd.0.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
    }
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
    frozen: &[FrozenOutput],
    dir: &Path,
) -> Result<(AnnotateOutcome, EditorTimings), String> {
    let mut session = Box::new(Session::new());
    let result = unsafe { pump(&mut session, host, frozen) };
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
    frozen: &[FrozenOutput],
) -> Result<AnnotateOutcome, String> {
    s.create_windows()?;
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
        let before = host.selection.lock().unwrap().clone();
        let state = s.state(&before);
        let count = s.count();
        let at = qpc();
        let mut consumed = false;
        if msg.message == WM_KEYDOWN {
            let key = msg.wParam.0;
            let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            if let Some(editor) = s.edit.as_mut() {
                if !ime_composing(editor.hwnd) {
                    if key == VK_ESCAPE.0 as usize {
                        s.end_text(false)?;
                        consumed = true;
                    } else if key == VK_RETURN.0 as usize && !shift {
                        s.end_text(true)?;
                        consumed = true;
                    } else if ctrl && (key == VK_ADD.0 as usize || key == VK_OEM_PLUS.0 as usize) {
                        editor.set_size(editor.font_size + 2);
                        consumed = true;
                    } else if ctrl
                        && (key == VK_SUBTRACT.0 as usize || key == VK_OEM_MINUS.0 as usize)
                    {
                        editor.set_size(editor.font_size - 2);
                        consumed = true;
                    } else if ctrl && shift && key == b'C' as usize {
                        editor.choose_color();
                        consumed = true;
                    }
                }
            } else if key == VK_ESCAPE.0 as usize {
                if s.draft.is_some() {
                    s.discard_draft();
                    if GetCapture() == s.canvas {
                        let _ = ReleaseCapture();
                    }
                } else {
                    return Ok(AnnotateOutcome::Cancelled);
                }
                consumed = true;
            } else if key == VK_RETURN.0 as usize && s.selection.is_some() {
                s.command = Some(FINISH);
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
        if after.dragging && s.selection.is_some() {
            let _ = ShowWindow(s.canvas, SW_HIDE);
            if changed {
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
                s.selection = Some(rect);
                s.sync_canvas(frozen, rect)?;
                s.position_toolbar(rect, true)?;
                if first && msg.message == WM_LBUTTONUP {
                    s.metrics.release_to_toolbar_ms = Some(qpc_ms(at, qpc(), qpc_freq()));
                }
            }
        }
        if let Some(id) = s.command.take() {
            match s.command(id, frozen) {
                Ok(Some(outcome)) => return Ok(outcome),
                Ok(None) => {}
                Err(e) => message_tip("Tacklume", &e),
            }
            let tool = s.tool;
            let total = s.count();
            s.trace(|| {
                format!(
                    "qpc={} module=toolbar action={} tool={tool:?} count={total}",
                    qpc(),
                    LABELS[id]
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
                SetBkColor(dc, COLORREF(0x00ffffff));
                return LRESULT(GetStockObject(WHITE_BRUSH).0 as isize);
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_NCHITTEST => {
            let p = point(l);
            let selection = SelectionModel {
                rect: (*ptr).selection,
                ..Default::default()
            };
            if (*ptr).tool.is_none() || selection.hit_test(p.x, p.y) != HitZone::Inside {
                return LRESULT(HTTRANSPARENT as isize);
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN => {
            let p = point(l);
            if let Some(tool) = (*ptr).tool {
                if tool == Tool::Text {
                    if let Err(e) = (*ptr).end_text(true).and_then(|_| start_text(ptr, p)) {
                        eprintln!("text input: {e}");
                    }
                } else {
                    (*ptr).draft = Some(Draft::new(tool, p));
                    SetCapture(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let s = &mut *ptr;
            if let Some(draft) = &mut s.draft {
                draft.update(clamp_point(s.selection, point(l)));
                s.paint_start = Some(qpc());
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let s = &mut *ptr;
            if let Some(mut draft) = s.draft.take() {
                draft.update(clamp_point(s.selection, point(l)));
                if let (Some(object), Some(doc)) = (draft.object(), s.doc.as_mut()) {
                    s.history.add(doc, object);
                    if let Err(e) = s.rebuild_preview() {
                        eprintln!("annotation preview: {e}");
                    }
                }
                s.paint_start = None;
                invalidate(hwnd);
            }
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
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
    let width = r.width().min(scale(230));
    let height = r.height().min(scale(90));
    let x = p.x.min(r.width() - width);
    let y = p.y.min(r.height() - height);
    let margin = scale(5).min((width - 1) / 2);
    let font_size = scale(14);
    let module = GetModuleHandleW(None).map_err(|e| e.to_string())?;
    let edit = CreateWindowExW(
        Default::default(),
        w!("EDIT"),
        w!(""),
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
    let font = make_font(font_size, 400, w!("Microsoft YaHei UI"));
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
        max_height: r.height() - y,
        color: [0, 0, 255, 255],
    });
    let _ = SetForegroundWindow(canvas);
    let _ = SetFocus(Some(edit));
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

unsafe fn paint_canvas(hwnd: HWND, s: &mut Session) {
    let mut paint = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut paint);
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
                    0x00221e1a,
                );
                let _ = EndPaint(hwnd, &paint);
                return;
            }
        }
        let base = if s.rendered_revision == Some(doc.revision) {
            &s.preview
        } else {
            &doc.original_image
        };
        let pixels = if let (Some(renderer), Some(draft)) =
            (&s.renderer, s.draft.as_ref().and_then(Draft::object))
        {
            s.scratch.clone_from(base);
            match renderer.draft(&mut s.scratch, w as u32, h as u32, &draft) {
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
        if let Some(draft) = s
            .draft
            .as_ref()
            .and_then(Draft::object)
            .filter(|object| object.annotation_type == Tool::Mosaic)
        {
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
                0x00fff9f5,
            );
        }
    }
    let _ = EndPaint(hwnd, &paint);
    if let Some(t0) = s.paint_start.take() {
        if s.metrics.preview_ms.len() < 4096 {
            s.metrics.preview_ms.push(qpc_ms(t0, qpc(), qpc_freq()));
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
                                SetTimer(Some(hwnd), TIP_TIMER, 350, None);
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
        WM_PAINT => {
            let s = &*ptr;
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            let mut rect = RECT::default();
            let _ = GetClientRect(hwnd, &mut rect);
            toolbar_icons::paint(
                dc,
                rect,
                &s.layout.buttons,
                s.dpi,
                toolbar_icons::ButtonState {
                    active: TOOLS.iter().position(|&tool| Some(tool) == s.tool),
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

pub(crate) unsafe fn make_font(height: i32, weight: i32, family: PCWSTR) -> HFONT {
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
        ANTIALIASED_QUALITY,
        DEFAULT_PITCH.0 as u32,
        family,
    )
}

fn choose_save_path(owner: HWND, filename: &str) -> Result<Option<PathBuf>, String> {
    let mut file = vec![0u16; 32768];
    for (slot, ch) in file.iter_mut().zip(filename.encode_utf16()) {
        *slot = ch;
    }
    let filter: Vec<u16> = "PNG 图片 (*.png)\0*.png\0\0".encode_utf16().collect();
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrTitle: w!("保存截图"),
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrDefExt: w!("png"),
        Flags: OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if unsafe { GetSaveFileNameW(&mut dialog) }.as_bool() {
        let end = file.iter().position(|&ch| ch == 0).unwrap_or(file.len());
        Ok(Some(PathBuf::from(std::ffi::OsString::from_wide(
            &file[..end],
        ))))
    } else {
        let error = unsafe { CommDlgExtendedError() };
        if error.0 == 0 {
            Ok(None)
        } else {
            Err(format!("无法打开保存对话框（错误 0x{:x}）", error.0))
        }
    }
}

pub fn message_tip(title: &str, body: &str) {
    unsafe {
        let title = crate::platform::tray::to_wide(title);
        let body = crate::platform::tray::to_wide(body);
        let _ = MessageBoxW(None, PCWSTR(body.as_ptr()), PCWSTR(title.as_ptr()), MB_OK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangle_requires_a_nontrivial_two_dimensional_drag() {
        let mut draft = Draft::new(Tool::Rect, POINT { x: 10, y: 10 });
        assert!(draft.object().is_none());
        draft.update(POINT { x: 11, y: 11 });
        assert!(draft.object().is_none());
        draft.update(POINT { x: 16, y: 14 });
        assert!(draft.object().is_some());
    }
}
