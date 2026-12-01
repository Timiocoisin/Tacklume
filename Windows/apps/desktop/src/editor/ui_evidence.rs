use super::*;
use std::{cell::RefCell, path::PathBuf};
use tacklume_output::encode::encode_to_file;
use windows::Win32::System::StationsAndDesktops::*;

struct Frame {
    rect: RECT,
    width: i32,
    height: i32,
    pixels: Vec<u8>,
}

thread_local! {
    static LAYER: RefCell<Option<Frame>> = const { RefCell::new(None) };
    static NEXT_POPUP: RefCell<Option<(&'static str, Option<usize>)>> = const { RefCell::new(None) };
    static CAPTURE_DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

pub fn capture_dpi() -> Option<u32> {
    CAPTURE_DIR.with(|dir| dir.borrow().as_ref().map(|_| 144))
}

pub unsafe fn capture_layer(hwnd: HWND, width: i32, height: i32, bits: *const [u8; 4]) {
    if capture_dpi().is_none() {
        return;
    }
    let mut rect = RECT::default();
    GetWindowRect(hwnd, &mut rect).unwrap();
    let pixels = std::slice::from_raw_parts(bits, (width * height) as usize)
        .iter()
        .flat_map(|&[b, g, r, a]| {
            let background = |value: u8| value.saturating_add(255 - a);
            [background(b), background(g), background(r), 255]
        })
        .collect();
    LAYER.with(|layer| {
        *layer.borrow_mut() = Some(Frame {
            rect,
            width,
            height,
            pixels,
        })
    });
}

pub unsafe fn capture_popup(hwnd: HWND) -> Option<Option<usize>> {
    let (name, choice) = NEXT_POPUP.with(|slot| slot.borrow_mut().take())?;
    let frame = print_window(hwnd);
    save(&frame, name);
    Some(choice)
}

/// Capture a real layered modal window (dialog / menu) and let its loop finish.
pub unsafe fn capture_modal(hwnd: HWND, name: &'static str) -> bool {
    if capture_dpi().is_none() {
        return false;
    }
    // The first paint may already have happened during ShowWindow; prefer that
    // submitted layer rather than forcing (and then clearing) a second paint.
    let mut bounds = RECT::default();
    let _ = GetWindowRect(hwnd, &mut bounds);
    let frame = LAYER
        .with(|layer| layer.borrow_mut().take())
        .filter(|frame| frame.rect == bounds)
        .or_else(|| {
            let _ = InvalidateRect(Some(hwnd), None, false);
            Some(print_window(hwnd))
        });
    if let Some(frame) = frame {
        save(&frame, name);
    }
    true
}

unsafe fn print_window(hwnd: HWND) -> Frame {
    LAYER.with(|layer| layer.borrow_mut().take());
    // Force a fresh paint so layered windows submit their current layer; a valid
    // window would otherwise skip WM_PAINT and leave the capture empty.
    let _ = InvalidateRect(Some(hwnd), None, false);
    let _ = UpdateWindow(hwnd);
    let submitted = LAYER.with(|layer| layer.borrow_mut().take());
    let mut rect = RECT::default();
    GetWindowRect(hwnd, &mut rect).unwrap();
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    let dc = CreateCompatibleDC(None);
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
    let mut raw = std::ptr::null_mut();
    let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut raw, None, 0).unwrap();
    let old = SelectObject(dc, bitmap.into());
    let local = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    let _ = FillRect(dc, &local, HBRUSH(GetStockObject(WHITE_BRUSH).0));
    if let Some(frame) = submitted.filter(|f| f.rect == rect) {
        let _ = GdiFlush();
        std::ptr::copy_nonoverlapping(frame.pixels.as_ptr(), raw.cast(), frame.pixels.len());
    } else {
        SendMessageW(
            hwnd,
            WM_PRINTCLIENT,
            Some(WPARAM(dc.0 as usize)),
            Some(LPARAM(PRF_CLIENT as isize)),
        );
    }
    // The native EDIT child is drawn into the same capture DC by WM_PRINT.
    let edit = GetWindow(hwnd, GW_CHILD).ok().or_else(|| {
        let popup = GetWindow(hwnd, GW_ENABLEDPOPUP).ok()?;
        let mut class = [0u16; 16];
        let length = GetClassNameW(popup, &mut class) as usize;
        (popup != hwnd && String::from_utf16_lossy(&class[..length]) == "Edit").then_some(popup)
    });
    if let Some(child) = edit {
        let mut bounds = RECT::default();
        if GetWindowRect(child, &mut bounds).is_ok() {
            let _ = SetViewportOrgEx(dc, bounds.left - rect.left, bounds.top - rect.top, None);
            SendMessageW(
                child,
                WM_PRINT,
                Some(WPARAM(dc.0 as usize)),
                Some(LPARAM(PRF_CLIENT as isize)),
            );
        }
    }
    let _ = GdiFlush();
    let mut pixels =
        std::slice::from_raw_parts(raw.cast::<u8>(), (width * height * 4) as usize).to_vec();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel[3] = 255;
    }
    SelectObject(dc, old);
    let _ = DeleteObject(bitmap.into());
    let _ = DeleteDC(dc);
    Frame {
        rect,
        width,
        height,
        pixels,
    }
}

fn save(frame: &Frame, name: &str) {
    assert!(
        frame.pixels.chunks_exact(4).any(|p| p[..3]
            .iter()
            .filter(|&&channel| channel < 130)
            .count()
            >= 2),
        "{name} missing ink"
    );
    let out = CAPTURE_DIR.with(|dir| dir.borrow().as_ref().unwrap().join(format!("{name}.png")));
    let image = OwnedImage::from_bgra(
        frame.width as u32,
        frame.height as u32,
        frame.pixels.clone(),
        SourceType::AnnotatedComposite,
    )
    .unwrap();
    encode_to_file(&image, &out, &EncodeOptions::default()).unwrap();
}

fn stack(top: Frame, bottom: Frame) -> Frame {
    let rect = RECT {
        left: top.rect.left.min(bottom.rect.left),
        top: top.rect.top,
        right: top.rect.right.max(bottom.rect.right),
        bottom: bottom.rect.bottom,
    };
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    let mut pixels = vec![255; (width * height * 4) as usize];
    for frame in [&top, &bottom] {
        for row in 0..frame.height as usize {
            let x = (frame.rect.left - rect.left) as usize;
            let y = (frame.rect.top - rect.top) as usize + row;
            let dest = (y * width as usize + x) * 4;
            let source = row * frame.width as usize * 4;
            let len = frame.width as usize * 4;
            pixels[dest..dest + len].copy_from_slice(&frame.pixels[source..source + len]);
        }
    }
    Frame {
        rect,
        width,
        height,
        pixels,
    }
}

/// Render one card/menu/dialog offscreen on a neutral desktop tint.
unsafe fn capture_component(name: &str, width: i32, height: i32, paint: impl FnOnce(HDC)) {
    let screen = GetDC(None);
    let Some(surface) = crate::editor::soft_layer::Surface::new(screen, width, height) else {
        return;
    };
    let _ = ReleaseDC(None, screen);
    let background = CreateSolidBrush(COLORREF(crate::editor::theme::rgb(228, 234, 242)));
    let _ = FillRect(
        surface.dc,
        &RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        },
        background,
    );
    let _ = DeleteObject(background.into());
    paint(surface.dc);
    let _ = GdiFlush();
    let pixels = std::slice::from_raw_parts(surface.pixels, (width * height) as usize)
        .iter()
        .flat_map(|&[b, g, r, _]| [b, g, r, 255])
        .collect();
    save(
        &Frame {
            rect: RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            },
            width,
            height,
            pixels,
        },
        name,
    );
}

unsafe fn capture_design_language(output: &std::path::Path) {
    use crate::editor::chrome::{self, Card};
    use crate::editor::popup_menu::{self, Entry};
    let dpi = 144u32;
    let scale_dip = |value: i32| (value * dpi as i32 + 48) / 96;
    let margin: i32 = 24;
    let card = Card::ask(
        "替换文件",
        "文件已存在，是否替换？\nD:\\Pictures\\Tacklume_20261201_0001.png",
        "替换",
    );
    let width = scale_dip(372 + 2 * margin);
    let height = scale_dip(196) + margin;
    capture_component("50-confirm-dialog", width, height, |dc| {
        let _ = SetViewportOrgEx(dc, margin, margin / 2, None);
        chrome::render(dc, dpi, card, None);
    });
    let danger = Card::danger(
        "关闭全部贴图",
        "所有桌面贴图都会关闭，之后可以从剪贴板重新贴图。",
        "全部关闭",
    );
    capture_component("51-confirm-danger", width, height, |dc| {
        let _ = SetViewportOrgEx(dc, margin, margin / 2, None);
        chrome::render(dc, dpi, danger, Some(1));
    });
    let entries = [
        Entry::new(1, "截图"),
        Entry::new(2, "剪贴板贴图"),
        Entry::new(3, "长截图"),
        Entry::new(6, "设置").after_rule(),
        Entry::new(4, "隐藏悬浮球").hint("Esc").after_rule(),
    ];
    let menu_width = scale_dip(200 + 2 * margin);
    let menu_height = scale_dip(185) + margin;
    capture_component("52-context-menu", menu_width, menu_height, |dc| {
        let _ = SetViewportOrgEx(dc, margin, margin / 2, None);
        popup_menu::render(dc, dpi, &entries, Some(0));
    });
    let shape = [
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
    let shape_height = scale_dip(10 * 32 + 3 * 9 + 2 * 6) + margin;
    capture_component("55-shape-menu", menu_width, shape_height, |dc| {
        let _ = SetViewportOrgEx(dc, margin, margin / 2, None);
        popup_menu::render(dc, dpi, &shape, Some(1));
    });
    let _ = output;
}

#[test]
fn geometry_ui_capture_on_private_desktop() {    let Some(output) = std::env::var_os("TACKLUME_UI_EVIDENCE") else {
        return;
    };
    let output = PathBuf::from(output);
    std::fs::create_dir_all(&output).unwrap();
    let desktop_handle = std::thread::spawn(move || unsafe {
        let name =
            crate::platform::tray::to_wide(&format!("TacklumeEvidence-{}", std::process::id()));
        let desktop = CreateDesktopW(
            PCWSTR(name.as_ptr()),
            PCWSTR::null(),
            None,
            DESKTOP_CONTROL_FLAGS(0),
            DESKTOP_CREATEWINDOW.0 | DESKTOP_READOBJECTS.0 | DESKTOP_WRITEOBJECTS.0,
            None,
        )
        .unwrap();
        SetThreadDesktop(desktop).unwrap();
        CAPTURE_DIR.with(|dir| *dir.borrow_mut() = Some(output.clone()));
        {
            let mut session = Box::new(Session::new());
            session.attrs = AttrStore::default();
            session.dpi = 144;
            session.tool = Some(Tool::Rect);
            session.geometry_tool = Tool::Rect;
            session.create_windows().unwrap();
            let screen = RECT {
                left: 0,
                top: 0,
                right: 1500,
                bottom: 1000,
            };
            let selection = NormRect::from_points(40, 20, 1360, 250);
            session.layout = toolbar_layout::layout(selection, screen, session.dpi, true);
            let main = session.layout.window;
            SetWindowPos(
                session.toolbar,
                Some(HWND_TOPMOST),
                main.left,
                main.top,
                main.right - main.left,
                main.bottom - main.top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .unwrap();

            let render = |s: &mut Session, tool| {
                if is_geometry(tool) {
                    s.geometry_tool = tool;
                }
                s.tool = Some(tool);
                s.props
                    .reposition(s.tool, main.left, main, screen, s.dpi, &s.attrs)
                    .unwrap();
                let _ = UpdateWindow(s.props.hwnd);
                LAYER.with(|layer| {
                    layer
                        .borrow_mut()
                        .take()
                        .expect("native property window did not paint")
                })
            };
            let rect = render(&mut session, Tool::Rect);
            save(&rect, "01-rectangle-toolbar");
            let _ = InvalidateRect(Some(session.toolbar), None, false);
            let toolbar = print_window(session.toolbar);
            let edge = (((toolbar.height / 2) * toolbar.width + toolbar.width - 1) * 4) as usize;
            let panel = crate::editor::theme::ToolbarTheme::PANEL.to_le_bytes();
            assert_eq!(
                &toolbar.pixels[edge..edge + 3],
                &[panel[2], panel[1], panel[0]]
            );
            save(&stack(toolbar, rect), "10-toolbars");
            let solid = render(&mut session, Tool::SolidBlock);
            save(&solid, "53-solid-block-toolbar");
            // One row per tool so the nine secondary bars can be compared side by side.
            for (index, tool) in [
                Tool::Rect,
                Tool::Ellipse,
                Tool::Line,
                Tool::Arrow,
                Tool::Pen,
                Tool::Highlighter,
                Tool::Text,
                Tool::Mosaic,
                Tool::SolidBlock,
                Tool::Eraser,
                Tool::Serial,
            ]
            .into_iter()
            .enumerate()
            {
                let bar = render(&mut session, tool);
                save(&bar, &format!("60-bar-{index:02}"));
            }
            if let Ok(tip) = ToolbarTooltip::new(session.toolbar) {
                tip.show_text(
                    "矩形 (Tab 切换形状)",
                    POINT { x: 620, y: 240 },
                    session.dpi,
                );
                save(&print_window(tip.hwnd()), "54-tooltip");
                tip.hide();
            }
            let props = render(&mut session, Tool::Serial);
            invalidate(session.toolbar);
            save(
                &stack(print_window(session.toolbar), props),
                "40-serial-toolbars",
            );
            let (_, cell) = session
                .props
                .layout
                .items
                .iter()
                .find(|(kind, _)| *kind == PropKind::SerialNumber)
                .copied()
                .unwrap();
            session.open_anchored_property(PanelKind::SerialNumber, cell);
            let number_panel = session.property_panel.as_ref().unwrap().hwnd;
            save(&print_window(number_panel), "41-serial-number-panel");
            session.close_property(false);
            let (width, height) = (420, 130);
            let mut serial_doc = AnnotationDocument::new(
                width,
                height,
                [250, 248, 244, 255].repeat((width * height) as usize),
            );
            for (index, mode) in [
                tacklume_annotations::doc::GeometryPaint::Fill,
                tacklume_annotations::doc::GeometryPaint::Stroke,
                tacklume_annotations::doc::GeometryPaint::StrokeAndFill,
            ]
            .into_iter()
            .enumerate()
            {
                session.attrs.serial.serial_number = 1 + index as u32;
                session.attrs.serial.geometry.paint = mode;
                session.attrs.serial.color = PRESET_COLORS[index * 2];
                session.attrs.serial.stroke_width = 40.0;
                let mut draft = Draft::new(
                    Tool::Serial,
                    POINT {
                        x: 48 + index as i32 * 115,
                        y: 42,
                    },
                );
                if index == 2 {
                    draft.update(POINT { x: 390, y: 104 }, false, false);
                }
                History::new().add(&mut serial_doc, draft.object(&session.attrs).unwrap());
            }
            let renderer = AnnotationRenderer::new().unwrap();
            let mut pixels = Vec::new();
            renderer.compose(&serial_doc, &mut pixels).unwrap();
            let tip = (73 * width as usize + 334) * 4;
            assert_ne!(&pixels[tip..tip + 3], &[250, 248, 244]);
            save(
                &Frame {
                    rect: RECT {
                        left: 0,
                        top: 0,
                        right: width as i32,
                        bottom: height as i32,
                    },
                    width: width as i32,
                    height: height as i32,
                    pixels,
                },
                "42-serial-output",
            );
            session.attrs.serial = AttrStore::default().serial;
            let ellipse = render(&mut session, Tool::Ellipse);
            save(&ellipse, "02-ellipse-toolbar");

            for (name, tool, kind) in [
                ("03-fill-mode", Tool::Rect, PanelKind::Paint),
                ("04-line-style", Tool::Rect, PanelKind::Dash),
                ("05-line-width", Tool::Rect, PanelKind::Width),
                ("07-color", Tool::Rect, PanelKind::Color),
                ("08-opacity", Tool::Rect, PanelKind::Opacity),
                ("09-more", Tool::Rect, PanelKind::More),
            ] {
                session.tool = Some(tool);
                let anchor = RECT {
                    left: 80,
                    top: 240,
                    right: 150,
                    bottom: 278,
                };

                session.open_property(kind, anchor).unwrap();

                save(
                    &print_window(session.property_panel.as_ref().unwrap().hwnd),
                    name,
                );
                session.close_property(true);
            }
            save(&render(&mut session, Tool::Line), "12-line-toolbar");
            let (_, cell) = session
                .props
                .layout
                .items
                .iter()
                .find(|(kind, _)| *kind == PropKind::CustomColor)
                .copied()
                .unwrap();
            let pos = ((cell.left + cell.right) / 2) | (((cell.top + cell.bottom) / 2) << 16);
            for msg in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
                SendMessageW(session.props.hwnd, msg, None, Some(LPARAM(pos as isize)));
            }
            let panel = session
                .property_panel
                .as_ref()
                .expect("line must open the shared panel");
            let hwnd = panel.hwnd;
            assert_eq!(panel.kind, PanelKind::Color);
            save(&print_window(hwnd), "11-line-color");
            let before = session.attrs.line.color;
            let click = |x, y| {
                let pos = toolbar_layout::scale(x, 144) | (toolbar_layout::scale(y, 144) << 16);
                SendMessageW(hwnd, WM_LBUTTONUP, None, Some(LPARAM(pos as isize)));
            };
            click(58, 247);
            session.poll_property();
            assert_ne!(session.attrs.line.color, before);
            assert!(session.property_key(WPARAM(VK_ESCAPE.0 as usize)));
            assert_eq!(session.attrs.line.color, before);

            for msg in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
                SendMessageW(session.props.hwnd, msg, None, Some(LPARAM(pos as isize)));
            }
            let hwnd = session.property_panel.as_ref().unwrap().hwnd;
            let sample = toolbar_layout::scale(248, 144) | (toolbar_layout::scale(247, 144) << 16);
            SendMessageW(hwnd, WM_LBUTTONUP, None, Some(LPARAM(sample as isize)));
            session.poll_property();
            assert!(session.sampling_geometry_color);
            session.attrs.line.color[3] = 113;
            session.doc = Some(AnnotationDocument::new(2, 2, [30, 90, 150, 255].repeat(4)));
            SendMessageW(session.canvas, WM_LBUTTONDOWN, None, Some(LPARAM(0)));
            assert_eq!(session.attrs.line.color, [30, 90, 150, 113]);
            assert!(session.draft.is_none());
            session.doc = None;
            session.tool = Some(Tool::Ellipse);
            let arrow = render(&mut session, Tool::Arrow);
            save(&arrow, "13-arrow-toolbar");
            for (property, panel_kind, name) in [
                (PropKind::GeoDash, PanelKind::Dash, "14-arrow-styles"),
                (PropKind::ArrowHead, PanelKind::ArrowHead, "16-arrow-heads"),
                (PropKind::CustomColor, PanelKind::Color, "15-arrow-color"),
            ] {
                let (_, cell) = session
                    .props
                    .layout
                    .items
                    .iter()
                    .find(|(kind, _)| *kind == property)
                    .copied()
                    .unwrap();
                let pos = ((cell.left + cell.right) / 2) | (((cell.top + cell.bottom) / 2) << 16);
                for msg in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
                    SendMessageW(session.props.hwnd, msg, None, Some(LPARAM(pos as isize)));
                }
                let panel = session
                    .property_panel
                    .as_ref()
                    .expect("arrow must open the shared panel");
                assert_eq!(panel.kind, panel_kind);
                let hwnd = panel.hwnd;
                save(&print_window(hwnd), name);
                if panel_kind == PanelKind::ArrowHead {
                    let pos =
                        toolbar_layout::scale(205, 144) | (toolbar_layout::scale(80, 144) << 16);
                    SendMessageW(hwnd, WM_LBUTTONUP, None, Some(LPARAM(pos as isize)));
                    session.poll_property();
                    assert!(session.property_panel.is_none());
                    let mut draft = Draft::new(Tool::Arrow, POINT { x: 12, y: 20 });
                    draft.update(POINT { x: 110, y: 20 }, false, false);
                    assert_eq!(
                        draft.object(&session.attrs).unwrap().arrow_head,
                        tacklume_annotations::doc::ArrowHead::Solid
                    );
                    assert!(draft.object(&session.attrs).unwrap().arrow_double);
                }
                session.close_property(true);
            }
            for (tool, button, toolbar_name, panel_name) in [
                (
                    Tool::Pen,
                    PropKind::GeoDash,
                    "17-pencil-toolbar",
                    "18-pencil-line-style",
                ),
                (
                    Tool::Highlighter,
                    PropKind::HighlightMode,
                    "19-highlighter-toolbar",
                    "20-highlighter-modes",
                ),
            ] {
                save(&render(&mut session, tool), toolbar_name);
                let (_, cell) = session
                    .props
                    .layout
                    .items
                    .iter()
                    .find(|(kind, _)| *kind == button)
                    .copied()
                    .unwrap();
                let pos = ((cell.left + cell.right) / 2) | (((cell.top + cell.bottom) / 2) << 16);
                for msg in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
                    SendMessageW(session.props.hwnd, msg, None, Some(LPARAM(pos as isize)));
                }
                let hwnd = session
                    .property_panel
                    .as_ref()
                    .expect("brush properties must open")
                    .hwnd;
                save(&print_window(hwnd), panel_name);
                if tool == Tool::Highlighter {
                    let pos =
                        toolbar_layout::scale(117, 144) | (toolbar_layout::scale(34, 144) << 16);
                    SendMessageW(hwnd, WM_LBUTTONUP, None, Some(LPARAM(pos as isize)));
                    session.poll_property();
                    assert_eq!(
                        session.attrs.highlighter.highlighter_shape,
                        HighlighterShape::Rectangle
                    );
                }
                session.close_property(true);
            }
            save(&render(&mut session, Tool::Text), "21-text-toolbar");
            let original_text_style = session.attrs.text.clone();
            session.attrs.text.font_weight = 700;
            session.attrs.text.text_italic = true;
            session.attrs.text.text_outline = true;
            session.attrs.text.text_background = true;
            invalidate(session.props.hwnd);
            save(
                &render(&mut session, Tool::Text),
                "26-text-effects-selected",
            );
            session.attrs.text = original_text_style;
            let anchor = RECT {
                left: 80,
                top: 240,
                right: 150,
                bottom: 278,
            };
            for (kind, name) in [
                (PanelKind::TextFont, "22-text-fonts"),
                (PanelKind::TextSize, "23-text-size"),
                (PanelKind::Color, "24-text-color"),
            ] {
                session.open_property(kind, anchor).unwrap();
                let panel = session.property_panel.as_ref().unwrap();
                save(&print_window(panel.hwnd), name);
                if kind == PanelKind::TextFont {
                    let (track, thumb, _) =
                        panel.font_scrollbar().expect("scrollable system fonts");
                    let x = (thumb.left + thumb.right) / 2;
                    let hwnd = panel.hwnd;
                    let edit = panel.edit;
                    let scroll = |message, y: i32| {
                        let pos = x as u16 as usize | ((y as u16 as usize) << 16);
                        SendMessageW(hwnd, message, None, Some(LPARAM(pos as isize)));
                    };
                    scroll(WM_LBUTTONDOWN, thumb.top + 2);
                    scroll(WM_MOUSEMOVE, track.bottom + 5);
                    scroll(WM_LBUTTONUP, track.bottom + 5);
                    let (_, bottom, _) = session
                        .property_panel
                        .as_ref()
                        .unwrap()
                        .font_scrollbar()
                        .unwrap();
                    assert_eq!(bottom.bottom, track.bottom);
                    save(&print_window(hwnd), "28-font-scroll-bottom");
                    scroll(WM_LBUTTONDOWN, bottom.top + 2);
                    scroll(WM_MOUSEMOVE, track.top - 5);
                    scroll(WM_LBUTTONUP, track.top - 5);
                    assert_eq!(
                        session
                            .property_panel
                            .as_ref()
                            .unwrap()
                            .font_scrollbar()
                            .unwrap()
                            .1
                            .top,
                        track.top
                    );
                    let catalog = super::super::system_fonts::installed_families().unwrap();
                    assert!(catalog.len() > 4);
                    let family = catalog
                        .iter()
                        .find(|font| font.name == "Arial")
                        .unwrap_or(&catalog[0]);
                    let query = crate::platform::tray::to_wide(&family.name);
                    SetWindowTextW(edit, PCWSTR(query.as_ptr())).unwrap();
                    save(&print_window(hwnd), "27-font-search");
                    assert!(session.property_key(WPARAM(VK_RETURN.0 as usize)));
                    assert_eq!(session.attrs.text.font_family, family.name);
                    assert!(session.property_panel.is_none());
                }
                session.close_property(true);
            }
            let width = 500;
            let height = 220;
            session.selection = Some(NormRect::from_points(20, 20, 20 + width, 20 + height));
            SetWindowPos(
                session.canvas,
                Some(HWND_TOPMOST),
                20,
                20,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .unwrap();
            session.doc = Some(AnnotationDocument::new(
                width as u32,
                height as u32,
                [245, 245, 245, 255].repeat((width * height) as usize),
            ));
            session.attrs.text.text_background = true;
            session.attrs.text.text_outline = true;
            session.attrs.text.text_italic = true;
            session.attrs.text.font_weight = 700;
            session.attrs.text.font_size = 28.0;
            session.attrs.text.color = [248, 250, 255, 255];
            let ptr = &mut *session as *mut Session;
            start_text(ptr, POINT { x: 35, y: 45 }).unwrap();
            let caption = crate::platform::tray::to_wide("文本标注  Tacklume\r\n第二行");
            SetWindowTextW(
                session.edit.as_ref().unwrap().hwnd,
                PCWSTR(caption.as_ptr()),
            )
            .unwrap();
            session.end_text(true).unwrap();
            let object = session.doc.as_ref().unwrap().annotations.first().unwrap();
            let id = object.annotation_id;
            let before = object.text.as_ref().unwrap();
            assert!(before.italic && before.outline && before.background.is_some());
            assert!(before.text.contains("第二行"));
            let point = POINT {
                x: before.text_bounds.x0 as i32 + 3,
                y: before.text_bounds.y0 as i32 + 3,
            };
            save(&print_window(session.canvas), "25-text-style");
            start_text(ptr, point).unwrap();
            assert_eq!(
                session
                    .edit
                    .as_ref()
                    .unwrap()
                    .original
                    .as_ref()
                    .unwrap()
                    .annotation_id,
                id
            );
            SetWindowTextW(session.edit.as_ref().unwrap().hwnd, w!("修改后的文本")).unwrap();
            session.end_text(true).unwrap();
            let doc = session.doc.as_mut().unwrap();
            assert_eq!(doc.annotations.len(), 1);
            assert_eq!(doc.annotations[0].annotation_id, id);
            assert_eq!(
                doc.annotations[0].text.as_ref().unwrap().text,
                "修改后的文本"
            );
            session.history.undo(doc).unwrap();
            assert!(doc.annotations[0]
                .text
                .as_ref()
                .unwrap()
                .text
                .contains("第二行"));
            session.history = History::new();
            session.doc = None;
            session.rendered_revision = None;
            let click = |hwnd, message, x: i32, y: i32| {
                let pos = x as u16 as usize | ((y as u16 as usize) << 16);
                SendMessageW(hwnd, message, None, Some(LPARAM(pos as isize)));
            };
            let property = |s: &Session, kind| {
                s.props
                    .layout
                    .items
                    .iter()
                    .find(|(item, _)| *item == kind)
                    .unwrap()
                    .1
            };
            let control = |s: &mut Session, kind| {
                let r = property(s, kind);
                for message in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
                    click(
                        s.props.hwnd,
                        message,
                        (r.left + r.right) / 2,
                        (r.top + r.bottom) / 2,
                    );
                }
            };
            save(&render(&mut session, Tool::Mosaic), "29-mosaic-rectangle");
            let mut source = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height {
                for x in 0..width {
                    let ink = if (x / 6 + y / 8) % 2 == 0 { 48 } else { 222 };
                    source.extend_from_slice(&[ink, ink, ink, 255]);
                }
            }
            session.doc = Some(AnnotationDocument::new(
                width as u32,
                height as u32,
                source.clone(),
            ));
            session.rebuild_preview().unwrap();
            let canvas = session.canvas;
            click(canvas, WM_LBUTTONDOWN, 35, 30);
            click(canvas, WM_MOUSEMOVE, 155, 85);
            click(canvas, WM_LBUTTONUP, 155, 85);
            let initial = session.selected_mosaic().unwrap().geometry.clone();
            let mut count = session.history.undo_len();
            click(canvas, WM_LBUTTONDOWN, 90, 50);
            click(canvas, WM_MOUSEMOVE, 130, 64);
            click(canvas, WM_LBUTTONUP, 130, 64);
            assert_eq!(session.history.undo_len(), count + 1);
            assert_eq!(
                session.selected_mosaic().unwrap().geometry.x0,
                initial.x0 + 40.0
            );
            let previous = session.selected_mosaic().unwrap().geometry.clone();
            let index = |x, y| (y * width as usize + x) * 4;
            assert_eq!(session.preview[index(45, 45)], source[index(45, 45)]);
            count = session.history.undo_len();
            click(
                canvas,
                WM_LBUTTONDOWN,
                previous.x1 as i32,
                previous.y1 as i32,
            );
            click(
                canvas,
                WM_MOUSEMOVE,
                previous.x1 as i32 + 30,
                previous.y1 as i32 + 16,
            );
            click(
                canvas,
                WM_LBUTTONUP,
                previous.x1 as i32 + 30,
                previous.y1 as i32 + 16,
            );
            assert_eq!(session.history.undo_len(), count + 1);
            assert!(session.selected_mosaic().unwrap().geometry.x1 > previous.x1);
            let cell = property(&session, PropKind::MosaicStrength);
            count = session.history.undo_len();
            click(
                session.props.hwnd,
                WM_LBUTTONDOWN,
                cell.left + 25,
                cell.top + 8,
            );
            click(
                session.props.hwnd,
                WM_MOUSEMOVE,
                cell.right - 9,
                cell.top + 8,
            );
            click(
                session.props.hwnd,
                WM_LBUTTONUP,
                cell.right - 9,
                cell.top + 8,
            );
            assert_eq!(session.history.undo_len(), count + 1);
            let pixel_strength = session.attrs.mosaic.mosaic_block;
            assert!(pixel_strength > 12);
            for (position, effect) in [(115, MosaicEffect::Blur), (35, MosaicEffect::Pixelate)] {
                control(&mut session, PropKind::MosaicEffect);
                let panel = session.property_panel.as_ref().unwrap().hwnd;
                if effect == MosaicEffect::Blur {
                    save(&print_window(panel), "30-mosaic-effects");
                }
                click(
                    panel,
                    WM_LBUTTONUP,
                    toolbar_layout::scale(position, 144),
                    toolbar_layout::scale(26, 144),
                );
                session.poll_property();
                assert_eq!(
                    session
                        .selected_mosaic()
                        .unwrap()
                        .mosaic
                        .as_ref()
                        .unwrap()
                        .effect,
                    effect
                );
                if effect == MosaicEffect::Blur {
                    assert_eq!(session.attrs.mosaic.mosaic_blur, 8);
                }
                if effect == MosaicEffect::Pixelate {
                    assert_eq!(session.attrs.mosaic.mosaic_block, pixel_strength);
                }
            }
            assert_ne!(
                &session.preview[index(95, 57)..index(95, 57) + 4],
                &source[index(95, 57)..index(95, 57) + 4]
            );
            control(&mut session, PropKind::MosaicBrush);
            save(&render(&mut session, Tool::Mosaic), "31-mosaic-brush");
            let count = session.history.undo_len();
            click(canvas, WM_LBUTTONDOWN, 20, 170);
            click(canvas, WM_LBUTTONUP, 20, 170);
            assert_eq!(session.history.undo_len(), count);
            click(canvas, WM_LBUTTONDOWN, 20, 170);
            click(canvas, WM_MOUSEMOVE, 250, 170);
            click(canvas, WM_LBUTTONUP, 250, 170);
            assert_eq!(session.history.undo_len(), count + 1);
            for x in 20..250 {
                assert_ne!(session.preview[index(x, 170)], source[index(x, 170)]);
            }
            save(&print_window(canvas), "32-mosaic-result");
            let mut output_pixels = Vec::new();
            let doc = session.doc.as_mut().unwrap();
            session
                .renderer
                .as_ref()
                .unwrap()
                .compose(doc, &mut output_pixels)
                .unwrap();
            assert_eq!(session.preview, output_pixels);
            session.history.undo(doc).unwrap();
            assert_eq!(doc.annotations.len(), 1);
            session.history = History::new();
            session.doc = Some(AnnotationDocument::new(
                width as u32,
                height as u32,
                [247, 247, 247, 255].repeat((width * height) as usize),
            ));
            let mut line = AnnotationObject::new_shape(
                Tool::Line,
                Geometry {
                    x0: 25.0,
                    y0: 80.0,
                    x1: 400.0,
                    y1: 80.0,
                },
            );
            line.stroke_width = 8.0;
            let doc = session.doc.as_mut().unwrap();
            session.history.add(doc, line);
            session.rebuild_preview().unwrap();
            session.eraser = true;
            save(&render(&mut session, Tool::Eraser), "34-eraser-brush");
            session.tool = None;
            control(&mut session, PropKind::GeoWidth);
            let panel = session.property_panel.as_ref().unwrap().hwnd;
            save(&print_window(panel), "35-eraser-width");
            session.close_property(false);
            let unchanged = session.preview.clone();
            click(canvas, WM_LBUTTONDOWN, 70, 80);
            click(canvas, WM_LBUTTONUP, 70, 80);
            assert_eq!(session.history.undo_len(), 1);
            assert_eq!(session.preview, unchanged);
            click(canvas, WM_LBUTTONDOWN, 70, 65);
            click(canvas, WM_MOUSEMOVE, 70, 95);
            click(canvas, WM_LBUTTONUP, 70, 95);
            assert_eq!(session.history.undo_len(), 2);
            assert_eq!(session.preview[index(70, 80)], 247);
            assert_ne!(session.preview[index(92, 80)], 247);
            control(&mut session, PropKind::EraserRect);
            save(&render(&mut session, Tool::Eraser), "36-eraser-rectangle");
            session.tool = None;
            assert!(session
                .props
                .layout
                .items
                .iter()
                .all(|(kind, _)| *kind != PropKind::GeoWidth));
            click(canvas, WM_LBUTTONDOWN, 120, 60);
            click(canvas, WM_MOUSEMOVE, 175, 99);
            click(canvas, WM_LBUTTONUP, 175, 99);
            assert_eq!(session.preview[index(143, 80)], 247);
            assert!(session.selected_id.is_none());
            let erased = print_window(canvas);
            save(&erased, "37-eraser-result");
            click(canvas, WM_LBUTTONDOWN, 146, 82);
            click(canvas, WM_LBUTTONUP, 146, 82);
            assert!(session.selected_id.is_none());
            assert_eq!(session.history.undo_len(), 3);
            assert_eq!(print_window(canvas).pixels, erased.pixels);
            assert!(hit_annotation(session.doc.as_ref().unwrap(), 140.0, 94.0).is_none());
            click(canvas, WM_LBUTTONDOWN, 145, 65);
            click(canvas, WM_MOUSEMOVE, 275, 100);
            click(canvas, WM_LBUTTONUP, 275, 100);
            assert_eq!(session.preview[index(143, 80)], 247);
            assert_eq!(session.preview[index(246, 80)], 247);
            assert_eq!(session.history.undo_len(), 4);
            let doc = session.doc.as_mut().unwrap();
            session.history.undo(doc).unwrap();
            session.rebuild_preview().unwrap();
            assert_eq!(session.preview[index(143, 80)], 247);
            assert_ne!(session.preview[index(246, 80)], 247);
            control(&mut session, PropKind::EraserClear);
            let panel = session.property_panel.as_ref().unwrap().hwnd;
            save(&print_window(panel), "38-eraser-confirm");
            assert!(session.property_key(WPARAM(VK_ESCAPE.0 as usize)));
            assert_eq!(session.doc.as_ref().unwrap().annotations.len(), 3);
            control(&mut session, PropKind::EraserClear);
            assert!(session.property_key(WPARAM(VK_RETURN.0 as usize)));
            assert!(session.doc.as_ref().unwrap().annotations.is_empty());
            let doc = session.doc.as_mut().unwrap();
            session.history.undo(doc).unwrap();
            assert_eq!(doc.annotations.len(), 3);
            session.eraser = false;
            session.history = History::new();
            session.doc = None;
            session.rendered_revision = None;
            session.tool = Some(Tool::Ellipse);
            let screen = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            assert!(GetMonitorInfoW(screen, &mut info).as_bool());
            let work = info.rcWork;
            let width = ellipse.width;
            let height = ellipse.height;
            let toolbar = RECT {
                left: work.right - width,
                top: work.bottom - height,
                right: work.right,
                bottom: work.bottom,
            };
            SetWindowPos(
                session.props.hwnd,
                None,
                toolbar.left,
                toolbar.top,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
            .unwrap();
            session
                .open_property(
                    PanelKind::Color,
                    RECT {
                        left: toolbar.right - 48,
                        top: toolbar.top,
                        right: toolbar.right,
                        bottom: toolbar.bottom,
                    },
                )
                .unwrap();
            let popup = print_window(session.property_panel.as_ref().unwrap().hwnd);
            assert_eq!(popup.rect.right, work.right);
            assert!(popup.rect.left >= work.left && popup.rect.top >= work.top);
            assert!(popup.rect.bottom <= toolbar.top);
            let mut toolbar_frame = ellipse;
            toolbar_frame.rect = toolbar;
            save(&stack(popup, toolbar_frame), "10-edge");
            session.close_property(true);
            record_properties(&mut session, &output);
            capture_design_language(&output);
            // Prove the new modal surfaces paint on real layered windows, not just
            // in the offscreen renderer: the capture hook fires from WM_PAINT.
            let confirmed = crate::editor::chrome::confirm(
                None,
                crate::editor::chrome::Card::ask(
                    "替换文件",
                    "文件已存在，是否替换？\nD:\\Pictures\\Tacklume_20261201_0001.png",
                    "替换",
                ),
            );
            assert!(confirmed, "layered confirm dialog did not paint");
            let menu = [
                crate::editor::popup_menu::Entry::new(1, "截图"),
                crate::editor::popup_menu::Entry::new(2, "剪贴板贴图"),
                crate::editor::popup_menu::Entry::new(3, "长截图"),
                crate::editor::popup_menu::Entry::new(6, "设置").after_rule(),
                crate::editor::popup_menu::Entry::new(4, "隐藏悬浮球").after_rule(),
            ];
            let chosen = crate::editor::popup_menu::show(session.toolbar, &menu, |_, _, _, _, _| {});
            assert_eq!(chosen, Some(1), "layered context menu did not paint");
            verify_pin_window();
        }
        desktop.0 as usize
    })
    .join()
    .unwrap();
    // The worker has released its thread attachment before closing the desktop.
    unsafe {
        let _ = CloseDesktop(HDESK(desktop_handle as *mut _));
    }
}

unsafe fn capture_pin_menu_rows(hwnd: HWND) {
    use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED, ODT_MENU};
    let rows = [9, 10, 21, 4, 30, 7, 22, 1].map(|id| {
        let mut item = MEASUREITEMSTRUCT {
            CtlType: ODT_MENU,
            itemData: id,
            ..Default::default()
        };
        assert_eq!(
            SendMessageW(
                hwnd,
                WM_MEASUREITEM,
                None,
                Some(LPARAM((&mut item as *mut _) as isize))
            )
            .0,
            1
        );
        (id, item.itemWidth as i32, item.itemHeight as i32)
    });
    let width = rows[0].1;
    let height = rows.iter().map(|row| row.2).sum::<i32>();
    let screen = GetDC(None);
    let surface = crate::editor::soft_layer::Surface::new(screen, width, height).unwrap();
    let _ = ReleaseDC(None, screen);
    let mut y = 0;
    for (id, _, height) in rows {
        let item = DRAWITEMSTRUCT {
            CtlType: ODT_MENU,
            itemData: id,
            hDC: surface.dc,
            rcItem: RECT {
                left: 0,
                top: y,
                right: width,
                bottom: y + height,
            },
            itemState: if id == 9 {
                ODS_SELECTED
            } else {
                Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            SendMessageW(
                hwnd,
                WM_DRAWITEM,
                None,
                Some(LPARAM((&item as *const _) as isize))
            )
            .0,
            1
        );
        y += height;
    }
    let _ = GdiFlush();
    let pixels = std::slice::from_raw_parts(surface.pixels, (width * height) as usize)
        .iter()
        .flat_map(|&[b, g, r, _]| [b, g, r, 255])
        .collect();
    save(
        &Frame {
            rect: RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            },
            width,
            height,
            pixels,
        },
        "39-pin-menu-drawn-rows",
    );
}

unsafe fn verify_pin_window() {
    use tacklume_pin::{
        pin::{PinImage, PinManager},
        render::BackendKind,
    };
    let mut manager = PinManager::new(BackendKind::Gdi);
    let pixels = [248, 249, 250, 255].repeat(180 * 100);
    let (id, _, _) = manager
        .create_interactive(PinImage::from_bgra(180, 100, pixels.clone(), 20, 30))
        .unwrap();
    let hwnd = manager.hwnd(id).unwrap();
    let mut item = windows::Win32::UI::Controls::MEASUREITEMSTRUCT {
        CtlType: windows::Win32::UI::Controls::ODT_MENU,
        itemData: 9,
        ..Default::default()
    };
    assert_eq!(
        SendMessageW(
            hwnd,
            WM_MEASUREITEM,
            None,
            Some(LPARAM((&mut item as *mut _) as isize))
        )
        .0,
        1
    );
    assert!(item.itemWidth >= 164 && item.itemHeight >= 28);

    assert!(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0);
    capture_pin_menu_rows(hwnd);
    let mut before = RECT::default();
    GetWindowRect(hwnd, &mut before).unwrap();
    manager.set_pos(id, -25, 75).unwrap();
    let mut moved = RECT::default();
    GetWindowRect(hwnd, &mut moved).unwrap();
    assert_eq!(moved.left - before.left, -45);
    assert_eq!(moved.top - before.top, 45);
    manager.scale_at(id, 1.5, 0, 100).unwrap();
    assert_eq!(
        manager.get_mut(id).unwrap().image.display_size(),
        (270, 150)
    );
    SendMessageW(hwnd, WM_MBUTTONUP, None, None);
    manager.sync_interactive_windows();
    assert_eq!(
        manager.get_mut(id).unwrap().image.display_size(),
        (180, 100)
    );
    manager.set_opacity(id, 0.86).unwrap();
    assert_eq!(manager.get_mut(id).unwrap().image.opacity, 0.86);
    assert_eq!(manager.owned_image_snapshot(id).unwrap().2, pixels);
    SendMessageW(hwnd, WM_KEYDOWN, Some(WPARAM(VK_ESCAPE.0 as usize)), None);
    manager.sync_interactive_windows();
    assert_eq!(manager.count(), 0);
}

unsafe fn record_properties(s: &mut Session, output: &std::path::Path) {
    use std::io::Write;
    const WIDTH: usize = 576;
    const HEIGHT: usize = 936;
    s.tool = Some(Tool::Rect);
    s.geometry_tool = Tool::Rect;
    s.selection = Some(NormRect::from_points(30, 30, 530, 290));
    SetWindowPos(
        s.canvas,
        Some(HWND_TOPMOST),
        30,
        30,
        500,
        260,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    )
    .unwrap();
    let mut doc = AnnotationDocument::new(500, 260, [250, 250, 250, 255].repeat(500 * 260));
    let mut object = AnnotationObject::new_shape(
        Tool::Rect,
        Geometry {
            x0: 90.0,
            y0: 45.0,
            x1: 410.0,
            y1: 213.0,
        },
    );
    object.stroke_color = [61, 68, 228, 255];
    object.geometry_options = Some(Default::default());
    let id = object.annotation_id;
    s.history.add(&mut doc, object);
    s.doc = Some(doc);
    s.selected_id = Some(id);
    s.rebuild_preview().unwrap();
    let mut raw =
        std::io::BufWriter::new(std::fs::File::create(output.join("properties.bgra")).unwrap());
    let blue = super::super::theme::ToolbarTheme::BLUE.to_le_bytes();
    let selection_bgr = [blue[2], blue[1], blue[0]];
    let mut record = |s: &Session| {
        let canvas = print_window(s.canvas);
        assert_eq!(s.selected_id, Some(id));
        assert!(
            canvas
                .pixels
                .chunks_exact(4)
                .filter(|p| p[..3] == selection_bgr)
                .count()
                > 100
        );
        assert!(!s.preview.chunks_exact(4).any(|p| p[..3] == selection_bgr));
        let mut frame = [245, 242, 239, 255].repeat(WIDTH * HEIGHT);
        let mut copy = |image: Frame, y: usize| {
            let w = image.width as usize;
            for (row, src) in image.pixels.chunks_exact(w * 4).enumerate() {
                let start = ((y + row) * WIDTH + (WIDTH - w) / 2) * 4;
                frame[start..start + src.len()].copy_from_slice(src);
            }
        };
        copy(canvas, 12);
        if let Some(panel) = &s.property_panel {
            copy(print_window(panel.hwnd), 282);
        }
        raw.write_all(&frame).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(65));
    };
    let anchor = RECT {
        left: 80,
        top: 240,
        right: 150,
        bottom: 278,
    };
    let send = |s: &mut Session, message, x, y| {
        let hwnd = s.property_panel.as_ref().unwrap().hwnd;
        let pos = toolbar_layout::scale(x, 144) | (toolbar_layout::scale(y, 144) << 16);
        SendMessageW(hwnd, message, None, Some(LPARAM(pos as isize)));
        s.poll_property();
    };
    let current = |s: &Session| {
        let o = s.selected_geometry().unwrap();
        (o.stroke_width, o.stroke_color, o.geometry_options)
    };
    for (kind, left, right, y) in [
        (PanelKind::Width, 30, 181, 124),
        (PanelKind::Paint, 250, 250, 35),
        (PanelKind::Dash, 60, 60, 62),
        (PanelKind::Color, 64, 222, 110),
        (PanelKind::Opacity, 220, 115, 124),
        (PanelKind::Width, 181, 53, 124),
    ] {
        let before = current(s);
        let count = s.history.undo_len();
        s.open_property(kind, anchor).unwrap();
        for _ in 0..5 {
            record(s);
        }
        send(s, WM_LBUTTONDOWN, left, y);
        if left != right {
            for step in 1..=8 {
                send(s, WM_MOUSEMOVE, left + (right - left) * step / 8, y);
                record(s);
            }
            send(s, WM_LBUTTONUP, right, y);
        } else {
            send(s, WM_LBUTTONUP, right, y);
        }
        for _ in 0..3 {
            record(s);
        }
        let cancel = kind == PanelKind::Width && left > right;
        let after_preview = current(s);
        assert_ne!(before, after_preview, "{kind:?} did not change the shape");
        if s.property_panel.is_some() {
            assert_eq!(s.history.undo_len(), count);
            assert!(s.property_key(WPARAM(
                if cancel { VK_ESCAPE.0 } else { VK_RETURN.0 } as usize
            )));
        }
        assert_eq!(s.history.undo_len(), count + usize::from(!cancel));
        if cancel {
            assert_eq!(current(s), before);
        }
        for _ in 0..3 {
            record(s);
        }
    }
    let saved = current(s);
    s.history.undo(s.doc.as_mut().unwrap()).unwrap();
    s.rebuild_preview().unwrap();
    assert_ne!(current(s), saved);
    for _ in 0..9 {
        record(s);
    }
    s.history.redo(s.doc.as_mut().unwrap()).unwrap();
    s.rebuild_preview().unwrap();
    assert_eq!(current(s), saved);
    for _ in 0..9 {
        record(s);
    }
    raw.flush().unwrap();
}
