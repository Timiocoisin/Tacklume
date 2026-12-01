use super::floating_ball;
use super::hotkeys;
use std::{fs, path::PathBuf, process::ExitCode};

use crate::editor::session as annotate_ui;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicPtr, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;

use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, LoadCursorW, PostQuitMessage,
    RegisterClassW, RegisterWindowMessageW, SetTimer, TranslateMessage, CS_HREDRAW, CS_VREDRAW,
    CW_USEDEFAULT, IDC_ARROW, MSG, WM_COMMAND, WM_DESTROY, WM_HOTKEY, WM_LBUTTONUP, WM_RBUTTONUP,
    WM_TIMER, WNDCLASSW, WS_OVERLAPPED,
};

use crate::app::{App, LifeSlot};
use crate::platform::tray::{
    create_single_instance_mutex, load_app_icon, release_mutex, show_tray_menu, tray_add,
    tray_delete, IDM_CAPTURE, IDM_CLOSE_PINS, IDM_EXIT, IDM_FLOATING_BALL, IDM_HIDE_PINS,
    IDM_PIN_CLIPBOARD, IDM_SETTINGS, IDM_SHOW_PINS, PIN_MANAGER_BASE, WM_TRAYICON,
};
use tacklume_output::clipboard::copy_image_for_window;
use tacklume_output::image::{OwnedImage, SourceType};
use tacklume_output::output::default_clipboard_combo;
use tacklume_pin::action::PinIoAction;

const CLASS: &str = "TacklumeE3MessageOnly";
const MUTEX: &str = "Local\\TacklumePreviewE31SingleInstance";
const ID_TIMER_LIFE: usize = 1;
const ID_TIMER_PIN_NOTICE: usize = 2;

thread_local! {
    static PIN_NOTICE: std::cell::RefCell<Option<crate::editor::tooltip::ToolbarTooltip>> =
        const { std::cell::RefCell::new(None) };
}
const WM_APP_CAPTURE: u32 = 0x8000 + 50;

static APP_PTR: AtomicPtr<App> = AtomicPtr::new(std::ptr::null_mut());
static HOTKEY_QPC: AtomicI64 = AtomicI64::new(0);
static CAPTURE_ACTIVE: AtomicBool = AtomicBool::new(false);
static TRAY_MENU_OPEN: AtomicBool = AtomicBool::new(false);
static SHOULD_QUIT: AtomicBool = AtomicBool::new(false);

pub(crate) fn run_interactive(out: PathBuf, slot: LifeSlot) -> ExitCode {
    unsafe {
        let (mutex, exists) = match create_single_instance_mutex(MUTEX) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("mutex: {e}");
                return ExitCode::from(1);
            }
        };
        if exists {
            annotate_ui::message_tip("Tacklume", "已有实例在运行（单实例）。");
            release_mutex(mutex);
            return ExitCode::from(2);
        }
        // If the user enabled auto-start and later moved the executable, follow.
        super::startup::refresh_path();

        let hmod = GetModuleHandleW(None).expect("hmod");
        let class_w = windows::core::w!("TacklumeE3MessageOnly");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hmod.into(),
            lpszClassName: class_w,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            Default::default(),
            class_w,
            windows::core::w!("Tacklume"),
            WS_OVERLAPPED,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            0,
            0,
            None,
            None,
            Some(hmod.into()),
            None,
        )
        .expect("hwnd");

        let icon = load_app_icon().unwrap_or_default();
        if !icon.0.is_null() {
            use windows::Win32::Foundation::{LPARAM, WPARAM};
            use windows::Win32::UI::WindowsAndMessaging::{
                SendMessageW, ICON_BIG, ICON_SMALL, WM_SETICON,
            };
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_SMALL as usize)),
                Some(LPARAM(icon.0 as isize)),
            );
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_BIG as usize)),
                Some(LPARAM(icon.0 as isize)),
            );
        }
        if !tray_add(hwnd, icon, "Tacklume") {
            annotate_ui::message_tip("Tacklume", "无法创建系统托盘图标。");
            release_mutex(mutex);
            return ExitCode::FAILURE;
        }

        let config = crate::config::AppConfig::load();
        hotkeys::start(hwnd, [config.capture_hotkey, config.pin_hotkey]);

        let taskbar_msg = RegisterWindowMessageW(windows::core::w!("TaskbarCreated"));
        let _ = SetTimer(Some(hwnd), ID_TIMER_LIFE, 1000, None);

        let app = Box::new(App::new(slot, out.clone()));
        let ready = out.join("ready.txt");
        let _ = fs::write(
            &ready,
            format!(
                "pid={} hwnd={} lifecycle={} hotkey=Ctrl+Shift+F12 exe=Tacklume\n",
                std::process::id(),
                hwnd.0 as isize,
                slot.label()
            ),
        );
        APP_PTR.store(Box::into_raw(app), Ordering::SeqCst);

        if let Err(error) = floating_ball::create(hwnd, icon) {
            eprintln!("Floating ball: {error}");
        }

        // Store taskbar msg in userdata high — use a small side static
        TASKBAR_CREATED.store(taskbar_msg, Ordering::SeqCst);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
            let app = APP_PTR.load(Ordering::SeqCst);
            if !app.is_null() {
                let actions = (*app).pins.sync_interactive_windows();
                for (id, action) in actions {
                    let snapshot = (*app).pins.owned_image_snapshot(id);
                    let pin = (*app).pins.hwnd(id);
                    handle_pin_io(hwnd, pin, snapshot, action);
                }
            }
            if SHOULD_QUIT.load(Ordering::SeqCst) {
                break;
            }
        }

        hotkeys::stop();
        floating_ball::destroy();
        let _ = tray_delete(hwnd);
        let ptr = APP_PTR.swap(std::ptr::null_mut(), Ordering::SeqCst);
        if !ptr.is_null() {
            let mut app = Box::from_raw(ptr);
            app.close_all_pins();
            app.encoder.shutdown();
        }
        release_mutex(mutex);
        let _ = CLASS;
        ExitCode::SUCCESS
    }
}

static TASKBAR_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

unsafe fn pin_clipboard_image(app: &mut App) -> Result<(), String> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    let image = tacklume_output::clipboard::read_image()?;
    let mut cursor = POINT::default();
    let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut cursor);
    let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
    let mut work = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut pin = tacklume_pin::pin::PinImage::from_bgra(
        image.width,
        image.height,
        image.pixel_buffer,
        cursor.x,
        cursor.y,
    );
    if GetMonitorInfoW(monitor, &mut work).as_bool() {
        let area = work.rcWork;
        let available_w = (area.right - area.left - 48).max(1);
        let available_h = (area.bottom - area.top - 48).max(1);
        pin.current_scale = (available_w as f32 / image.width as f32)
            .min(available_h as f32 / image.height as f32)
            .min(1.0);
        let (w, h) = pin.display_size();
        pin.screen_x = cursor.x.clamp(
            area.left + 12,
            (area.right - w as i32 - 12).max(area.left + 12),
        );
        pin.screen_y = cursor.y.clamp(
            area.top + 12,
            (area.bottom - h as i32 - 12).max(area.top + 12),
        );
    }
    app.create_pin(pin)?;
    Ok(())
}

unsafe fn paste_pin() {
    let p = APP_PTR.load(Ordering::SeqCst);
    if !p.is_null() {
        if let Err(error) = pin_clipboard_image(&mut *p) {
            annotate_ui::message_tip("无法贴出图片", &error);
        }
    }
}

unsafe fn show_copy_notice(owner: HWND, pin: Option<HWND>) {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let Some(pin) = pin else {
        return;
    };
    let mut bounds = RECT::default();
    if GetWindowRect(pin, &mut bounds).is_ok() {
        show_copy_at(
            owner,
            POINT {
                x: bounds.left + (bounds.right - bounds.left) / 2,
                y: bounds.top + 10,
            },
        );
    }
}

pub(crate) unsafe fn show_copy_at(owner: HWND, anchor: windows::Win32::Foundation::POINT) {
    show_copy_notice_at(owner, anchor, "已复制图像");
}

pub(crate) unsafe fn show_copy_notice_at(
    owner: HWND,
    mut anchor: windows::Win32::Foundation::POINT,
    label: &str,
) {
    let config = crate::config::AppConfig::load();
    if !config.copy_notice {
        return;
    }

    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows::Win32::UI::WindowsAndMessaging::KillTimer;
    let monitor = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
    let (mut dpi, mut dpi_y) = (96, 96);
    let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(monitor, &mut info).as_bool() {
        anchor.y = anchor.y.clamp(
            info.rcWork.top,
            (info.rcWork.bottom - crate::editor::layout::scale(32, dpi)).max(info.rcWork.top),
        );
    }
    if let Ok(tip) = crate::editor::tooltip::ToolbarTooltip::new(owner) {
        tip.show_text(label, anchor, dpi);
        let _ = KillTimer(Some(owner), ID_TIMER_PIN_NOTICE);
        if SetTimer(
            Some(owner),
            ID_TIMER_PIN_NOTICE,
            config.copy_notice_ms,
            None,
        ) != 0
        {
            PIN_NOTICE.with(|notice| *notice.borrow_mut() = Some(tip));
        }
    }
}

unsafe fn handle_pin_io(
    owner: HWND,
    pin: Option<HWND>,
    snapshot: Option<(u32, u32, Vec<u8>)>,
    action: PinIoAction,
) {
    match action {
        PinIoAction::CloseAll => {}
        PinIoAction::Copy | PinIoAction::SavePng | PinIoAction::SaveJpeg => {
            let Some((w, h, pixels)) = snapshot else {
                return;
            };
            let Ok(image) = OwnedImage::from_bgra(w, h, pixels, SourceType::AnnotatedComposite)
            else {
                return;
            };
            match action {
                PinIoAction::Copy => {
                    match copy_image_for_window(owner, &image, default_clipboard_combo()) {
                        Ok(_) => show_copy_notice(owner, pin),
                        Err(error) => annotate_ui::message_tip("复制失败", &error),
                    }
                }
                PinIoAction::SavePng | PinIoAction::SaveJpeg => {
                    match annotate_ui::save_image_as(owner, &image) {
                        Ok(Some(path)) => {
                            if crate::config::AppConfig::load().save_notice {
                                annotate_ui::message_tip("已保存图像", &path.display().to_string());
                            }
                        }
                        Ok(None) => {}
                        Err(error) => annotate_ui::message_tip("保存失败", &error),
                    }
                }
                PinIoAction::CloseAll => {}
            }
        }
    }
}

pub(super) unsafe fn open_pin_manager(owner: HWND) -> Result<(), String> {
    let Some(app) = APP_PTR.load(Ordering::SeqCst).as_ref() else {
        return Err("贴图管理尚未就绪。".into());
    };
    let pins = app.pins.summaries();
    let menu = super::tray::pin_manager_menu(&pins).map_err(|e| e.to_string())?;
    let cmd = super::tray::track_menu(owner, menu);
    apply_pin_menu_command(&pins, cmd)
}

unsafe fn apply_pin_menu_command(pins: &[(u64, String)], cmd: u32) -> Result<(), String> {
    let Some(item) = cmd.checked_sub(PIN_MANAGER_BASE).map(|item| item as usize) else {
        return Ok(());
    };
    if let (Some((id, _)), Some(app)) =
        (pins.get(item / 3), APP_PTR.load(Ordering::SeqCst).as_mut())
    {
        return match item % 3 {
            0 => app.pins.restore_input(*id),
            1 => app.pins.hide(*id),
            _ => app.pins.close(*id),
        };
    }
    Ok(())
}

unsafe fn open_settings() {
    let app = APP_PTR.load(Ordering::SeqCst);
    super::settings::open(
        load_app_icon().unwrap_or_default(),
        app.as_ref().map(|app| app.out_dir.as_path()),
    );
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == TASKBAR_CREATED.load(Ordering::SeqCst) && msg != 0 {
        // Explorer restarted — re-add tray
        if let Ok(icon) = load_app_icon() {
            let _ = tray_add(hwnd, icon, "Tacklume");
        }
        return LRESULT(0);
    }
    if CAPTURE_ACTIVE.load(Ordering::Relaxed)
        && matches!(
            msg,
            WM_TRAYICON | WM_HOTKEY | WM_APP_CAPTURE | WM_TIMER | floating_ball::EVENT
        )
    {
        return LRESULT(0);
    }
    match msg {
        WM_TRAYICON => {
            if TRAY_MENU_OPEN.load(Ordering::Relaxed) {
                return LRESULT(0);
            }
            let mouse = l.0 as u32;
            if mouse == WM_RBUTTONUP {
                TRAY_MENU_OPEN.store(true, Ordering::Relaxed);
                let app = APP_PTR.load(Ordering::SeqCst);
                let pins = app
                    .as_ref()
                    .map(|app| app.pins.summaries())
                    .unwrap_or_default();
                let cmd = show_tray_menu(hwnd, floating_ball::enabled(), &pins);
                TRAY_MENU_OPEN.store(false, Ordering::Relaxed);
                match cmd {
                    IDM_CAPTURE => {
                        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                            Some(hwnd),
                            WM_APP_CAPTURE,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                    IDM_PIN_CLIPBOARD => paste_pin(),
                    IDM_FLOATING_BALL => floating_ball::set_enabled(!floating_ball::enabled()),
                    IDM_CLOSE_PINS => {
                        let p = APP_PTR.load(Ordering::SeqCst);
                        if !p.is_null()
                            && (!crate::config::AppConfig::load().confirm_close_pins
                                || crate::editor::chrome::confirm(
                                    Some(hwnd),
                                    crate::editor::chrome::Card::danger(
                                        "关闭全部贴图",
                                        "所有桌面贴图都会关闭，之后可以从剪贴板重新贴图。",
                                        "全部关闭",
                                    ),
                                ))
                        {
                            (*p).close_all_pins();
                        }
                    }
                    IDM_HIDE_PINS => {
                        if let Some(app) = APP_PTR.load(Ordering::SeqCst).as_mut() {
                            app.pins.hide_all();
                        }
                    }
                    IDM_SHOW_PINS => {
                        let p = APP_PTR.load(Ordering::SeqCst);
                        if !p.is_null() {
                            (*p).pins.show_all();
                        }
                    }
                    IDM_SETTINGS => open_settings(),
                    IDM_EXIT => {
                        SHOULD_QUIT.store(true, Ordering::SeqCst);
                        PostQuitMessage(0);
                    }
                    cmd if cmd >= PIN_MANAGER_BASE => {
                        if let Err(error) = apply_pin_menu_command(&pins, cmd) {
                            annotate_ui::message_tip("贴图管理", &error);
                        }
                    }
                    _ => {}
                }
            } else if mouse == WM_LBUTTONUP {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(hwnd),
                    WM_APP_CAPTURE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            if !super::settings::recording() {
                match hotkeys::action(w.0 as i32) {
                    Some(0) => {
                        HOTKEY_QPC.store(tacklume_capture::timing::qpc(), Ordering::Relaxed);
                        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                            Some(hwnd),
                            WM_APP_CAPTURE,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                    Some(1) => paste_pin(),
                    _ => {}
                }
            }
            LRESULT(0)
        }
        floating_ball::EVENT => {
            match w.0 {
                floating_ball::SHOT | floating_ball::LONG => {
                    return wnd_proc(
                        hwnd,
                        WM_APP_CAPTURE,
                        WPARAM(usize::from(w.0 == floating_ball::LONG)),
                        LPARAM(0),
                    );
                }
                floating_ball::PIN => paste_pin(),
                floating_ball::SETTINGS => open_settings(),
                floating_ball::HIDE => floating_ball::set_enabled(false),
                _ => {}
            }
            LRESULT(0)
        }
        WM_APP_CAPTURE => {
            let p = APP_PTR.load(Ordering::SeqCst);
            if !p.is_null() {
                CAPTURE_ACTIVE.store(true, Ordering::Relaxed);
                let hide_ball = crate::config::AppConfig::load().ball_hide_capture;
                if hide_ball {
                    floating_ball::set_visible(false);
                }
                let stamp = HOTKEY_QPC.swap(0, Ordering::Relaxed);
                let result = (*p).run_interactive_capture(
                    hwnd,
                    "interactive",
                    (stamp != 0).then_some(stamp),
                    w.0 != 0,
                );
                CAPTURE_ACTIVE.store(false, Ordering::Relaxed);
                if hide_ball {
                    floating_ball::set_visible(floating_ball::enabled());
                }
                if let Err(e) = result {
                    if e != "busy" {
                        annotate_ui::message_tip("截图失败", &e);
                    }
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if w.0 == ID_TIMER_PIN_NOTICE {
                let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(
                    Some(hwnd),
                    ID_TIMER_PIN_NOTICE,
                );
                PIN_NOTICE.with(|notice| notice.borrow_mut().take());
            } else if w.0 == ID_TIMER_LIFE {
                let p = APP_PTR.load(Ordering::SeqCst);
                if !p.is_null() {
                    (*p).tick_lifecycle();
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => LRESULT(0),
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}
