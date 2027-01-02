#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod d2d;
#[cfg(windows)]
mod geom;
#[cfg(windows)]
mod icons;
#[cfg(windows)]
mod menu;
#[cfg(windows)]
mod state;
#[cfg(windows)]
mod text_input;
#[cfg(windows)]
mod theme;
#[cfg(windows)]
mod ui_chrome;
#[cfg(windows)]
mod ui_sidebar;
#[cfg(windows)]
mod ui_views;
#[cfg(windows)]
mod win32;
#[cfg(windows)]
mod worker;

#[cfg(windows)]
fn normalize_cli_path(raw: std::ffi::OsString) -> Option<std::path::PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    let mut wide: Vec<u16> = raw.encode_wide().collect();
    if wide.is_empty() {
        return None;
    }
    // Strip trailing literal quote left by Windows CommandLineToArgvW when a verb ends in `\"`.
    if wide.last() == Some(&(b'"' as u16)) {
        wide.pop();
    }
    if wide.len() == 2 && (wide[0] as u8).is_ascii_alphabetic() && wide[1] == b':' as u16 {
        wide.push(b'\\' as u16);
    }
    // Drop `\.` or `/.` suffix added by the Inno Setup shell verb to guard drive roots.
    if wide.len() >= 2
        && wide[wide.len() - 1] == b'.' as u16
        && (wide[wide.len() - 2] == b'\\' as u16 || wide[wide.len() - 2] == b'/' as u16)
    {
        let prefix_len = wide.len() - 2;
        if prefix_len == 0 {
            return None;
        }
        if prefix_len == 2 && (wide[0] as u8).is_ascii_alphabetic() && wide[1] == b':' as u16 {
            wide.truncate(2);
            wide.push(b'\\' as u16);
        } else {
            wide.truncate(prefix_len);
        }
    }
    // Expand bare drive letter (`C:`) to drive root (`C:\`).
    if wide.len() == 2 && (wide[0] as u8).is_ascii_alphabetic() && wide[1] == b':' as u16 {
        wide.push(b'\\' as u16);
    }
    if wide.is_empty() {
        return None;
    }
    let path = std::path::PathBuf::from(OsString::from_wide(&wide));
    if !rdir_core::is_unc_path(&path) && path.is_relative() {
        if let Ok(cwd) = std::env::current_dir() {
            return Some(cwd.join(path));
        }
    }
    Some(path)
}

#[cfg(windows)]
fn main() {
    rdir_core::harden_dll_search_order();
    let initial_arg = std::env::args_os().nth(1).and_then(normalize_cli_path);
    let _ = std::env::set_current_dir(rdir_core::windows_system_dir());
    let code = win32::run(initial_arg);
    if code != 0 {
        std::process::exit(code);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("RDir is Windows-only (Windows 10/11 64-bit).");
    std::process::exit(1);
}

#[cfg(all(test, windows))]
mod tests {
    use super::normalize_cli_path;
    use std::ffi::OsString;
    use std::path::PathBuf;

    #[test]
    fn normalize_cli_path_handles_shell_verb_edge_cases() {
        assert_eq!(
            normalize_cli_path(OsString::from(r"C:\Users\.")),
            Some(PathBuf::from(r"C:\Users"))
        );
        assert_eq!(
            normalize_cli_path(OsString::from("C:\\Users\\.\"")),
            Some(PathBuf::from(r"C:\Users"))
        );
        assert_eq!(
            normalize_cli_path(OsString::from("C:")),
            Some(PathBuf::from(r"C:\"))
        );
        assert_eq!(
            normalize_cli_path(OsString::from("C:/.")),
            Some(PathBuf::from(r"C:\"))
        );
        let rel = normalize_cli_path(OsString::from("subdir")).expect("relative path");
        assert!(rel.is_absolute());
        assert!(rel.ends_with("subdir"));
    }
}
