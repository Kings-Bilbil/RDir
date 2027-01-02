use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use directories::UserDirs;

#[derive(Debug, Clone)]
pub struct QuickAccess {
    pub label: String,
    pub path: PathBuf,
}

pub fn quick_access_dirs() -> Vec<QuickAccess> {
    let mut list = Vec::new();
    let Some(dirs) = UserDirs::new() else {
        return list;
    };

    let candidates = [
        ("Home", Some(dirs.home_dir())),
        ("Desktop", dirs.desktop_dir()),
        ("Documents", dirs.document_dir()),
        ("Downloads", dirs.download_dir()),
        ("Pictures", dirs.picture_dir()),
        ("Music", dirs.audio_dir()),
        ("Videos", dirs.video_dir()),
    ];

    for (label, maybe_path) in candidates {
        if let Some(path) = maybe_path {
            if !is_unc_path(path) && path.exists() {
                list.push(QuickAccess {
                    label: label.to_string(),
                    path: path.to_path_buf(),
                });
            }
        }
    }
    list
}

/// Restricts default DLL search order to `%SystemRoot%\System32` at startup to prevent
/// DLL search-order hijacking when launched from untrusted folders (e.g. Downloads / USB).
#[cfg(windows)]
pub fn harden_dll_search_order() {
    use windows_sys::Win32::System::LibraryLoader::{
        SetDefaultDllDirectories, SetDllDirectoryW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
        let empty = [0u16; 1];
        let _ = SetDllDirectoryW(empty.as_ptr());
    }
}

#[cfg(not(windows))]
pub fn harden_dll_search_order() {}

/// Hints Windows to trim unused pages from this process's working set (useful on minimize).
#[cfg(windows)]
pub fn trim_working_set() {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

#[cfg(not(windows))]
pub fn trim_working_set() {}

/// Resolves the active Windows System32 directory via `GetSystemDirectoryW`.
#[cfg(windows)]
pub fn windows_system_dir() -> PathBuf {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    let mut buf = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len > 0 && len < buf.len() {
        PathBuf::from(OsString::from_wide(&buf[..len]))
    } else {
        PathBuf::from(r"C:\Windows\System32")
    }
}

#[cfg(not(windows))]
pub fn windows_system_dir() -> PathBuf {
    PathBuf::from("/usr/bin")
}

/// Resolves the active Windows Fonts directory via `GetWindowsDirectoryW`.
#[cfg(windows)]
pub fn windows_fonts_dir() -> PathBuf {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW;

    let mut buf = [0u16; 260];
    let len = unsafe { GetWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len > 0 && len < buf.len() {
        PathBuf::from(OsString::from_wide(&buf[..len])).join("Fonts")
    } else {
        PathBuf::from(r"C:\Windows\Fonts")
    }
}

#[cfg(not(windows))]
pub fn windows_fonts_dir() -> PathBuf {
    PathBuf::from("/usr/share/fonts")
}

/// Returns `true` for UNC/network/device paths (`\\server\share`, `//server/share`, `\\?\UNC\...`,
/// `\\?\GLOBALROOT\...`, `\\.\...`). Only normal local paths and verbatim local drive paths
/// (`\\?\C:\...` / `\\?\C:`) return `false`.
pub fn is_unc_path(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    let raw_bytes = raw.as_bytes();
    if raw_bytes.starts_with(br"\??\") {
        return true;
    }
    if raw_bytes.starts_with(br"\\?\") {
        // Strict allowlist: only literal verbatim local drive roots `\\?\X:` or `\\?\X:\...`.
        return !(raw_bytes.len() >= 6
            && raw_bytes[4].is_ascii_alphabetic()
            && raw_bytes[5] == b':'
            && (raw_bytes.len() == 6 || raw_bytes[6] == b'\\'));
    }
    let normalized = raw.replace('/', "\\");
    let bytes = normalized.as_bytes();
    bytes.starts_with(br"\\.\") || bytes.starts_with(br"\\")
}

/// Returns `true` if `path` resides on a UNC/network share, removable drive, or optical drive.
#[cfg(windows)]
pub fn is_removable_or_network_path(path: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_REMOTE: u32 = 4;
    const DRIVE_CDROM: u32 = 5;

    if is_unc_path(path) {
        return true;
    }
    let resolved = if path.is_relative() {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };
    let normalized = normalize_shell_path(&resolved)
        .to_string_lossy()
        .replace('/', "\\");
    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = (bytes[0] as char).to_ascii_uppercase();
        let root_w: Vec<u16> = format!("{drive}:\\\0").encode_utf16().collect();
        let dt = unsafe { GetDriveTypeW(root_w.as_ptr()) };
        return matches!(dt, DRIVE_REMOVABLE | DRIVE_REMOTE | DRIVE_CDROM);
    }
    false
}

#[cfg(not(windows))]
pub fn is_removable_or_network_path(path: &Path) -> bool {
    is_unc_path(path)
}

/// Returns `true` if `path` resides on a UNC/network share or a mapped network drive (`DRIVE_REMOTE`).
/// Unlike [`is_removable_or_network_path`], local USB flash drives (`DRIVE_REMOVABLE`) return `false`
/// so local removable media can still generate shell thumbnails.
#[cfg(windows)]
pub fn is_network_drive_path(path: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

    const DRIVE_REMOTE: u32 = 4;

    if is_unc_path(path) {
        return true;
    }
    let resolved = if path.is_relative() {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };
    let normalized = normalize_shell_path(&resolved)
        .to_string_lossy()
        .replace('/', "\\");
    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = (bytes[0] as char).to_ascii_uppercase();
        let root_w: Vec<u16> = format!("{drive}:\\\0").encode_utf16().collect();
        let dt = unsafe { GetDriveTypeW(root_w.as_ptr()) };
        return dt == DRIVE_REMOTE;
    }
    false
}

#[cfg(not(windows))]
pub fn is_network_drive_path(path: &Path) -> bool {
    is_unc_path(path)
}

/// Returns `true` if `path` is a Windows directory symlink or NTFS junction.
#[cfg(windows)]
pub fn is_dir_symlink(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    let ext = crate::ops::to_extended_path(path);
    std::fs::symlink_metadata(ext).is_ok_and(|m| {
        m.file_type().is_symlink() && (m.file_attributes() & FILE_ATTRIBUTE_DIRECTORY) != 0
    })
}

#[cfg(not(windows))]
pub fn is_dir_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
        && std::fs::metadata(path).is_ok_and(|m| m.is_dir())
}

/// Checks whether a symlink/junction's immediate target resolves to a UNC/network path
/// without opening the remote share. Fails safe (returns `true`) if unreadable.
pub fn resolve_symlink_target_is_unc(path: &Path) -> bool {
    let ext = crate::ops::to_extended_path(path);
    match std::fs::read_link(ext) {
        Ok(target) => is_network_drive_path(&target),
        Err(_) => true,
    }
}

/// Returns `true` for Windows shortcut/shell-link file extensions that can reference remote targets.
pub fn is_shortcut_ext(ext_lower: &str) -> bool {
    matches!(
        ext_lower,
        "lnk"
            | "url"
            | "website"
            | "scf"
            | "library-ms"
            | "searchconnector-ms"
            | "settingcontent-ms"
    )
}

/// Inspects a `.lnk`, `.url`, `.website`, `.scf`, or search/library shortcut for remote
/// UNC/URI references, environment variable expansions (`%LOGONSERVER%\...`), or mapped
/// network drive letters in ASCII or UTF-16LE form.
/// Fails safe (returns `true`) if the file is non-regular, unreadable, or larger than 64 KiB.
pub fn shortcut_has_remote_reference(path: &Path) -> bool {
    use std::fs::File;
    use std::io::Read;

    const MAX_SHORTCUT_BYTES: u64 = 64 * 1024;
    if let Some(parent) = path.parent() {
        if crate::ops::ensure_no_symlink_components(parent).is_err() {
            return true;
        }
    }
    let ext_path = crate::ops::to_extended_path(path);
    let Ok(meta) = crate::preview::is_safe_local_regular_file(&ext_path) else {
        return true;
    };
    if meta.len() > MAX_SHORTCUT_BYTES {
        return true;
    }
    let Ok(mut f) = File::open(&ext_path) else {
        return true;
    };
    let mut buf = Vec::with_capacity((meta.len() as usize).min(4096));
    if f.by_ref()
        .take(MAX_SHORTCUT_BYTES + 1)
        .read_to_end(&mut buf)
        .is_err()
    {
        return true;
    }
    if (buf.len() as u64) > MAX_SHORTCUT_BYTES {
        return true;
    }

    fn norm_byte(b: u8) -> u8 {
        if b == b'/' {
            b'\\'
        } else {
            b.to_ascii_lowercase()
        }
    }

    fn contains_ascii_ci(haystack: &[u8], needle_norm: &[u8]) -> bool {
        if haystack.len() < needle_norm.len() {
            return false;
        }
        haystack.windows(needle_norm.len()).any(|w| {
            w.iter()
                .zip(needle_norm.iter())
                .all(|(&a, &b)| norm_byte(a) == b)
        })
    }

    fn contains_utf16le_ci(haystack: &[u8], needle_norm: &[u8]) -> bool {
        let pat_len = needle_norm.len() * 2;
        if haystack.len() < pat_len {
            return false;
        }
        haystack.windows(pat_len).any(|w| {
            needle_norm
                .iter()
                .enumerate()
                .all(|(i, &b)| norm_byte(w[i * 2]) == b && w[i * 2 + 1] == 0)
        })
    }

    fn is_safe_local_env_var(name_lower: &str) -> bool {
        matches!(
            name_lower,
            "systemroot"
                | "windir"
                | "programfiles"
                | "programfiles(x86)"
                | "programw6432"
                | "programdata"
                | "commonprogramfiles"
                | "commonprogramfiles(x86)"
                | "commonprogramw6432"
                | "localappdata"
                | "appdata"
                | "userprofile"
                | "public"
                | "allusersprofile"
                | "temp"
                | "tmp"
        )
    }

    fn has_unsafe_env_path_ascii(haystack: &[u8]) -> bool {
        let mut i = 0;
        while i < haystack.len() {
            if haystack[i] == b'%' {
                let start = i + 1;
                let max_end = (start + 64).min(haystack.len());
                let mut valid = true;
                let mut j = start;
                while j < max_end {
                    let b = haystack[j];
                    if b == b'%' {
                        if j > start
                            && j + 1 < haystack.len()
                            && norm_byte(haystack[j + 1]) == b'\\'
                        {
                            let name =
                                String::from_utf8_lossy(&haystack[start..j]).to_ascii_lowercase();
                            if !is_safe_local_env_var(&name) {
                                return true;
                            }
                            i = j + 1;
                        }
                        break;
                    }
                    if !(0x20..=0x7E).contains(&b) || b == b'\\' || b == b'/' {
                        valid = false;
                        break;
                    }
                    j += 1;
                }
                let _ = valid;
            }
            i += 1;
        }
        false
    }

    fn has_unsafe_env_path_utf16le(haystack: &[u8]) -> bool {
        if haystack.len() < 8 {
            return false;
        }
        let mut i = 0;
        while i + 1 < haystack.len() {
            if haystack[i] == b'%' && haystack[i + 1] == 0 {
                let start = i + 2;
                let max_end = (start + 128).min(haystack.len());
                let mut j = start;
                let mut name = String::new();
                while j + 1 < max_end {
                    let lo = haystack[j];
                    let hi = haystack[j + 1];
                    if hi != 0 {
                        break;
                    }
                    if lo == b'%' {
                        if !name.is_empty()
                            && j + 3 < haystack.len()
                            && norm_byte(haystack[j + 2]) == b'\\'
                            && haystack[j + 3] == 0
                        {
                            if !is_safe_local_env_var(&name) {
                                return true;
                            }
                            i = j + 2;
                        }
                        break;
                    }
                    if !(0x20..=0x7E).contains(&lo) || lo == b'\\' || lo == b'/' {
                        break;
                    }
                    name.push((lo as char).to_ascii_lowercase());
                    j += 2;
                }
            }
            i += 1;
        }
        false
    }

    // Backslash patterns match `/`, `\`, and mixed slashes (`//`, `/\`, `\/`, `\\`) via norm_byte.
    let patterns: &[&[u8]] = &[
        br"\\",
        br"http:\\",
        br"https:\\",
        br"ftp:\\",
        b"file:",
        b"dav:",
        b"search-ms:",
        b"ms-msdt:",
        b"%logonserver%",
        b"%homeshare%",
        b"%userdnsdomain%",
    ];
    if patterns
        .iter()
        .any(|p| contains_ascii_ci(&buf, p) || contains_utf16le_ci(&buf, p))
        || has_unsafe_env_path_ascii(&buf)
        || has_unsafe_env_path_utf16le(&buf)
    {
        return true;
    }
    // Check references to currently mapped network drive letters (`Z:\...`).
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
        const DRIVE_REMOTE: u32 = 4;
        let mask = unsafe { GetLogicalDrives() };
        for i in 0..26u8 {
            if (mask & (1u32 << i)) == 0 {
                continue;
            }
            let letter = (b'A' + i) as char;
            let root_w: Vec<u16> = format!("{letter}:\\\0").encode_utf16().collect();
            if unsafe { GetDriveTypeW(root_w.as_ptr()) } == DRIVE_REMOTE {
                let lower = b'a' + i;
                let pat = [lower, b':', b'\\'];
                if contains_ascii_ci(&buf, &pat) || contains_utf16le_ci(&buf, &pat) {
                    return true;
                }
            }
        }
    }
    false
}

/// Returns `true` if `path` carries a Windows Mark-of-the-Web (`:Zone.Identifier`) indicating
/// Internet (`ZoneId=3`) or Restricted (`ZoneId=4`) origin.
#[cfg(windows)]
pub fn has_internet_motw(path: &Path) -> bool {
    use std::ffi::OsString;
    use std::fs::File;
    use std::io::Read;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    if is_unc_path(path) {
        return true;
    }
    let ext_path = crate::ops::to_extended_path(path);
    let mut wide: Vec<u16> = ext_path.as_os_str().encode_wide().collect();
    wide.extend(":Zone.Identifier".encode_utf16());
    let ads_path = PathBuf::from(OsString::from_wide(&wide));
    let Ok(mut f) = File::open(ads_path) else {
        return false;
    };
    let mut buf = Vec::with_capacity(512);
    let Ok(n) = f.by_ref().take(4096).read_to_end(&mut buf) else {
        return false;
    };
    let slice = &buf[..n];
    let text = if slice.len() >= 2 && slice[0] == 0xFF && slice[1] == 0xFE {
        let units: Vec<u16> = slice[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(slice).into_owned()
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim().eq_ignore_ascii_case("zoneid") && matches!(v.trim(), "3" | "4") {
                return true;
            }
        }
    }
    false
}

#[cfg(not(windows))]
pub fn has_internet_motw(_path: &Path) -> bool {
    false
}

/// Best-effort propagation of Windows Mark-of-the-Web (`:Zone.Identifier` ADS) from `src` to `dst`.
/// Silently ignores filesystems that do not support Alternate Data Streams (e.g. FAT32/exFAT).
#[cfg(windows)]
pub fn copy_zone_identifier(src: &Path, dst: &Path) {
    use std::ffi::OsString;
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    fn ads_path(p: &Path) -> PathBuf {
        let ext = crate::ops::to_extended_path(p);
        let mut wide: Vec<u16> = ext.as_os_str().encode_wide().collect();
        wide.extend(":Zone.Identifier".encode_utf16());
        PathBuf::from(OsString::from_wide(&wide))
    }

    let Ok(mut reader) = File::open(ads_path(src)) else {
        return;
    };
    let mut buf = Vec::with_capacity(512);
    let Ok(n) = std::io::Read::by_ref(&mut reader)
        .take(4096)
        .read_to_end(&mut buf)
    else {
        return;
    };
    if n == 0 {
        return;
    }
    if let Ok(mut writer) = File::create(ads_path(dst)) {
        let _ = writer.write_all(&buf[..n]);
    }
}

#[cfg(not(windows))]
pub fn copy_zone_identifier(_src: &Path, _dst: &Path) {}

/// Propagates `:Zone.Identifier` from `src` to `dst`, or stamps `ZoneId=3` when `src`
/// originates from a UNC share or mapped network drive without an existing MotW stream.
#[cfg(windows)]
pub fn ensure_motw_on_copy(src: &Path, dst: &Path) {
    use std::ffi::OsString;
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    fn ads_path(p: &Path) -> PathBuf {
        let ext = crate::ops::to_extended_path(p);
        let mut wide: Vec<u16> = ext.as_os_str().encode_wide().collect();
        wide.extend(":Zone.Identifier".encode_utf16());
        PathBuf::from(OsString::from_wide(&wide))
    }

    if let Ok(mut reader) = File::open(ads_path(src)) {
        let mut buf = Vec::with_capacity(512);
        if let Ok(n) = std::io::Read::by_ref(&mut reader)
            .take(4096)
            .read_to_end(&mut buf)
        {
            if n > 0 {
                if let Ok(mut writer) = File::create(ads_path(dst)) {
                    let _ = writer.write_all(&buf[..n]);
                }
                return;
            }
        }
    }
    if is_network_drive_path(src) {
        if let Ok(mut writer) = File::create(ads_path(dst)) {
            let _ = writer.write_all(b"[ZoneTransfer]\r\nZoneId=3\r\n");
        }
    }
}

#[cfg(not(windows))]
pub fn ensure_motw_on_copy(_src: &Path, _dst: &Path) {}

pub fn normalize_shell_path(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

/// Allows a newly launched process to take foreground focus immediately.
#[cfg(windows)]
pub fn allow_foreground_activation() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
    unsafe {
        AllowSetForegroundWindow(ASFW_ANY);
    }
}

#[cfg(not(windows))]
pub fn allow_foreground_activation() {}

#[cfg(windows)]
fn is_executable_like_ext(path: &Path) -> bool {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    matches!(ext.as_str(), "exe" | "com" | "lnk" | "bat" | "cmd")
}

#[cfg(windows)]
pub fn open_item(path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{S_FALSE, S_OK};
    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_UNICODE, SHELLEXECUTEINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, ASFW_ANY, SW_SHOWNORMAL,
    };

    if std::fs::symlink_metadata(crate::ops::to_extended_path(path)).is_err() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("Path not found: {}", path.display()),
        ));
    }

    let normalized = normalize_shell_path(path);
    let verb_w: Vec<u16> = "open\0".encode_utf16().collect();
    let file_w: Vec<u16> = normalized
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    // Use the executable's parent directory only for executables/shortcuts/scripts;
    // for documents, set CWD to System32 to avoid leaking untrusted launch dirs or DLL planting.
    let dir_w: Option<Vec<u16>> = if is_executable_like_ext(&normalized) {
        normalized.parent().and_then(|p| {
            if p.as_os_str().is_empty() {
                None
            } else {
                Some(
                    p.as_os_str()
                        .encode_wide()
                        .chain(std::iter::once(0))
                        .collect(),
                )
            }
        })
    } else {
        Some(
            windows_system_dir()
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect(),
        )
    };

    unsafe {
        let hr = CoInitializeEx(
            null_mut(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        );
        let should_uninit = hr == S_OK || hr == S_FALSE;

        AllowSetForegroundWindow(ASFW_ANY);

        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOASYNC | SEE_MASK_UNICODE;
        info.hwnd = null_mut();
        info.lpVerb = verb_w.as_ptr();
        info.lpFile = file_w.as_ptr();
        info.lpParameters = null();
        info.lpDirectory = dir_w.as_ref().map_or(null(), |v| v.as_ptr());
        info.nShow = SW_SHOWNORMAL;

        let ok = ShellExecuteExW(&mut info);
        let err = if ok == 0 {
            Some(io::Error::last_os_error())
        } else {
            None
        };

        if should_uninit {
            CoUninitialize();
        }

        match err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

#[cfg(not(windows))]
pub fn open_item(_path: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "RDir is Windows-only",
    ))
}

/// Opens the native Windows "Open with..." dialog directly via `SHOpenWithDialog`
/// without spawning `rundll32.exe` or interpolating raw command-line strings.
#[cfg(windows)]
pub fn open_with_dialog(path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{S_FALSE, S_OK};
    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows_sys::Win32::UI::Shell::{
        SHOpenWithDialog, OAIF_ALLOW_REGISTRATION, OAIF_EXEC, OPENASINFO,
    };

    let normalized = normalize_shell_path(path);
    let file_w: Vec<u16> = normalized
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let hr = CoInitializeEx(
            null_mut(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        );
        let should_uninit = hr == S_OK || hr == S_FALSE;

        let info = OPENASINFO {
            pcszFile: file_w.as_ptr(),
            pcszClass: null(),
            oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_EXEC,
        };
        let res = SHOpenWithDialog(null_mut(), &info);

        if should_uninit {
            CoUninitialize();
        }

        // HRESULT_FROM_WIN32(ERROR_CANCELLED) == 0x800704C7
        const HR_CANCELLED: i32 = 0x8007_04C7_u32 as i32;
        if res == S_OK || res == HR_CANCELLED {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(res))
        }
    }
}

#[cfg(not(windows))]
pub fn open_with_dialog(path: &Path) -> io::Result<()> {
    open_item(path)
}

#[cfg(windows)]
pub fn open_terminal_in(dir: &Path) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    if is_network_drive_path(dir) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Cannot open Command Prompt in a network folder",
        ));
    }
    crate::ops::ensure_no_symlink_components(dir)?;
    let cmd_path = windows_system_dir().join("cmd.exe");
    Command::new(cmd_path)
        .current_dir(dir)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()?;
    Ok(())
}

#[cfg(not(windows))]
pub fn open_terminal_in(dir: &Path) -> io::Result<()> {
    let candidates = ["x-terminal-emulator", "gnome-terminal", "konsole", "xterm"];
    for term in candidates {
        if Command::new(term).current_dir(dir).spawn().is_ok() {
            return Ok(());
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "No supported terminal emulator found",
    ))
}

/// Expands a leading `~` and Windows `%VAR%` environment tokens without invoking a shell.
/// Unknown `%VAR%` tokens are preserved literally.
pub fn expand_env_vars(input: &str) -> String {
    let base = if input == "~" {
        "%USERPROFILE%".to_string()
    } else if let Some(rest) = input
        .strip_prefix("~/")
        .or_else(|| input.strip_prefix(r"~\"))
    {
        format!(r"%USERPROFILE%\{rest}")
    } else {
        input.to_string()
    };

    let mut out = String::with_capacity(base.len());
    let mut chars = base.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        if ch == '%' {
            let rest = &base[i + 1..];
            if let Some(end_rel) = rest.find('%') {
                let name = &rest[..end_rel];
                if !name.is_empty()
                    && name
                        .chars()
                        .all(|c| !c.is_whitespace() && c != '\\' && c != '/')
                {
                    if let Ok(val) = std::env::var(name) {
                        out.push_str(&val);
                        for _ in 0..=end_rel {
                            let _ = chars.next();
                        }
                        continue;
                    }
                }
            }
        }
        out.push(ch);
    }
    out
}

/// Resolves common Windows `shell:<name>` folder aliases to local directories.
pub fn resolve_shell_folder(input: &str) -> Option<PathBuf> {
    let trimmed = input.trim();
    let suffix = if trimmed.len() >= 6 && trimmed[..6].eq_ignore_ascii_case("shell:") {
        trimmed[6..].trim().to_ascii_lowercase()
    } else {
        return None;
    };
    let qa = quick_access_dirs();
    let qa_find = |lbl: &str| qa.iter().find(|q| q.label == lbl).map(|q| q.path.clone());
    let env_dir = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let candidate: Option<PathBuf> = match suffix.as_str() {
        "desktop" => qa_find("Desktop"),
        "downloads" => qa_find("Downloads"),
        "documents" | "personal" => qa_find("Documents"),
        "pictures" | "my pictures" => qa_find("Pictures"),
        "music" | "my music" => qa_find("Music"),
        "videos" | "my video" => qa_find("Videos"),
        "profile" | "userprofile" => env_dir("USERPROFILE"),
        "appdata" => env_dir("APPDATA"),
        "local appdata" | "localappdata" => env_dir("LOCALAPPDATA"),
        "startup" => {
            env_dir("APPDATA").map(|p| p.join(r"Microsoft\Windows\Start Menu\Programs\Startup"))
        }
        "common startup" => {
            env_dir("ProgramData").map(|p| p.join(r"Microsoft\Windows\Start Menu\Programs\Startup"))
        }
        "sendto" => env_dir("APPDATA").map(|p| p.join(r"Microsoft\Windows\SendTo")),
        "recent" => env_dir("APPDATA").map(|p| p.join(r"Microsoft\Windows\Recent")),
        "programs" => env_dir("APPDATA").map(|p| p.join(r"Microsoft\Windows\Start Menu\Programs")),
        "start menu" => env_dir("APPDATA").map(|p| p.join(r"Microsoft\Windows\Start Menu")),
        "programfiles" => env_dir("ProgramFiles"),
        "programfilesx86" => env_dir("ProgramFiles(x86)"),
        "windows" => env_dir("SystemRoot").or_else(|| env_dir("WINDIR")),
        "system" => Some(windows_system_dir()),
        "fonts" => Some(windows_fonts_dir()),
        "temp" | "tmp" => Some(std::env::temp_dir()),
        _ => None,
    };
    candidate.filter(|p| crate::ops::to_extended_path(p).is_dir())
}

/// Splits an Address Bar command string into `(program, args)`.
/// Supports double-quoted executable paths such as `"C:\Program Files\App\app.exe" --flag`.
pub fn split_address_command(input: &str) -> Option<(String, String)> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(rest) = s.strip_prefix('"') {
        let end = rest.find('"')?;
        let prog = rest[..end].trim().to_string();
        let args = rest[end + 1..].trim().to_string();
        if prog.is_empty() {
            None
        } else {
            Some((prog, args))
        }
    } else {
        match s.find(char::is_whitespace) {
            Some(idx) => {
                let prog = s[..idx].trim().to_string();
                let args = s[idx..].trim().to_string();
                (!prog.is_empty()).then_some((prog, args))
            }
            None => Some((s.to_string(), String::new())),
        }
    }
}

/// Returns `true` only for allowlisted, non-control-char Address Bar URIs
/// (`https://`, `http://`, and `ms-settings:`).
pub fn is_safe_address_uri(input: &str) -> bool {
    let s = input.trim();
    if s.is_empty() || s.chars().any(|c| c.is_control()) {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("ms-settings:")
}

#[cfg(windows)]
fn lookup_app_path_registry(name: &str) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::ptr::null;
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
    };

    if name.contains(['\\', '/', ':']) || name.contains("..") {
        return None;
    }
    let mut candidates = vec![name.to_string()];
    if !name.to_ascii_lowercase().ends_with(".exe") {
        candidates.push(format!("{name}.exe"));
    }
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for cand in &candidates {
            let subkey: Vec<u16> =
                format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{cand}")
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
            let mut buf = vec![0u16; 1024];
            let mut cb_data = (buf.len() * std::mem::size_of::<u16>()) as u32;
            let status = unsafe {
                RegGetValueW(
                    root,
                    subkey.as_ptr(),
                    null(),
                    RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                    std::ptr::null_mut(),
                    buf.as_mut_ptr() as *mut std::ffi::c_void,
                    &mut cb_data,
                )
            };
            if status == 0 && cb_data >= 2 {
                let len_u16 = (cb_data as usize / 2).min(buf.len());
                let raw = OsString::from_wide(&buf[..len_u16])
                    .to_string_lossy()
                    .trim_end_matches('\0')
                    .trim()
                    .trim_matches('"')
                    .trim()
                    .to_string();
                if raw.is_empty() {
                    continue;
                }
                let expanded = expand_env_vars(&raw);
                let path = PathBuf::from(&expanded);
                if !is_unc_path(&path) && crate::ops::to_extended_path(&path).is_file() {
                    return Some(path);
                }
            }
        }
    }
    None
}

/// Resolves an executable or shell command typed in the Address Bar strictly from trusted
/// locations (`System32`, `%SystemRoot%`, absolute non-UNC `PATH` entries, and Windows
/// Registry `App Paths`).
///
/// Bare command names are NEVER resolved from the current working directory to prevent
/// binary-planting attacks in folders like `Downloads`.
#[cfg(windows)]
pub fn resolve_trusted_command_exe(program: &str) -> Option<PathBuf> {
    let raw = program.trim().trim_matches('"').trim();
    if raw.is_empty() {
        return None;
    }
    let expanded = expand_env_vars(raw);
    let raw_path = Path::new(&expanded);
    if is_unc_path(raw_path) {
        return None;
    }

    let low = raw.to_ascii_lowercase();
    if low == "cmd" || low == "cmd.exe" {
        let p = windows_system_dir().join("cmd.exe");
        if crate::ops::to_extended_path(&p).is_file() {
            return Some(p);
        }
    }
    if low == "powershell" || low == "powershell.exe" {
        let p = windows_system_dir().join(r"WindowsPowerShell\v1.0\powershell.exe");
        if crate::ops::to_extended_path(&p).is_file() {
            return Some(p);
        }
    }

    if expanded.contains(['\\', '/', ':']) {
        if crate::ops::to_extended_path(raw_path).is_file() {
            return Some(raw_path.to_path_buf());
        }
        return None;
    }
    if raw.contains("..") {
        return None;
    }

    let has_ext = raw
        .rfind('.')
        .is_some_and(|idx| idx > 0 && idx + 1 < raw.len());
    let names: Vec<String> = if has_ext {
        vec![raw.to_string()]
    } else {
        [".exe", ".com", ".cmd", ".bat", ".msc", ".cpl"]
            .into_iter()
            .map(|ext| format!("{raw}{ext}"))
            .collect()
    };

    let mut search_dirs: Vec<PathBuf> = Vec::new();
    let sys_dir = windows_system_dir();
    search_dirs.push(sys_dir);
    if let Some(win_dir) = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR")) {
        search_dirs.push(PathBuf::from(win_dir));
    }
    if let Some(path_os) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_os) {
            let s = dir.to_string_lossy();
            let t = s.trim();
            if t.is_empty() || t == "." || is_unc_path(&dir) || !dir.is_absolute() {
                continue;
            }
            search_dirs.push(dir);
        }
    }

    for dir in search_dirs {
        for name in &names {
            let cand = dir.join(name);
            if !is_unc_path(&cand) && crate::ops::to_extended_path(&cand).is_file() {
                return Some(cand);
            }
        }
    }

    lookup_app_path_registry(raw)
}

#[cfg(not(windows))]
pub fn resolve_trusted_command_exe(_program: &str) -> Option<PathBuf> {
    None
}

/// Launches a trusted command or allowlisted URI (`http://`, `https://`, `ms-settings:`)
/// typed into the Address Bar, using `working_dir` when it is a safe local non-symlink folder.
#[cfg(windows)]
pub fn run_address_bar_command(raw: &str, working_dir: Option<&Path>) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{S_FALSE, S_OK};
    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_UNICODE, SHELLEXECUTEINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, ASFW_ANY, SW_SHOWNORMAL,
    };

    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Empty command"));
    }

    let safe_cwd = working_dir
        .filter(|d| {
            !is_network_drive_path(d)
                && crate::ops::ensure_no_symlink_components(d).is_ok()
                && crate::ops::to_extended_path(d).is_dir()
        })
        .map(Path::to_path_buf)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .filter(|p| crate::ops::to_extended_path(p).is_dir())
        })
        .unwrap_or_else(windows_system_dir);

    let (file_w, params_w, dir_w): (Vec<u16>, Option<Vec<u16>>, Vec<u16>) =
        if is_safe_address_uri(trimmed) {
            let sys = windows_system_dir();
            (
                trimmed.encode_utf16().chain(std::iter::once(0)).collect(),
                None,
                sys.as_os_str()
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect(),
            )
        } else {
            let (program, args) = split_address_command(trimmed).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "Invalid command syntax")
            })?;
            let exe = resolve_trusted_command_exe(&program).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("Command not found: '{program}'"),
                )
            })?;

            let mut final_args = args;
            let is_wt = exe
                .file_stem()
                .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case("wt"));
            if is_wt {
                let args_low = final_args.to_ascii_lowercase();
                let has_d = args_low.starts_with("-d ")
                    || args_low == "-d"
                    || args_low.contains(" -d ")
                    || args_low.contains("--startingdirectory");
                if !has_d {
                    let mut wt_dir = normalize_shell_path(&safe_cwd)
                        .to_string_lossy()
                        .into_owned();
                    if wt_dir.ends_with('\\') {
                        wt_dir.push('.');
                    }
                    final_args = if final_args.is_empty() {
                        format!("-d \"{wt_dir}\"")
                    } else {
                        format!("-d \"{wt_dir}\" {final_args}")
                    };
                }
            }

            let params = (!final_args.is_empty()).then(|| {
                final_args
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect()
            });
            let dir_norm = normalize_shell_path(&safe_cwd);
            (
                exe.as_os_str()
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect(),
                params,
                dir_norm
                    .as_os_str()
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect(),
            )
        };

    let verb_w: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let hr = CoInitializeEx(
            null_mut(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        );
        let should_uninit = hr == S_OK || hr == S_FALSE;

        let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOASYNC | SEE_MASK_UNICODE;
        sei.lpVerb = verb_w.as_ptr();
        sei.lpFile = file_w.as_ptr();
        sei.lpParameters = params_w.as_ref().map_or(null(), |v| v.as_ptr());
        sei.lpDirectory = dir_w.as_ptr();
        sei.nShow = SW_SHOWNORMAL;

        let ok = ShellExecuteExW(&mut sei);
        let err = if ok == 0 {
            Some(io::Error::last_os_error())
        } else {
            None
        };
        if should_uninit {
            CoUninitialize();
        }
        match err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

#[cfg(not(windows))]
pub fn run_address_bar_command(_raw: &str, _working_dir: Option<&Path>) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "RDir is Windows-only",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn normalize_shell_path_strips_verbatim_prefix() {
        assert_eq!(
            normalize_shell_path(Path::new(r"\\?\C:\foo\bar.png")),
            PathBuf::from(r"C:\foo\bar.png")
        );
        assert_eq!(
            normalize_shell_path(Path::new(r"\\?\UNC\srv\share\a.jpg")),
            PathBuf::from(r"\\srv\share\a.jpg")
        );
        assert_eq!(
            normalize_shell_path(Path::new(r"C:\normal\file.txt")),
            PathBuf::from(r"C:\normal\file.txt")
        );
    }

    #[test]
    fn detects_unc_and_device_paths() {
        assert!(is_unc_path(Path::new(r"\\server\share")));
        assert!(is_unc_path(Path::new("//server/share")));
        assert!(is_unc_path(Path::new(r"\\?\UNC\server\share")));
        assert!(is_unc_path(Path::new(
            r"\\?\GLOBALROOT\Device\Mup\evil\share"
        )));
        assert!(is_unc_path(Path::new(
            r"\\?\GLOBALROOT\Device\LanmanRedirector\evil\share"
        )));
        assert!(is_unc_path(Path::new(r"\\.\UNC\evil\share")));
        assert!(is_unc_path(Path::new("//?/C:/foo")));
        assert!(!is_unc_path(Path::new(r"C:\Users\Demo")));
        assert!(!is_unc_path(Path::new(r"\\?\C:\Users\Demo")));
        assert!(!is_unc_path(Path::new(r"\\?\E:")));
    }

    #[test]
    fn detects_remote_references_in_shortcuts() {
        use std::time::UNIX_EPOCH;
        let nanos = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_shortcut_{nanos}"));
        std::fs::create_dir_all(&root).unwrap();

        let bad_url = root.join("bad.url");
        std::fs::write(
            &bad_url,
            "[InternetShortcut]\r\nURL=https://example.com\r\nIconFile=\\\\evil\\share\\a.ico\r\n",
        )
        .unwrap();
        assert!(shortcut_has_remote_reference(&bad_url));

        let bad_lnk = root.join("bad.lnk");
        let mut lnk_bytes = vec![0x4Cu8, 0, 0, 0];
        for cu in r"\\evil\share\a.ico".encode_utf16() {
            lnk_bytes.extend_from_slice(&cu.to_le_bytes());
        }
        std::fs::write(&bad_lnk, &lnk_bytes).unwrap();
        assert!(shortcut_has_remote_reference(&bad_lnk));

        for (idx, payload) in [
            "//server/share/a.ico",
            r"/\server\share\a.ico",
            r"\/server/share/a.ico",
        ]
        .iter()
        .enumerate()
        {
            let p = root.join(format!("slash_{idx}.url"));
            std::fs::write(&p, format!("[InternetShortcut]\r\nIconFile={payload}\r\n")).unwrap();
            assert!(shortcut_has_remote_reference(&p), "missed {payload}");
        }

        for (idx, payload) in ["ftp://evil/x", "search-ms:query=a", "ms-msdt:/id", "dav:x"]
            .iter()
            .enumerate()
        {
            let p = root.join(format!("u16_{idx}.lnk"));
            let mut bytes = vec![0x4Cu8, 0, 0, 0];
            for cu in payload.encode_utf16() {
                bytes.extend_from_slice(&cu.to_le_bytes());
            }
            std::fs::write(&p, &bytes).unwrap();
            assert!(shortcut_has_remote_reference(&p), "missed utf16 {payload}");
        }

        let clean_url = root.join("clean.url");
        std::fs::write(
            &clean_url,
            "[InternetShortcut]\r\nIconFile=C:\\Program Files\\App\\app.exe\r\n",
        )
        .unwrap();
        assert!(!shortcut_has_remote_reference(&clean_url));

        // Standard Windows local env-var paths inside .lnk files (ASCII + UTF-16LE) are allowed.
        for safe_env in [
            r"%ProgramFiles%\Microsoft Office\Word.exe",
            r"%LOCALAPPDATA%\Programs\App\app.exe",
        ] {
            let p_a = root.join("safe_env_a.lnk");
            let mut b_a = vec![0x4Cu8, 0, 0, 0];
            b_a.extend_from_slice(safe_env.as_bytes());
            std::fs::write(&p_a, &b_a).unwrap();
            assert!(
                !shortcut_has_remote_reference(&p_a),
                "false positive ascii {safe_env}"
            );

            let p_u = root.join("safe_env_u.lnk");
            let mut b_u = vec![0x4Cu8, 0, 0, 0];
            for unit in safe_env.encode_utf16() {
                b_u.extend_from_slice(&unit.to_le_bytes());
            }
            std::fs::write(&p_u, &b_u).unwrap();
            assert!(
                !shortcut_has_remote_reference(&p_u),
                "false positive utf16 {safe_env}"
            );
        }

        // Unknown / remote env-var paths inside .lnk files MUST remain blocked.
        for bad_env in [r"%EVIL_SHARE%\payload.exe", r"%LOGONSERVER%\netlogon\a.exe"] {
            let p_a = root.join("bad_env_a.lnk");
            let mut b_a = vec![0x4Cu8, 0, 0, 0];
            b_a.extend_from_slice(bad_env.as_bytes());
            std::fs::write(&p_a, &b_a).unwrap();
            assert!(
                shortcut_has_remote_reference(&p_a),
                "missed bad ascii {bad_env}"
            );

            let p_u = root.join("bad_env_u.lnk");
            let mut b_u = vec![0x4Cu8, 0, 0, 0];
            for unit in bad_env.encode_utf16() {
                b_u.extend_from_slice(&unit.to_le_bytes());
            }
            std::fs::write(&p_u, &b_u).unwrap();
            assert!(
                shortcut_has_remote_reference(&p_u),
                "missed bad utf16 {bad_env}"
            );
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn open_item_missing_path_fails_fast() {
        let missing = std::env::temp_dir().join("rdir_definitely_does_not_exist_123456.jpg");
        let start = Instant::now();
        let err = open_item(&missing).unwrap_err();
        let elapsed = start.elapsed();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(
            elapsed.as_millis() < 50,
            "open_item took {elapsed:?}, expected < 50ms"
        );
    }

    #[test]
    fn open_terminal_rejects_unc_paths() {
        let err = open_terminal_in(Path::new(r"\\evil\share")).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn address_bar_helpers_and_cwd_hijack_protection() {
        // expand_env_vars
        let sys_exp = expand_env_vars("%SystemRoot%");
        assert!(
            !sys_exp.contains('%'),
            "expected expanded SystemRoot: {sys_exp}"
        );
        let home_exp = expand_env_vars(r"~\Downloads");
        assert!(home_exp.ends_with(r"\Downloads") && !home_exp.starts_with('~'));
        assert_eq!(
            expand_env_vars("%RDIR_NO_SUCH_VAR_999%"),
            "%RDIR_NO_SUCH_VAR_999%"
        );

        // resolve_shell_folder
        assert!(resolve_shell_folder("shell:windows").is_some());
        assert!(resolve_shell_folder("shell:system").is_some());
        assert!(resolve_shell_folder("shell:temp").is_some());
        assert!(resolve_shell_folder("shell:nonexistent_xyz").is_none());

        // split_address_command
        assert_eq!(
            split_address_command("cmd"),
            Some((String::from("cmd"), String::new()))
        );
        assert_eq!(
            split_address_command("code ."),
            Some((String::from("code"), String::from(".")))
        );
        assert_eq!(
            split_address_command(r#"notepad "my file.txt""#),
            Some((String::from("notepad"), String::from(r#""my file.txt""#)))
        );
        assert_eq!(
            split_address_command(r#""C:\Program Files\App\a.exe" --flag"#),
            Some((
                String::from(r"C:\Program Files\App\a.exe"),
                String::from("--flag")
            ))
        );

        // is_safe_address_uri
        assert!(is_safe_address_uri("https://example.com"));
        assert!(is_safe_address_uri("http://localhost:8080"));
        assert!(is_safe_address_uri("ms-settings:display"));
        assert!(!is_safe_address_uri("search-ms:query=a"));
        assert!(!is_safe_address_uri("ms-msdt:/id"));
        assert!(!is_safe_address_uri("file:///C:/a"));
        assert!(!is_safe_address_uri("https://example.com\r\nevil"));

        // resolve_trusted_command_exe
        for name in ["cmd", "notepad", "powershell", "regedit"] {
            let resolved = resolve_trusted_command_exe(name)
                .unwrap_or_else(|| panic!("expected {name} to resolve"));
            assert!(resolved.is_file(), "{name} -> {resolved:?}");
        }
        assert!(resolve_trusted_command_exe(r"\\evil\share\cmd.exe").is_none());

        // Decoy binary inside a temp CWD must NEVER be resolved by bare name.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let decoy_dir = std::env::temp_dir().join(format!("rdir_decoy_cwd_{nanos}"));
        std::fs::create_dir_all(&decoy_dir).unwrap();
        let decoy = decoy_dir.join("rdir_unique_decoy_cmd_xyz.exe");
        std::fs::write(&decoy, b"not real").unwrap();
        let prev_cwd = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(&decoy_dir);
        let found = resolve_trusted_command_exe("rdir_unique_decoy_cmd_xyz");
        let found_cmd = resolve_trusted_command_exe("cmd");
        if let Some(p) = prev_cwd {
            let _ = std::env::set_current_dir(p);
        }
        assert!(found.is_none(), "must not resolve bare decoy from CWD");
        assert!(
            found_cmd.is_some_and(|p| p.starts_with(windows_system_dir())),
            "cmd must always resolve from System32"
        );
        let _ = std::fs::remove_dir_all(&decoy_dir);
    }
}
