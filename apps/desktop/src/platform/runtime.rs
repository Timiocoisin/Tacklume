use std::{fs, path::PathBuf, process::ExitCode};

use crate::editor::session as annotate_ui;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicPtr, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, VK_F12,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, LoadCursorW, PostQuitMessage,
    RegisterClassW, RegisterWindowMessageW, SetTimer, TranslateMessage, CS_HREDRAW, CS_VREDRAW,
    CW_USEDEFAULT, IDC_ARROW, MSG, WM_COMMAND, WM_DESTROY, WM_HOTKEY, WM_LBUTTONUP, WM_RBUTTONUP,
    WM_TIMER, WNDCLASSW, WS_OVERLAPPED,
};

use crate::app::{App, LifeSlot};
use crate::platform::tray::{
    create_single_instance_mutex, load_app_icon, release_mutex, show_tray_menu, tray_add,
    tray_delete, IDM_ABOUT_LIFE, IDM_CAPTURE, IDM_CLOSE_PINS, IDM_EXIT, WM_TRAYICON,
};

const CLASS: &str = "TacklumeE3MessageOnly";
const MUTEX: &str = "Local\\TacklumePreviewE31SingleInstance";
const ID_HOTKEY: i32 = 1;
const ID_TIMER_LIFE: usize = 1;
const WM_APP_CAPTURE: u32 = 0x8000 + 50;

static APP_PTR: AtomicPtr<App> = AtomicPtr::new(std::ptr::null_mut());
static HOTKEY_QPC: AtomicI64 = AtomicI64::new(0);
static CAPTURE_ACTIVE: AtomicBool = AtomicBool::new(false);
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
        if !tray_add(hwnd, icon, "Tacklume") {
            annotate_ui::message_tip("Tacklume", "无法创建系统托盘图标。");
            release_mutex(mutex);
            return ExitCode::FAILURE;
        }

        let ok_hk = RegisterHotKey(
            Some(hwnd),
            ID_HOTKEY,
            MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
            VK_F12.0 as u32,
        );
        if ok_hk.is_err() {
            annotate_ui::message_tip(
                "Tacklume",
                "快捷键 Ctrl+Shift+F12 注册失败（可能冲突）。请用托盘菜单开始截图。",
            );
        }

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

        // Store taskbar msg in userdata high — use a small side static
        TASKBAR_CREATED.store(taskbar_msg, Ordering::SeqCst);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
            let app = APP_PTR.load(Ordering::SeqCst);
            if !app.is_null() {
                (*app).pins.sync_interactive_windows();
            }
            if SHOULD_QUIT.load(Ordering::SeqCst) {
                break;
            }
        }

        let _ = UnregisterHotKey(Some(hwnd), ID_HOTKEY);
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

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == TASKBAR_CREATED.load(Ordering::SeqCst) && msg != 0 {
        // Explorer restarted — re-add tray
        if let Ok(icon) = load_app_icon() {
            let _ = tray_add(hwnd, icon, "Tacklume");
        }
        return LRESULT(0);
    }
    if CAPTURE_ACTIVE.load(Ordering::Relaxed)
        && matches!(msg, WM_TRAYICON | WM_HOTKEY | WM_APP_CAPTURE | WM_TIMER)
    {
        return LRESULT(0);
    }
    match msg {
        WM_TRAYICON => {
            let mouse = l.0 as u32;
            if mouse == WM_RBUTTONUP {
                let life = {
                    let p = APP_PTR.load(Ordering::SeqCst);
                    if p.is_null() {
                        "n/a".into()
                    } else {
                        (*p).slot.label().to_string()
                    }
                };
                let cmd = show_tray_menu(hwnd, &life);
                match cmd {
                    IDM_CAPTURE => {
                        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                            Some(hwnd),
                            WM_APP_CAPTURE,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                    IDM_CLOSE_PINS => {
                        let p = APP_PTR.load(Ordering::SeqCst);
                        if !p.is_null() {
                            (*p).close_all_pins();
                        }
                    }
                    IDM_ABOUT_LIFE => {
                        annotate_ui::message_tip(
                            "生命周期",
                            &format!(
                                "当前: {life}\nS0=全释放 S1=设备常驻 S2/S3/S4=延迟5/15/30秒\n启动参数 --lifecycle S0"
                            ),
                        );
                    }
                    IDM_EXIT => {
                        SHOULD_QUIT.store(true, Ordering::SeqCst);
                        PostQuitMessage(0);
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
            if w.0 as i32 == ID_HOTKEY {
                HOTKEY_QPC.store(tacklume_capture::timing::qpc(), Ordering::Relaxed);
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(hwnd),
                    WM_APP_CAPTURE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            LRESULT(0)
        }
        WM_APP_CAPTURE => {
            let p = APP_PTR.load(Ordering::SeqCst);
            if !p.is_null() {
                CAPTURE_ACTIVE.store(true, Ordering::Relaxed);
                let stamp = HOTKEY_QPC.swap(0, Ordering::Relaxed);
                let result =
                    (*p).run_interactive_capture("interactive", (stamp != 0).then_some(stamp));
                CAPTURE_ACTIVE.store(false, Ordering::Relaxed);
                if let Err(e) = result {
                    if e != "busy" {
                        annotate_ui::message_tip("截图失败", &e);
                    }
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if w.0 == ID_TIMER_LIFE {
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
