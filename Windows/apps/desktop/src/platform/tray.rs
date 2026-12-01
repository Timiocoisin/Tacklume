//! System tray + single-instance helpers (adapted from PoC-02).

use windows::Win32::UI::WindowsAndMessaging::HMENU;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HANDLE, HWND, POINT};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW, LoadImageW,
    SetForegroundWindow, TrackPopupMenu, HICON, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTSIZE,
    LR_LOADFROMFILE, LR_SHARED, MF_SEPARATOR, MF_STRING, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON,
};

pub const WM_TRAYICON: u32 = 0x8000 + 40;
pub const IDM_CAPTURE: u32 = 2001;
pub const IDM_CLOSE_PINS: u32 = 2002;
pub const IDM_EXIT: u32 = 2003;
pub const IDM_SHOW_PINS: u32 = 2006;
pub const IDM_PIN_CLIPBOARD: u32 = 2007;
pub const IDM_FLOATING_BALL: u32 = 2008;
pub const IDM_SETTINGS: u32 = 2009;
pub const IDM_HIDE_PINS: u32 = 2010;
pub const PIN_MANAGER_BASE: u32 = 40000;

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub unsafe fn create_single_instance_mutex(name: &str) -> windows::core::Result<(HANDLE, bool)> {
    use windows::Win32::Foundation::GetLastError;
    use windows::Win32::Foundation::ERROR_ALREADY_EXISTS;
    let w = to_wide(name);
    let h = CreateMutexW(None, true, PCWSTR(w.as_ptr()))?;
    let exists = GetLastError() == ERROR_ALREADY_EXISTS;
    Ok((h, exists))
}

pub unsafe fn release_mutex(h: HANDLE) {
    let _ = ReleaseMutex(h);
}

pub unsafe fn load_app_icon() -> windows::core::Result<HICON> {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    // Prefer embedded resource (when rc.exe linked the .ico into the EXE).
    if let Ok(module) = GetModuleHandleW(None) {
        if let Ok(icon) = LoadIconW(Some(module.into()), PCWSTR(101usize as *const u16)) {
            return Ok(icon);
        }
    }
    // Preview / unpackaged builds: load Tacklume.ico beside the EXE or from assets/.
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("Tacklume.ico"));
            candidates.push(dir.join("assets").join("Tacklume.ico"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("Tacklume.ico"));
        candidates.push(
            cwd.join("apps")
                .join("desktop")
                .join("assets")
                .join("Tacklume.ico"),
        );
        candidates.push(cwd.join("assets").join("Tacklume.ico"));
    }
    for path in candidates {
        if !path.is_file() {
            continue;
        }
        let wide = to_wide(&path.to_string_lossy());
        if let Ok(handle) = LoadImageW(
            None,
            PCWSTR(wide.as_ptr()),
            IMAGE_ICON,
            0,
            0,
            LR_LOADFROMFILE | LR_DEFAULTSIZE | LR_SHARED,
        ) {
            return Ok(HICON(handle.0));
        }
    }
    LoadIconW(None, IDI_APPLICATION)
}

pub unsafe fn tray_add(hwnd: HWND, icon: HICON, tip: &str) -> bool {
    let mut nid = NOTIFYICONDATAW::default();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAYICON;
    nid.hIcon = icon;
    let tip_w = to_wide(tip);
    let copy_len = tip_w.len().min(nid.szTip.len());
    nid.szTip[..copy_len].copy_from_slice(&tip_w[..copy_len]);
    Shell_NotifyIconW(NIM_ADD, &nid).as_bool()
}

pub unsafe fn tray_modify_tip(hwnd: HWND, tip: &str) -> bool {
    let mut nid = NOTIFYICONDATAW::default();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_TIP;
    let tip_w = to_wide(tip);
    let copy_len = tip_w.len().min(nid.szTip.len());
    nid.szTip[..copy_len].copy_from_slice(&tip_w[..copy_len]);
    Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool()
}

pub unsafe fn tray_delete(hwnd: HWND) -> bool {
    let mut nid = NOTIFYICONDATAW::default();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    Shell_NotifyIconW(NIM_DELETE, &nid).as_bool()
}

pub unsafe fn show_tray_menu(hwnd: HWND, ball_enabled: bool, pins: &[(u64, String)]) -> u32 {
    let config = crate::config::AppConfig::load();
    let Ok(menu) = CreatePopupMenu() else {
        return 0;
    };
    for id in [
        IDM_CAPTURE,
        IDM_PIN_CLIPBOARD,
        0,
        IDM_SHOW_PINS,
        IDM_HIDE_PINS,
        IDM_CLOSE_PINS,
        IDM_FLOATING_BALL,
        0,
        IDM_SETTINGS,
        IDM_EXIT,
    ] {
        if id == 0 {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        } else {
            let (label, _) = tray_caption(id, ball_enabled);
            let key = match id {
                IDM_CAPTURE => config.capture_hotkey,
                IDM_PIN_CLIPBOARD => config.pin_hotkey,
                _ => 0,
            };
            let shortcut = if key == 0 {
                String::new()
            } else {
                super::hotkeys::display(key)
            };
            let caption = if shortcut.is_empty() {
                label.to_owned()
            } else {
                format!("{label}\t{shortcut}")
            };
            let caption = to_wide(&caption);
            let _ = AppendMenuW(menu, MF_STRING, id as usize, PCWSTR(caption.as_ptr()));
        }
    }
    use windows::Win32::UI::WindowsAndMessaging::{InsertMenuW, MF_BYPOSITION, MF_POPUP};
    if let Ok(manager) = pin_manager_menu(pins) {
        let title = to_wide(&format!("贴图管理（{}）", pins.len()));
        if InsertMenuW(
            menu,
            3,
            MF_BYPOSITION | MF_POPUP,
            manager.0 as usize,
            PCWSTR(title.as_ptr()),
        )
        .is_err()
        {
            let _ = DestroyMenu(manager);
        }
    }
    track_menu(hwnd, menu)
}

pub(super) unsafe fn pin_manager_menu(pins: &[(u64, String)]) -> windows::core::Result<HMENU> {
    use windows::Win32::UI::WindowsAndMessaging::MF_POPUP;
    let manager = CreatePopupMenu()?;
    for (index, (_, label)) in pins.iter().take(1000).enumerate() {
        if let Ok(pin) = CreatePopupMenu() {
            for (command, name) in ["显示并恢复鼠标交互", "隐藏", "关闭"]
                .into_iter()
                .enumerate()
            {
                let title = to_wide(name);
                let id = PIN_MANAGER_BASE as usize + index * 3 + command;
                let _ = AppendMenuW(pin, MF_STRING, id, PCWSTR(title.as_ptr()));
            }
            let title = to_wide(label);
            if AppendMenuW(manager, MF_POPUP, pin.0 as usize, PCWSTR(title.as_ptr())).is_err() {
                let _ = DestroyMenu(pin);
            }
        }
    }
    if pins.is_empty() {
        let title = to_wide("当前没有贴图");
        let _ = AppendMenuW(
            manager,
            MF_STRING | windows::Win32::UI::WindowsAndMessaging::MF_GRAYED,
            0,
            PCWSTR(title.as_ptr()),
        );
    }
    Ok(manager)
}

pub(super) unsafe fn track_menu(hwnd: HWND, menu: HMENU) -> u32 {
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_LEFTALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
        pt.x,
        pt.y,
        None,
        hwnd,
        None,
    );
    let _ = DestroyMenu(menu);
    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
        Some(hwnd),
        0,
        Default::default(),
        Default::default(),
    );
    cmd.0 as u32
}

fn tray_caption(id: u32, ball_enabled: bool) -> (&'static str, &'static str) {
    match id {
        IDM_CAPTURE => ("截图", "Ctrl+Shift+F12"),
        IDM_PIN_CLIPBOARD => ("剪贴板贴图", "Ctrl+Alt+2"),
        IDM_SHOW_PINS => ("显示全部贴图并恢复交互", ""),
        IDM_HIDE_PINS => ("快速隐藏全部贴图", ""),
        IDM_CLOSE_PINS => ("关闭全部贴图", ""),
        IDM_FLOATING_BALL if ball_enabled => ("隐藏桌面悬浮球", ""),
        IDM_FLOATING_BALL => ("显示桌面悬浮球", ""),
        IDM_SETTINGS => ("设置", ""),
        IDM_EXIT => ("退出 Tacklume", ""),
        _ => ("", ""),
    }
}
