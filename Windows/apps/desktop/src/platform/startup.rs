//! Per-user auto-start using `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
//!
//! No admin rights, no scheduled task: one string value named `Tacklume` that
//! points at the executable. The registry is the source of truth; the config
//! flag mirrors it so the rest of the app can read the intent cheaply.

use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::*;

use super::tray::to_wide;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "Tacklume";

/// Command line written to the Run key: the quoted executable path.
pub fn command_line(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Whether any auto-start entry exists, regardless of the path it points at.
pub fn is_enabled() -> bool {
    read_value(RUN_KEY, VALUE_NAME).is_some()
}

/// Enable or disable auto-start for the current executable.
pub fn set_enabled(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|error| format!("无法确定程序路径：{error}"))?;
    set_enabled_at(RUN_KEY, VALUE_NAME, &exe, enabled)
}

fn set_enabled_at(key: &str, name: &str, exe: &Path, enabled: bool) -> Result<(), String> {
    if enabled {
        write_value(key, name, &command_line(exe))
    } else {
        delete_value(key, name);
        Ok(())
    }
}

/// Keep an existing entry pointing at the current executable (the app may have
/// been moved since it was registered). Never creates an entry that the user
/// removed.
pub fn refresh_path() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    refresh_path_at(RUN_KEY, VALUE_NAME, &exe);
}

fn refresh_path_at(key: &str, name: &str, exe: &Path) {
    let Some(value) = read_value(key, name) else {
        return;
    };
    if !same_path(&value, exe) {
        let _ = write_value(key, name, &command_line(exe));
    }
}

fn same_path(value: &str, exe: &Path) -> bool {
    let trimmed = value.trim().trim_matches('"');
    !trimmed.is_empty() && trimmed.eq_ignore_ascii_case(&exe.to_string_lossy())
}

fn read_value(key: &str, name: &str) -> Option<String> {
    unsafe {
        let key = to_wide(key);
        let name = to_wide(name);
        let mut size = 0u32;
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        );
        if status != ERROR_SUCCESS || size == 0 {
            return None;
        }
        let mut buffer = vec![0u16; (size as usize + 1) / 2 + 1];
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        );
        if status != ERROR_SUCCESS {
            return None;
        }
        let end = buffer.iter().position(|&unit| unit == 0).unwrap_or(buffer.len());
        Some(String::from_utf16_lossy(&buffer[..end]))
    }
}

fn write_value(key: &str, name: &str, value: &str) -> Result<(), String> {
    unsafe {
        let key = to_wide(key);
        let name = to_wide(name);
        let mut handle = HKEY::default();
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut handle,
            None,
        );
        if status != ERROR_SUCCESS {
            return Err(format!("无法打开启动项注册表（错误 {}）", status.0));
        }
        let mut bytes: Vec<u8> = Vec::with_capacity(value.len() * 2 + 2);
        for unit in value.encode_utf16().chain(std::iter::once(0)) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let status = RegSetValueExW(handle, PCWSTR(name.as_ptr()), None, REG_SZ, Some(&bytes));
        let _ = RegCloseKey(handle);
        if status != ERROR_SUCCESS {
            return Err(format!("无法写入启动项（错误 {}）", status.0));
        }
        Ok(())
    }
}

fn delete_value(key: &str, name: &str) {
    unsafe {
        let key = to_wide(key);
        let name = to_wide(name);
        let mut handle = HKEY::default();
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            None,
            KEY_SET_VALUE,
            &mut handle,
        );
        if status == ERROR_SUCCESS {
            // Already absent is a success for the caller.
            let _ = RegDeleteValueW(handle, PCWSTR(name.as_ptr()));
            let _ = RegCloseKey(handle);
        }
    }
}

/// Test-only access to the same primitives against a scratch key.
#[cfg(test)]
pub(crate) fn read_at(key: &str, name: &str) -> Option<String> {
    read_value(key, name)
}

#[cfg(test)]
pub(crate) fn write_at(key: &str, name: &str, value: &str) -> Result<(), String> {
    write_value(key, name, value)
}

#[cfg(test)]
pub(crate) fn delete_at(key: &str, name: &str) {
    delete_value(key, name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn command_line_is_quoted_for_paths_with_spaces() {
        assert_eq!(
            command_line(Path::new(r"C:\Program Files\Tacklume\Tacklume.exe")),
            r#""C:\Program Files\Tacklume\Tacklume.exe""#
        );
        assert_eq!(
            command_line(Path::new(r"D:\Tools\Tacklume.exe")),
            r#""D:\Tools\Tacklume.exe""#
        );
    }

    #[test]
    fn path_comparison_ignores_quotes_and_case() {
        let exe = PathBuf::from(r"C:\Tools\Tacklume.exe");
        assert!(same_path(r#""C:\Tools\Tacklume.exe""#, &exe));
        assert!(same_path(r"c:\tools\tacklume.exe", &exe));
        assert!(!same_path(r#""C:\Tools\Old.exe""#, &exe));
        assert!(!same_path("", &exe));
    }

    #[test]
    fn registry_value_round_trips_under_a_scratch_key() {
        const KEY: &str = r"Software\Tacklume\startup-test-roundtrip";
        const NAME: &str = "TacklumeTest";
        delete_at(KEY, NAME);
        assert_eq!(read_at(KEY, NAME), None);
        write_at(KEY, NAME, r#""C:\Tools\Tacklume.exe""#).unwrap();
        assert_eq!(
            read_at(KEY, NAME).as_deref(),
            Some(r#""C:\Tools\Tacklume.exe""#)
        );
        write_at(KEY, NAME, r#""D:\Program Files\Tacklume.exe""#).unwrap();
        assert_eq!(
            read_at(KEY, NAME).as_deref(),
            Some(r#""D:\Program Files\Tacklume.exe""#)
        );
        delete_at(KEY, NAME);
        assert_eq!(read_at(KEY, NAME), None);
    }

    #[test]
    fn enabling_writes_the_quoted_exe_and_refresh_follows_a_move() {
        const KEY: &str = r"Software\Tacklume\startup-test-move";
        const NAME: &str = "TacklumeTest";
        delete_at(KEY, NAME);
        let moved = PathBuf::from(r"D:\New Folder\Tacklume.exe");
        set_enabled_at(KEY, NAME, Path::new(r"C:\Old\Tacklume.exe"), true).unwrap();
        assert_eq!(
            read_at(KEY, NAME).as_deref(),
            Some(r#""C:\Old\Tacklume.exe""#)
        );
        // The entry exists but points elsewhere: follow the executable.
        refresh_path_at(KEY, NAME, &moved);
        assert_eq!(
            read_at(KEY, NAME).as_deref(),
            Some(r#""D:\New Folder\Tacklume.exe""#)
        );
        // Refresh never resurrects an entry the user removed.
        set_enabled_at(KEY, NAME, &moved, false).unwrap();
        assert_eq!(read_at(KEY, NAME), None);
        refresh_path_at(KEY, NAME, &moved);
        assert_eq!(read_at(KEY, NAME), None);
    }

    #[test]
    fn disabling_an_absent_entry_is_not_an_error() {
        // `set_enabled(false)` must be idempotent and never panic.
        let current = is_enabled();
        if !current {
            assert!(set_enabled(false).is_ok());
        }
    }

    /// Manual check against the real Run key. Ignored by default so the test
    /// suite never changes the developer's startup list; run with
    /// `cargo test real_run_entry -- --ignored`.
    #[test]
    #[ignore = "touches the real HKCU Run key"]
    fn real_run_entry_can_be_enabled_and_removed() {
        struct Guard(bool);
        impl Drop for Guard {
            fn drop(&mut self) {
                if self.0 {
                    let _ = set_enabled(false);
                }
            }
        }
        if is_enabled() {
            // Never disturb an entry the user already has.
            return;
        }
        let mut guard = Guard(false);
        set_enabled(true).unwrap();
        guard.0 = true;
        assert!(is_enabled());
        let value = read_at(RUN_KEY, VALUE_NAME).expect("run entry written");
        assert!(
            value.contains("Tacklume"),
            "unexpected command line: {value}"
        );
        set_enabled(false).unwrap();
        guard.0 = false;
        assert!(!is_enabled());
    }
}
