use super::{
    session::{save_image_as, AnnotateOutcome},
    soft_layer::Surface,
};
use std::{
    mem::size_of,
    time::{Duration, Instant},
};
use tacklume_capture::coordinate::NormRect;
use tacklume_output::{
    clipboard::copy_image_for_window,
    image::{OwnedImage, SourceType},
    output::default_clipboard_combo,
};
use windows::{
    core::w,
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL},
            WindowsAndMessaging::*,
        },
    },
};

const MAX_PIXELS: usize = 24_000_000;

struct Stitch {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
    checkpoints: Vec<usize>,
    position: Option<usize>,
    last_position: usize,
    last_frame: Vec<u8>,
    max_height: usize,
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Unchanged,
    Added,
    NoMatch,
    Limit,
}

const PATCH: [(i32, i32); 5] = [(0, 0), (-2, 0), (2, 0), (0, -2), (0, 2)];

struct Anchor {
    x: usize,
    y: usize,
    patch: [[u8; 3]; PATCH.len()],
}

fn patch_at(pixels: &[u8], width: usize, x: usize, y: usize) -> [[u8; 3]; PATCH.len()] {
    PATCH.map(|(dx, dy)| {
        let index = ((y as i32 + dy) as usize * width + (x as i32 + dx) as usize) * 4;
        [pixels[index], pixels[index + 1], pixels[index + 2]]
    })
}

fn color_delta(a: [u8; 3], b: [u8; 3]) -> u8 {
    a[0].abs_diff(b[0])
        .max(a[1].abs_diff(b[1]))
        .max(a[2].abs_diff(b[2]))
}

impl Stitch {
    fn anchors(&self, frame: &[u8], reference: usize) -> Vec<Anchor> {
        // Use local features that actually changed at this screen position. A fixed
        // browser bar, sidebar or blank margin cannot vote for the scroll offset.
        let previous_frame = if self.last_frame.is_empty() {
            let stride = self.width * 4;
            &self.pixels[reference * stride..(reference + self.height) * stride]
        } else {
            &self.last_frame
        };
        let mut anchors = Vec::new();
        let step_x = (self.width / 35).max(5);
        let step_y = (self.height / 60).max(5);
        for top in (2..self.height - 2).step_by(step_y) {
            for left in (2..self.width - 2).step_by(step_x) {
                let mut best = None;
                let mut priority = 22;
                let bottom = (top + step_y).min(self.height - 2);
                let right = (left + step_x).min(self.width - 2);
                for y in (top..bottom).step_by(2) {
                    for x in (left..right).step_by(2) {
                        let patch = patch_at(frame, self.width, x, y);
                        let contrast = patch[1..]
                            .iter()
                            .map(|&value| color_delta(patch[0], value))
                            .max()
                            .unwrap_or(0);
                        if contrast <= priority {
                            continue;
                        }
                        let previous = patch_at(previous_frame, self.width, x, y);
                        let changes = patch
                            .iter()
                            .zip(previous)
                            .map(|(&now, old)| color_delta(now, old))
                            .max()
                            .unwrap_or(0);
                        if changes >= 18 {
                            priority = contrast;
                            best = Some(Anchor { x, y, patch });
                        }
                    }
                }
                anchors.extend(best);
            }
        }
        anchors
    }

    fn disagreement(
        &self,
        anchors: &[Anchor],
        offset: usize,
        total: usize,
        skip: usize,
    ) -> Option<f64> {
        let end = (total - offset).min(self.height).saturating_sub(2);
        let mut errors = 0_u64;
        let mut count = 0;
        for anchor in anchors.iter().step_by(skip) {
            if anchor.y >= end {
                continue;
            }
            let patch = patch_at(&self.pixels, self.width, anchor.x, offset + anchor.y);
            errors += anchor
                .patch
                .iter()
                .zip(patch)
                .map(|(&a, b)| u64::from(color_delta(a, b).min(72)))
                .sum::<u64>();
            count += 1;
        }
        (count >= (anchors.len() / (skip * 10)).max(5))
            .then(|| errors as f64 / (count * PATCH.len()) as f64)
    }

    fn remember(&mut self, offset: usize, frame: &[u8]) {
        self.position = Some(offset);
        self.last_position = offset;
        self.last_frame.clear();
        self.last_frame.extend_from_slice(frame);
    }

    fn append(&mut self, frame: &[u8]) -> Step {
        if self.pixels.is_empty() {
            self.pixels.extend_from_slice(frame);
            self.remember(0, frame);
            return Step::Added;
        }
        let stride = self.width * 4;
        let total = self.pixels.len() / stride;
        let tail = total - self.height;
        let overlap = (self.height / 5).max(24);
        let reference = self.last_position.min(tail);
        // Try the previous viewport first. This absorbs minor changes such as a blinking caret.
        if self.last_frame == frame {
            self.position = Some(reference);
            return Step::Unchanged;
        }
        if self
            .pixels
            .get(reference * stride..reference * stride + frame.len())
            == Some(frame)
        {
            self.remember(reference, frame);
            return Step::Unchanged;
        }
        let anchors = self.anchors(frame, reference);
        if anchors.len() < 8 {
            // Minor localized changes do not justify adding image rows.
            let changed = frame
                .chunks_exact(4)
                .zip(
                    self.pixels[reference * stride..(reference + self.height) * stride]
                        .chunks_exact(4),
                )
                .filter(|(a, b)| a[..3] != b[..3])
                .count();
            if changed <= (self.width * self.height / 1600).max(8) {
                self.position = Some(reference);
                return Step::Unchanged;
            }
            self.position = None;
            return Step::NoMatch;
        }
        let first = reference.saturating_sub(self.height * 2);
        let last = (reference + self.height * 2).min(total - overlap);
        let tail_first = tail.saturating_sub(self.height);
        let candidates = (first..=last)
            .chain((tail_first..=total - overlap).filter(|row| *row < first || *row > last));
        let skip = if anchors.len() >= 500 { 3 } else { 1 };
        let mut ranked: Vec<_> = candidates
            .filter_map(|offset| {
                self.disagreement(&anchors, offset, total, skip)
                    .map(|error| (offset, error))
            })
            .collect();
        ranked.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
        let mut finalists: Vec<_> = ranked
            .into_iter()
            .take(24)
            .filter_map(|(offset, _)| {
                self.disagreement(&anchors, offset, total, 1)
                    .map(|error| (offset, error))
            })
            .collect();
        finalists.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
        let Some(&(offset, score)) = finalists.first() else {
            self.position = None;
            return Step::NoMatch;
        };
        if score > 10.0
            || finalists.iter().skip(1).any(|&(other, error)| {
                other != offset && error < score + (0.45 + score * 0.15).min(1.5)
            })
        {
            self.position = None;
            return Step::NoMatch;
        }
        let end = offset + self.height;
        if end <= total {
            self.remember(offset, frame);
            return Step::Unchanged;
        }
        if end * self.width > MAX_PIXELS || end > self.max_height {
            self.position = None;
            return Step::Limit;
        }
        self.checkpoints.push(self.pixels.len());
        self.pixels
            .extend_from_slice(&frame[(total - offset) * stride..]);
        self.remember(offset, frame);
        Step::Added
    }

    fn trim(&mut self, leading: bool) -> bool {
        let Some(row) = self.position else {
            return false;
        };
        let stride = self.width * 4;
        if leading {
            self.pixels.drain(..row * stride);
            self.position = Some(0);
            self.last_position = 0;
        } else {
            self.pixels.truncate((row + self.height) * stride);
        }
        self.checkpoints.clear();
        true
    }

    fn undo(&mut self) -> bool {
        if let Some(length) = self.checkpoints.pop() {
            self.pixels.truncate(length);
            self.position = None;
            self.last_frame.clear();
            true
        } else {
            false
        }
    }
}

struct Panel {
    stitch: Stitch,
    status: &'static str,
    action: usize,
    tick: bool,
    paused: bool,
    scale: f64,
    indicator: bool,
    placement: RECT,
    source: RECT,
}

impl Panel {
    fn px(&self, dip: i32) -> i32 {
        (f64::from(dip) * self.scale).round() as i32
    }
}

const READY: &str = "在选区内慢慢滚动，绿框标记当前画面。";

pub(super) unsafe fn run(rect: NormRect) -> Result<Option<AnnotateOutcome>, String> {
    let config = crate::config::AppConfig::load();
    let source = rect.to_rect();
    let width = source.right - source.left;
    let height = source.bottom - source.top;
    if width < 48 || height < 72 || width as usize * height as usize > MAX_PIXELS {
        return Err("请选择至少 48 × 72 像素的滚动内容，或缩小过大的选区。".into());
    }
    let monitor = MonitorFromPoint(
        POINT {
            x: source.left,
            y: source.top,
        },
        MONITOR_DEFAULTTONEAREST,
    );
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(monitor, &mut info).as_bool()
        || source.right > info.rcMonitor.right
        || source.bottom > info.rcMonitor.bottom
    {
        return Err("纵向长截图请选择单个显示器内的区域。".into());
    }

    let mut targets = vec![(monitor, info.rcWork)];
    unsafe extern "system" fn add_monitor(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> windows::core::BOOL {
        let targets = &mut *(data.0 as *mut Vec<(HMONITOR, RECT)>);
        if targets.iter().all(|&(other, _)| other != monitor) {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                targets.push((monitor, info.rcWork));
            }
        }
        true.into()
    }
    let _ = EnumDisplayMonitors(
        None,
        None,
        Some(add_monitor),
        LPARAM(&mut targets as *mut _ as isize),
    );
    let mut panel = Panel {
        stitch: Stitch {
            width: width as usize,
            height: height as usize,
            pixels: Vec::new(),
            checkpoints: Vec::new(),
            position: None,
            last_position: 0,
            last_frame: Vec::new(),
            max_height: config.long_height as usize,
        },
        status: "正在读取选区…",
        action: 0,
        tick: false,
        paused: false,
        scale: 1.0,
        indicator: config.long_indicator,
        placement: RECT::default(),
        source,
    };
    // Prefer a full preview outside the source, then a compact strip. A layered
    // fallback can occupy a corner on a display that is completely selected.
    let mut placement = None;
    for compact in [false, true] {
        placement = targets.iter().find_map(|&(target, work)| {
            let scale = monitor_scale(target);
            place_panel(source, work, scale, compact, config.long_width as i32)
                .map(|r| (r, scale, compact))
        });
        if placement.is_some() {
            break;
        }
    }
    let overlap = placement.is_none();
    let (placement, scale, _) = placement.unwrap_or_else(|| {
        let scale = monitor_scale(monitor);
        let px = |dip| (f64::from(dip) * scale).round() as i32;
        let work = info.rcWork;
        let width = px((config.long_width as i32).min(160)).min(work.right - work.left);
        (
            RECT {
                left: work.right - width,
                top: work.top,
                right: work.right,
                bottom: (work.top + px(300)).min(work.bottom),
            },
            scale,
            true,
        )
    });
    panel.scale = scale;
    panel.placement = placement;
    let (x, y) = (placement.left, placement.top);
    let (w, h) = (placement.right - x, placement.bottom - y);
    let dc = GetDC(None);
    if dc.0.is_null() {
        return Err("无法读取桌面画面。".into());
    }
    let surface = Surface::new(dc, width, height);
    let _ = ReleaseDC(None, dc);
    let surface = surface.ok_or("无法创建长截图缓冲区。")?;
    let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
    let class = w!("Tacklume.LongCapture");
    let _ = RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance.into(),
        lpszClassName: class,
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        ..Default::default()
    });
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW
            | WS_EX_TOPMOST
            | if overlap {
                WS_EX_LAYERED
            } else {
                WINDOW_EX_STYLE(0)
            },
        class,
        w!("Tacklume 长截图"),
        WS_POPUP,
        x,
        y,
        w,
        h,
        None,
        None,
        Some(instance.into()),
        None,
    )
    .map_err(|e| e.to_string())?;
    if overlap {
        if let Err(error) = SetLayeredWindowAttributes(
            hwnd,
            windows::Win32::Foundation::COLORREF(0),
            255,
            LWA_ALPHA,
        ) {
            let _ = DestroyWindow(hwnd);
            return Err(format!("无法启用不遮挡长截图的预览浮层：{error}"));
        }
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
    }
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, &mut panel as *mut Panel as isize);
    let outline = selection_outline(source, info.rcMonitor, instance.into(), panel.px(2));
    resize_preview(hwnd, &panel);
    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    let timer = SetTimer(Some(hwnd), 1, 120, None);
    let result = if timer == 0 {
        Err("无法启动长截图采样。".into())
    } else {
        pump(hwnd, &mut panel, &surface, source, overlap)
    };
    let _ = KillTimer(Some(hwnd), 1);
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    let _ = DestroyWindow(hwnd);
    for line in outline {
        let _ = DestroyWindow(line);
    }
    result
}

unsafe fn monitor_scale(monitor: HMONITOR) -> f64 {
    let (mut dpi, mut vertical) = (96, 96);
    let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical);
    f64::from(dpi) / 96.0
}

fn place_panel(
    source: RECT,
    work: RECT,
    scale: f64,
    compact: bool,
    preview_width: i32,
) -> Option<RECT> {
    let px = |dip| (f64::from(dip) * scale).round() as i32;
    let gap = px(8);
    let (w, h) = (
        px(if compact { 120 } else { preview_width }),
        if compact {
            px(126)
        } else {
            (work.bottom - work.top - 2 * gap).min(px(565))
        },
    );
    if work.right - work.left < w || work.bottom - work.top < h {
        return None;
    }
    let y = source.top.clamp(work.top, work.bottom - h);
    let x = source.left.clamp(work.left, work.right - w);
    [
        (source.right + gap, y),
        (source.left - w - gap, y),
        (x, source.bottom + gap),
        (x, source.top - h - gap),
    ]
    .into_iter()
    .find(|&(x, y)| {
        x >= work.left
            && y >= work.top
            && x + w <= work.right
            && y + h <= work.bottom
            && (x >= source.right + gap
                || x + w <= source.left - gap
                || y >= source.bottom + gap
                || y + h <= source.top - gap)
    })
    .map(|(x, y)| RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    })
}

unsafe fn pump(
    hwnd: HWND,
    panel: &mut Panel,
    surface: &Surface,
    source: RECT,
    overlap: bool,
) -> Result<Option<AnnotateOutcome>, String> {
    let mut msg = MSG::default();
    let mut frame = vec![0; panel.stitch.width * panel.stitch.height * 4];
    let mut last_attempt = Instant::now();
    let mut misses = 0;
    let mut initialized = false;
    loop {
        let received = GetMessageW(&mut msg, None, 0, 0).0;
        if received <= 0 {
            if received == 0 {
                PostQuitMessage(msg.wParam.0 as i32);
            }
            return Ok(None);
        }
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
        if std::mem::take(&mut panel.tick) && !panel.paused {
            let previous = (
                panel.status,
                panel.stitch.pixels.len(),
                panel.stitch.position,
            );
            let dc = GetDC(None);
            // SRCCOPY omits layered windows if the compact preview overlaps the source.
            let raster = if overlap {
                SRCCOPY
            } else {
                SRCCOPY | CAPTUREBLT
            };
            let captured = !dc.0.is_null()
                && BitBlt(
                    surface.dc,
                    0,
                    0,
                    panel.stitch.width as i32,
                    panel.stitch.height as i32,
                    Some(dc),
                    source.left,
                    source.top,
                    raster,
                )
                .is_ok();
            let _ = GdiFlush();
            if !dc.0.is_null() {
                let _ = ReleaseDC(None, dc);
            }
            if !captured {
                panel.status = "暂时无法读取画面，已保留拼接结果。";
            } else {
                let current = std::slice::from_raw_parts(surface.pixels, frame.len() / 4);
                let changed = !initialized
                    || frame
                        .chunks_exact(4)
                        .zip(current)
                        .any(|(a, b)| a[..3] != b[..3]);
                let retry = misses > 0 && last_attempt.elapsed() >= Duration::from_millis(350);
                if changed || retry {
                    for (a, b) in frame.chunks_exact_mut(4).zip(current) {
                        a.copy_from_slice(&[b[0], b[1], b[2], 255]);
                    }
                    initialized = true;
                    last_attempt = Instant::now();
                    match panel.stitch.append(&frame) {
                        Step::Added | Step::Unchanged => {
                            misses = 0;
                            panel.status = READY;
                        }
                        Step::NoMatch => {
                            misses += 1;
                            if misses >= 2 {
                                panel.status = "暂未对齐，往回慢滚可自动接续。";
                            }
                        }
                        Step::Limit => {
                            panel.status = "达到长度上限，可裁剪或导出结果。";
                            panel.paused = true;
                        }
                    }
                }
            }
            if previous
                != (
                    panel.status,
                    panel.stitch.pixels.len(),
                    panel.stitch.position,
                )
            {
                resize_preview(hwnd, panel);
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        let mut action = std::mem::take(&mut panel.action);
        if action == 10 {
            action = preview_menu(
                hwnd,
                panel.status,
                panel.paused,
                panel.stitch.pixels.is_empty(),
            );
        }
        match action {
            1 => {
                if panel.stitch.undo() {
                    panel.paused = false;
                    misses = 0;
                    panel.status = "已撤掉上一段，请滚回预览末尾附近。";
                } else {
                    panel.status = "当前没有可撤掉的拼接段。";
                }
            }
            2 => {
                panel.stitch.pixels.clear();
                panel.stitch.checkpoints.clear();
                panel.stitch.position = None;
                panel.stitch.last_position = 0;
                panel.stitch.last_frame.clear();
                panel.paused = false;
                misses = 0;
                initialized = false;
                panel.status = "正在重新读取选区…";
            }
            3..=5 if !panel.stitch.pixels.is_empty() => {
                let image = OwnedImage::from_bgra(
                    panel.stitch.width as u32,
                    (panel.stitch.pixels.len() / (4 * panel.stitch.width)) as u32,
                    panel.stitch.pixels.clone(),
                    SourceType::CaptureCrop,
                )?;
                match action {
                    3 => match copy_image_for_window(hwnd, &image, default_clipboard_combo()) {
                        Ok(_) => {
                            return Ok(Some(AnnotateOutcome::Copied(POINT {
                                x: source.left,
                                y: source.top,
                            })))
                        }
                        Err(_) => panel.status = "复制失败，请重试。",
                    },
                    4 => match save_image_as(hwnd, &image) {
                        Ok(Some(path)) => return Ok(Some(AnnotateOutcome::Saved(path))),
                        Ok(None) => {}
                        Err(_) => panel.status = "保存失败，请重试。",
                    },
                    _ => {
                        return Ok(Some(AnnotateOutcome::Pinned {
                            x: source.left,
                            y: source.top,
                            image,
                        }))
                    }
                }
            }
            6 => return Ok(None),
            7 | 8 => {
                if panel.stitch.trim(action == 7) {
                    panel.status = "已裁剪，可继续滚动或导出。";
                    panel.paused = false;
                } else {
                    panel.status = "请将画面滚回已拼接的位置再裁剪。";
                }
            }
            9 => {
                panel.paused = !panel.paused;
                panel.status = if panel.paused {
                    "已暂停，已拼接的内容已保留。"
                } else {
                    READY
                };
            }
            _ => {}
        }
        if action != 0 {
            resize_preview(hwnd, panel);
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, key: WPARAM, param: LPARAM) -> LRESULT {
    let panel = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Panel;
    if !panel.is_null() {
        let panel = &mut *panel;
        match msg {
            WM_TIMER => panel.tick = true,
            WM_CLOSE => panel.action = 6,
            WM_KEYDOWN => {
                let ctrl = GetKeyState(i32::from(VK_CONTROL.0)) < 0;
                panel.action = match key.0 {
                    0x43 if ctrl => 3,
                    0x53 if ctrl => 4,
                    0x54 if ctrl => 5,
                    27 => 6,
                    0x4A => 7,
                    0x4B => 8,
                    0x4C => 9,
                    _ => panel.action,
                };
            }
            WM_CONTEXTMENU => {
                panel.action = 10;
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => paint(hwnd, panel),
            _ => return DefWindowProcW(hwnd, msg, key, param),
        }
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, key, param)
}

unsafe fn preview_menu(hwnd: HWND, status: &str, paused: bool, empty: bool) -> usize {
    let Ok(menu) = CreatePopupMenu() else {
        return 0;
    };
    if !status.is_empty() {
        let status: Vec<u16> = status.encode_utf16().chain(Some(0)).collect();
        let _ = AppendMenuW(
            menu,
            MF_STRING | MF_GRAYED,
            0,
            windows::core::PCWSTR(status.as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    }
    for (id, label) in [
        (3, w!("复制图像\tCtrl+C")),
        (4, w!("另存为…\tCtrl+S")),
        (5, w!("贴图\tCtrl+T")),
        (0, w!("")),
        (1, w!("撤回一段")),
        (2, w!("重新开始")),
        (7, w!("裁剪顶部\tJ")),
        (8, w!("裁剪底部\tK")),
        (
            9,
            if paused {
                w!("继续\tL")
            } else {
                w!("暂停\tL")
            },
        ),
        (0, w!("")),
        (6, w!("关闭\tEsc")),
    ] {
        if id == 0 {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        } else {
            let action_flags = if empty && matches!(id, 3..=5 | 7 | 8) {
                MF_GRAYED
            } else {
                MF_ENABLED
            };
            let _ = AppendMenuW(menu, MF_STRING | action_flags, id, label);
        }
    }
    let mut cursor = POINT::default();
    let _ = GetCursorPos(&mut cursor);
    let _ = SetForegroundWindow(hwnd);
    let action = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
        cursor.x,
        cursor.y,
        None,
        hwnd,
        None,
    );
    let _ = DestroyMenu(menu);
    action.0 as usize
}

fn preview_size(panel: &Panel) -> (i32, i32) {
    let max_width = panel.placement.right - panel.placement.left;
    let max_height = panel.placement.bottom - panel.placement.top;
    let edge = panel.px(2).max(1) * 2;
    let width = panel.stitch.width as f64;
    let height =
        (panel.stitch.pixels.len() / (panel.stitch.width * 4)).max(panel.stitch.height) as f64;
    let scale = (f64::from((max_width - edge).max(1)) / width)
        .min(f64::from((max_height - edge).max(1)) / height)
        .min(1.0);
    (
        ((width * scale).round() as i32 + edge).min(max_width),
        ((height * scale).round() as i32 + edge).min(max_height),
    )
}

unsafe fn resize_preview(hwnd: HWND, panel: &Panel) {
    let (width, height) = preview_size(panel);
    let p = panel.placement;
    let x = if p.right <= panel.source.left {
        p.right - width
    } else {
        p.left
    };
    let y = if p.bottom <= panel.source.top {
        p.bottom - height
    } else {
        p.top
    };
    let _ = SetWindowPos(
        hwnd,
        Some(HWND_TOPMOST),
        x,
        y,
        width,
        height,
        SWP_NOACTIVATE | SWP_NOOWNERZORDER,
    );
}

unsafe fn selection_outline(
    source: RECT,
    monitor: RECT,
    module: windows::Win32::Foundation::HINSTANCE,
    stroke: i32,
) -> Vec<HWND> {
    unsafe extern "system" fn stripe(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match msg {
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let brush = CreateSolidBrush(COLORREF(0xf68a3b));
                FillRect(dc, &ps.rcPaint, brush);
                let _ = DeleteObject(brush.into());
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
    let class = w!("Tacklume.LongCaptureOutline");
    let _ = RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(stripe),
        hInstance: module,
        lpszClassName: class,
        ..Default::default()
    });
    let stroke = stroke.max(1);
    [
        RECT {
            left: source.left - stroke,
            top: source.top - stroke,
            right: source.right + stroke,
            bottom: source.top,
        },
        RECT {
            left: source.left - stroke,
            top: source.bottom,
            right: source.right + stroke,
            bottom: source.bottom + stroke,
        },
        RECT {
            left: source.left - stroke,
            top: source.top,
            right: source.left,
            bottom: source.bottom,
        },
        RECT {
            left: source.right,
            top: source.top,
            right: source.right + stroke,
            bottom: source.bottom,
        },
    ]
    .into_iter()
    .filter_map(|rect| tacklume_capture::coordinate::intersect_rect(rect, monitor))
    .filter_map(|r| {
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            class,
            w!(""),
            WS_POPUP,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            None,
            None,
            Some(module),
            None,
        )
        .ok()?;
        if SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA).is_err() {
            let _ = DestroyWindow(hwnd);
            return None;
        }
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        Some(hwnd)
    })
    .collect()
}

unsafe fn paint(hwnd: HWND, panel: &Panel) {
    let mut ps = PAINTSTRUCT::default();
    let target = BeginPaint(hwnd, &mut ps);
    let mut bounds = RECT::default();
    let _ = GetClientRect(hwnd, &mut bounds);
    let buffer = Surface::new(target, bounds.right, bounds.bottom);
    let dc = buffer.as_ref().map_or(target, |surface| surface.dc);
    let edge = panel.px(2).max(1);
    let border = if panel.stitch.position.is_none() && !panel.stitch.pixels.is_empty() {
        0x45a1e6
    } else {
        0xf68a3b
    };
    let frame = CreateSolidBrush(COLORREF(border));
    FillRect(dc, &bounds, frame);
    let _ = DeleteObject(frame.into());
    let inner = RECT {
        left: edge,
        top: edge,
        right: bounds.right - edge,
        bottom: bounds.bottom - edge,
    };
    FillRect(dc, &inner, HBRUSH(GetStockObject(WHITE_BRUSH).0));
    if !panel.stitch.pixels.is_empty() {
        let width = panel.stitch.width as i32;
        let height = panel.stitch.pixels.len() as i32 / (width * 4);
        let w = (inner.right - inner.left).max(1);
        let h = (inner.bottom - inner.top).max(1);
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
        SetStretchBltMode(dc, HALFTONE);
        StretchDIBits(
            dc,
            edge,
            edge,
            w,
            h,
            0,
            0,
            width,
            height,
            Some(panel.stitch.pixels.as_ptr().cast()),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        if let Some(position) = panel.stitch.position.filter(|_| panel.indicator) {
            let y = edge + (position as i64 * i64::from(h) / i64::from(height)) as i32;
            let bottom = edge
                + ((position + panel.stitch.height) as i64 * i64::from(h) / i64::from(height))
                    as i32;
            let pen = CreatePen(PS_SOLID, panel.px(2).max(1), COLORREF(0x63cf79));
            let old_pen = SelectObject(dc, pen.into());
            let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
            let _ = Rectangle(
                dc,
                edge,
                y,
                (edge + w).min(bounds.right - edge),
                bottom.max(y + 1),
            );
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);
            let _ = DeleteObject(pen.into());
        }
    }
    if buffer.is_some() {
        let _ = BitBlt(
            target,
            0,
            0,
            bounds.right,
            bounds.bottom,
            Some(dc),
            0,
            0,
            SRCCOPY,
        );
    }
    let _ = EndPaint(hwnd, &ps);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn appends_only_new_rows_and_preserves_last_reliable_image() {
        let mut source = Vec::new();
        for y in 0..130 {
            for x in 0..64 {
                let value = ((x * 19 + y * 53 + x * y * 7) % 251) as u8;
                source.extend_from_slice(&[value, value, value, 255]);
            }
        }
        let mut stitch = Stitch {
            width: 64,
            height: 96,
            pixels: vec![],
            checkpoints: vec![],
            position: None,
            last_position: 0,
            last_frame: Vec::new(),
            max_height: OwnedImage::MAX_DIM as usize,
        };
        let first = &source[..96 * 256];
        let next = &source[34 * 256..];
        assert_eq!(stitch.append(first), Step::Added);
        assert_eq!(stitch.append(first), Step::Unchanged);
        assert_eq!(stitch.append(next), Step::Added);
        assert_eq!(stitch.pixels, source);
        assert_eq!(stitch.append(&vec![0; first.len()]), Step::NoMatch);
        assert_eq!(stitch.pixels, source);
        assert_eq!(stitch.position, None);
        assert_eq!(stitch.append(first), Step::Unchanged);
        assert_eq!(stitch.position, Some(0));
        assert_eq!(stitch.append(next), Step::Unchanged);
        assert_eq!(stitch.position, Some(34));
        assert!(stitch.undo());
        assert_eq!(stitch.pixels, first);
        assert!(!stitch.undo());
    }

    #[test]
    fn supports_wide_selections_and_compact_preview_placement() {
        let work = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1040,
        };
        let source = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 700,
        };
        assert!(place_panel(source, work, 1.5, false, 210).is_none());
        let preview = place_panel(source, work, 1.5, true, 210).unwrap();
        assert!(preview.top > source.bottom);
        assert!(preview.bottom <= work.bottom);
        assert!(place_panel(work, work, 1.5, true, 210).is_none());
    }

    #[test]
    fn trims_at_the_current_viewport_and_keeps_valid_pixels() {
        let rows: Vec<_> = (0..220)
            .flat_map(|y| {
                (0..64).flat_map(move |x| {
                    let value = ((x * 19 + y * 53 + x * y * 7) % 251) as u8;
                    [value, value, value, 255]
                })
            })
            .collect();
        let stride = 256;
        let height = 96;
        let viewport = |y: usize| &rows[y * stride..(y + height) * stride];
        let mut stitch = Stitch {
            width: 64,
            height,
            pixels: Vec::new(),
            checkpoints: Vec::new(),
            position: None,
            last_position: 0,
            last_frame: Vec::new(),
            max_height: OwnedImage::MAX_DIM as usize,
        };
        for y in [0, 40, 80, 120] {
            assert_eq!(stitch.append(viewport(y)), Step::Added);
        }
        assert_eq!(stitch.append(viewport(40)), Step::Unchanged);
        assert!(stitch.trim(true));
        assert_eq!(stitch.pixels, &rows[40 * stride..216 * stride]);
        assert_eq!(stitch.append(viewport(80)), Step::Unchanged);
        assert!(stitch.trim(false));
        assert_eq!(stitch.pixels, &rows[40 * stride..176 * stride]);
    }

    #[test]
    fn one_wheel_step_matches_sparse_body_between_fixed_browser_bars() {
        let (width, height, scroll) = (360, 280, 45);
        let browser = |offset: usize| {
            let mut image = Vec::with_capacity(width * height * 4);
            for y in 0..height {
                for x in 0..width {
                    let page_y = y + offset;
                    let line = page_y / 17;
                    let text_width = 24 + (line * line * 3 + line * 7) % 155;
                    let value: u8 = if y < 32 {
                        if (x + y) % 13 < 5 {
                            55
                        } else {
                            185
                        }
                    } else if x < 76 {
                        if (x * 5 + y * 7) % 21 < 6 {
                            80
                        } else {
                            225
                        }
                    } else if x > 349 && y > 45 + offset / 4 && y < 125 + offset / 4 {
                        120
                    } else if x >= 115
                        && x < 115 + text_width
                        && page_y % 17 < 4
                        && (x * 13 + page_y * (line + 3)) % 19 < 10
                    {
                        28
                    } else {
                        255
                    };
                    image.extend_from_slice(&[value, value, value, 255]);
                }
            }
            image
        };
        let mut stitch = Stitch {
            width,
            height,
            pixels: Vec::new(),
            checkpoints: Vec::new(),
            position: None,
            last_position: 0,
            last_frame: Vec::new(),
            max_height: OwnedImage::MAX_DIM as usize,
        };
        let first = browser(0);
        let second = browser(scroll);
        assert_eq!(stitch.append(&first), Step::Added);
        assert_eq!(stitch.append(&second), Step::Added);
        assert_eq!(stitch.position, Some(scroll));
        assert_eq!(stitch.pixels.len(), (height + scroll) * width * 4);
        assert_eq!(
            &stitch.pixels[height * width * 4..],
            &second[(height - scroll) * width * 4..]
        );
        assert_eq!(stitch.append(&browser(scroll * 2)), Step::Added);
        assert_eq!(stitch.position, Some(scroll * 2));
        assert_eq!(stitch.append(&first), Step::Unchanged);
        assert_eq!(stitch.position, Some(0));
    }
}
