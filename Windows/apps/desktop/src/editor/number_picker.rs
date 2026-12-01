use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::WindowsAndMessaging::*;

const VALUE: i32 = 100;
const RANGE: i32 = 101;

struct Number {
    current: u32,
    min: u32,
    max: u32,
}

fn string(words: &mut Vec<u16>, text: &str) {
    words.extend(text.encode_utf16().chain(std::iter::once(0)));
}

fn dword(words: &mut Vec<u16>, value: u32) {
    words.extend([value as u16, (value >> 16) as u16]);
}

fn item(words: &mut Vec<u16>, style: u32, bounds: [u16; 4], id: i32, class: u16, text: &str) {
    if words.len() % 2 != 0 {
        words.push(0);
    }
    dword(words, (WS_CHILD | WS_VISIBLE).0 | style);
    dword(words, 0);
    words.extend(bounds);
    words.extend([id as u16, 0xffff, class]);
    string(words, text);
    words.push(0);
}

pub(super) unsafe fn pick(
    owner: HWND,
    title: &str,
    current: u32,
    min: u32,
    max: u32,
) -> Option<u32> {
    let module = GetModuleHandleW(None).ok()?;
    let mut words = Vec::<u16>::new();
    dword(
        &mut words,
        (WS_POPUP | WS_CAPTION | WS_SYSMENU).0
            | DS_SETFONT as u32
            | DS_MODALFRAME as u32
            | DS_CENTER as u32,
    );
    dword(&mut words, WS_EX_TOPMOST.0);
    words.extend([4, 0, 0, 164, 74, 0, 0]);
    string(&mut words, title);
    words.push(10);
    string(&mut words, "Segoe UI");
    item(
        &mut words,
        0,
        [10, 8, 142, 12],
        RANGE,
        0x82,
        &format!("输入 {min}～{max} 之间的整数"),
    );
    item(
        &mut words,
        (WS_BORDER | WS_TABSTOP).0 | ES_NUMBER as u32 | ES_AUTOHSCROLL as u32,
        [10, 24, 144, 15],
        VALUE,
        0x81,
        "",
    );
    item(
        &mut words,
        WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32,
        [59, 50, 45, 15],
        IDOK.0,
        0x80,
        "应用",
    );
    item(
        &mut words,
        WS_TABSTOP.0,
        [109, 50, 45, 15],
        IDCANCEL.0,
        0x80,
        "取消",
    );
    // Win32 expects a DWORD-aligned template with WORD-aligned strings.
    if words.len() % 2 != 0 {
        words.push(0);
    }
    let template: Vec<u32> = words
        .chunks_exact(2)
        .map(|w| u32::from(w[0]) | (u32::from(w[1]) << 16))
        .collect();
    let state = Number {
        current: current.clamp(min, max),
        min,
        max,
    };
    let result = DialogBoxIndirectParamW(
        Some(module.into()),
        template.as_ptr().cast(),
        Some(owner),
        Some(dialog),
        LPARAM((&state as *const Number) as isize),
    );
    let value = u32::try_from(result).ok()?;
    value.checked_sub(1)
}

unsafe extern "system" fn dialog(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    match msg {
        WM_INITDIALOG => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, l.0);
            let state = &*(l.0 as *const Number);
            let _ = SetDlgItemInt(hwnd, VALUE, state.current, false);
            #[cfg(test)]
            if let Some(value) = super::session::ui_evidence::test_number() {
                let _ = SetDlgItemInt(hwnd, VALUE, value, false);
                let _ = PostMessageW(Some(hwnd), WM_COMMAND, WPARAM(IDOK.0 as usize), LPARAM(0));
            }
            if let Ok(edit) = GetDlgItem(Some(hwnd), VALUE) {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(edit));
                SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                0
            } else {
                1
            }
        }
        WM_COMMAND if (w.0 & 0xffff) == IDOK.0 as usize => {
            let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Number;
            if pointer.is_null() {
                return 0;
            }
            let state = &*pointer;
            let mut valid = BOOL::default();
            let value = GetDlgItemInt(hwnd, VALUE, Some(&mut valid), false);
            if valid.as_bool() && (state.min..=state.max).contains(&value) {
                let _ = EndDialog(hwnd, value as isize + 1);
            } else if let Ok(edit) = GetDlgItem(Some(hwnd), VALUE) {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(edit));
                SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            }
            1
        }
        WM_CLOSE => {
            let _ = EndDialog(hwnd, 0);
            1
        }
        WM_COMMAND if (w.0 & 0xffff) == IDCANCEL.0 as usize => {
            let _ = EndDialog(hwnd, 0);
            1
        }
        _ => 0,
    }
}
