use std::cell::RefCell;
use windows::Win32::{Foundation::HWND, UI::Input::KeyboardAndMouse::*};

pub(crate) const DEFAULT_CAPTURE: u32 = ((MOD_CONTROL.0 | MOD_SHIFT.0) << 16) | VK_F12.0 as u32;
pub(crate) const DEFAULT_PIN: u32 = ((MOD_CONTROL.0 | MOD_ALT.0) << 16) | b'2' as u32;
const BASE: [i32; 2] = [10, 20];
thread_local! { static REGISTRY:RefCell<Option<Registry>> = const {RefCell::new(None)}; }

struct Registry {
    hwnd: HWND,
    keys: [u32; 2],
    ids: [i32; 2],
}

pub(crate) fn valid(key: u32) -> bool {
    if key == 0 {
        return true;
    }
    let mods = key >> 16;
    let vk = key & 0xffff;
    mods != 0
        && mods & !(MOD_CONTROL.0 | MOD_ALT.0 | MOD_SHIFT.0) == 0
        && (matches!(vk,0x30..=0x39|0x41..=0x5A|0x70..=0x87) && vk != 0x7b
            || vk == 0x7b && mods == (MOD_CONTROL.0 | MOD_SHIFT.0))
}
pub(crate) fn valid_ocr(key: u32) -> bool {
    if key == 0 {
        return true;
    }
    let mods = key >> 16;
    let vk = key & 0xffff;
    let ctrl = mods & MOD_CONTROL.0 != 0;
    valid(key)
        && !matches!(vk, 0x70 | 0x74 | 0x7b)
        && !(mods & MOD_ALT.0 != 0 && vk == u32::from(b'C'))
        && !(ctrl && matches!(vk as u8, b'A' | b'C' | b'S' | b'T' | b'Y' | b'Z'))
        && !(!ctrl
            && (matches!(
                vk as u8,
                b'W' | b'A' | b'S' | b'D' | b'R' | b'L' | b'F' | b'E'
            ) || mods & MOD_SHIFT.0 != 0 && vk == b'4' as u32))
}

unsafe fn register(hwnd: HWND, id: i32, key: u32) -> Result<(), String> {
    if key == 0 {
        return Ok(());
    }
    RegisterHotKey(
        Some(hwnd),
        id,
        HOT_KEY_MODIFIERS((key >> 16) | MOD_NOREPEAT.0),
        key & 0xffff,
    )
    .map_err(|_| "快捷键已被系统或其他程序占用。原有快捷键仍然有效。".into())
}
pub(super) unsafe fn start(hwnd: HWND, keys: [u32; 2]) {
    let mut registry = Registry {
        hwnd,
        keys: [0; 2],
        ids: BASE,
    };
    for (i, key) in keys.into_iter().enumerate() {
        if register(hwnd, BASE[i], key).is_ok() {
            registry.keys[i] = key;
        }
    }
    REGISTRY.with(|r| *r.borrow_mut() = Some(registry));
}
pub(super) unsafe fn stop() {
    REGISTRY.with(|r| {
        if let Some(r) = r.borrow_mut().take() {
            for id in r.ids {
                let _ = UnregisterHotKey(Some(r.hwnd), id);
            }
        }
    });
}
pub(super) fn action(id: i32) -> Option<usize> {
    REGISTRY.with(|r| {
        r.borrow().as_ref().and_then(|r| {
            r.ids
                .iter()
                .enumerate()
                .find(|&(i, x)| *x == id && r.keys[i] != 0)
                .map(|(i, _)| i)
        })
    })
}

pub(super) unsafe fn replace(keys: [u32; 2]) -> Result<(), String> {
    if keys.into_iter().any(|k| !valid(k)) {
        return Err("请使用 Ctrl、Alt 或 Shift 与字母、数字或功能键组合。".into());
    }
    if keys[0] != 0 && keys[0] == keys[1] {
        return Err("两个全局操作不能使用同一个快捷键。".into());
    }
    REGISTRY.with(|r| {
        let mut r = r.borrow_mut();
        let Some(current) = r.as_mut() else {
            return Ok(());
        };
        let mut pending = Vec::new();
        for (i, key) in keys.into_iter().enumerate() {
            if key == current.keys[i] {
                continue;
            }
            let id = if current.ids[i] == BASE[i] {
                BASE[i] + 1
            } else {
                BASE[i]
            };
            if let Err(error) = register(current.hwnd, id, key) {
                for &(_, reserved) in &pending {
                    let _ = UnregisterHotKey(Some(current.hwnd), reserved);
                }
                return Err(error);
            }
            pending.push((i, id));
        }
        for (i, id) in pending {
            let _ = UnregisterHotKey(Some(current.hwnd), current.ids[i]);
            current.ids[i] = id;
            current.keys[i] = keys[i];
        }
        Ok(())
    })
}
pub(super) fn display(key: u32) -> String {
    if key == 0 {
        return "未设置".into();
    }
    let mut names = Vec::new();
    for (flag, name) in [
        (MOD_CONTROL, "Ctrl"),
        (MOD_ALT, "Alt"),
        (MOD_SHIFT, "Shift"),
    ] {
        if key >> 16 & flag.0 != 0 {
            names.push(name.to_string());
        }
    }
    let vk = key & 0xffff;
    if (0x70..=0x87).contains(&vk) {
        names.push(format!("F{}", vk - 0x6f));
    } else if let Some(ch) = char::from_u32(vk) {
        names.push(ch.to_string());
    }
    names.join(" + ")
}
