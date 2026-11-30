//! System tray + single-instance helpers (adapted from PoC-02).

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HANDLE, HWND, POINT};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW, SetForegroundWindow,
    TrackPopupMenu, HICON, IDI_APPLICATION, MF_STRING, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON,
};

pub const WM_TRAYICON: u32 = 0x8000 + 40;
pub const IDM_CAPTURE: u32 = 2001;
pub const IDM_CLOSE_PINS: u32 = 2002;
pub const IDM_EXIT: u32 = 2003;
pub const IDM_ABOUT_LIFE: u32 = 2004;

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
    #[cfg(feature = "desktop-release")]
    {
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        let module = GetModuleHandleW(None)?;
        if let Ok(icon) = LoadIconW(Some(module.into()), PCWSTR(101usize as *const u16)) {
            return Ok(icon);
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

pub unsafe fn show_tray_menu(hwnd: HWND, life_label: &str) -> u32 {
    let cap = to_wide("开始截图 (Ctrl+Shift+F12)");
    let pins = to_wide("关闭全部贴图");
    let life = to_wide(&format!("生命周期: {life_label}"));
    let exit = to_wide("退出");
    let menu = CreatePopupMenu().expect("CreatePopupMenu");
    let _ = AppendMenuW(menu, MF_STRING, IDM_CAPTURE as usize, PCWSTR(cap.as_ptr()));
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        IDM_CLOSE_PINS as usize,
        PCWSTR(pins.as_ptr()),
    );
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        IDM_ABOUT_LIFE as usize,
        PCWSTR(life.as_ptr()),
    );
    let _ = AppendMenuW(menu, MF_STRING, IDM_EXIT as usize, PCWSTR(exit.as_ptr()));
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_LEFTALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
        pt.x,
        pt.y,
        Some(0),
        hwnd,
        None,
    );
    let _ = DestroyMenu(menu);
    cmd.0 as u32
}
