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
        SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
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
    let normalized = raw.replace('/', "\\");
    let bytes = normalized.as_bytes();
    if bytes.starts_with(br"\\?\") {
        // Strict allowlist: only verbatim local drive roots `\\?\X:` or `\\?\X:\...`.
        return !(bytes.len() >= 6
            && bytes[4].is_ascii_alphabetic()
            && bytes[5] == b':'
            && (bytes.len() == 6 || bytes[6] == b'\\'));
    }
    if bytes.starts_with(br"\\.\") || bytes.starts_with(br"\\") {
        return true;
    }
    false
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
    let normalized = normalize_shell_path(path)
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
    let normalized = normalize_shell_path(path)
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

/// Inspects a `.lnk` or `.url` shortcut for remote UNC/URI references (`\\`, `http://`, `https://`,
/// `ftp://`, `file://`, `search-ms:`, `ms-msdt:`) in ASCII or UTF-16LE form.
/// Fails safe (returns `true`) if the file is non-regular, unreadable, or larger than 64 KiB.
pub fn shortcut_has_remote_reference(path: &Path) -> bool {
    use std::fs::File;
    use std::io::Read;

    const MAX_SHORTCUT_BYTES: u64 = 64 * 1024;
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

    fn contains_ascii_ci(haystack: &[u8], needle_lower: &[u8]) -> bool {
        if haystack.len() < needle_lower.len() {
            return false;
        }
        haystack.windows(needle_lower.len()).any(|w| {
            w.iter()
                .zip(needle_lower.iter())
                .all(|(&a, &b)| a.to_ascii_lowercase() == b)
        })
    }

    fn contains_utf16le_ci(haystack: &[u8], needle_lower: &[u8]) -> bool {
        let pat_len = needle_lower.len() * 2;
        if haystack.len() < pat_len {
            return false;
        }
        haystack.windows(pat_len).any(|w| {
            needle_lower
                .iter()
                .enumerate()
                .all(|(i, &b)| w[i * 2].to_ascii_lowercase() == b && w[i * 2 + 1] == 0)
        })
    }

    let ascii_patterns: &[&[u8]] = &[
        br"\\",
        b"http://",
        b"https://",
        b"ftp://",
        b"file://",
        b"search-ms:",
        b"ms-msdt:",
    ];
    if ascii_patterns.iter().any(|p| contains_ascii_ci(&buf, p)) {
        return true;
    }

    let utf16_patterns: &[&[u8]] = &[br"\\", b"http://", b"https://", b"file://"];
    utf16_patterns.iter().any(|p| contains_utf16le_ci(&buf, p))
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
    let text = String::from_utf8_lossy(&buf[..n]);
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("ZoneId=") {
            if matches!(val.trim(), "3" | "4") {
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

    if !path.exists() {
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

    // Only set working directory to the parent folder for executables/shortcuts/scripts;
    // leave it null for documents to prevent DLL planting from untrusted folders like Downloads.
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
        None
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

        let clean_url = root.join("clean.url");
        std::fs::write(
            &clean_url,
            "[InternetShortcut]\r\nIconFile=C:\\Program Files\\App\\app.exe\r\n",
        )
        .unwrap();
        assert!(!shortcut_has_remote_reference(&clean_url));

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
}
