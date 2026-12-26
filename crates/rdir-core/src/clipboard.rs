use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsClipboardMode {
    Copy,
    Cut,
}

#[derive(Debug, Clone)]
pub struct OsClipboardFiles {
    pub mode: OsClipboardMode,
    pub paths: Vec<PathBuf>,
}

/// Encodes paths into null-separated UTF-16 with a trailing double-null terminator (`DROPFILES`).
/// Uses native `encode_wide()` on Windows to preserve non-UTF-8 UTF-16 filenames losslessly.
pub fn encode_dropfiles_wide(paths: &[PathBuf]) -> Vec<u16> {
    let mut buf = Vec::new();
    for p in paths {
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            buf.extend(p.as_os_str().encode_wide());
        }
        #[cfg(not(windows))]
        {
            buf.extend(p.to_string_lossy().encode_utf16());
        }
        buf.push(0);
    }
    buf.push(0);
    buf
}

/// Decodes null-separated double-null-terminated UTF-16 paths (`DROPFILES`).
pub fn decode_dropfiles_wide(buf: &[u16]) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut start = 0usize;
    while start < buf.len() {
        if buf[start] == 0 {
            break;
        }
        let end = buf[start..]
            .iter()
            .position(|&c| c == 0)
            .map(|off| start + off)
            .unwrap_or(buf.len());
        if end > start {
            #[cfg(windows)]
            {
                use std::ffi::OsString;
                use std::os::windows::ffi::OsStringExt;
                paths.push(PathBuf::from(OsString::from_wide(&buf[start..end])));
            }
            #[cfg(not(windows))]
            {
                let s = String::from_utf16_lossy(&buf[start..end]);
                if !s.is_empty() {
                    paths.push(PathBuf::from(s));
                }
            }
        }
        start = end + 1;
    }
    paths
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::OsString;
    use std::io;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStringExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, POINT};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
        OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
    };
    use windows_sys::Win32::System::Ole::CF_HDROP;
    use windows_sys::Win32::UI::Shell::{DragQueryFileW, DROPFILES};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, HWND_MESSAGE,
    };

    const DROPEFFECT_COPY: u32 = 1;
    const DROPEFFECT_MOVE: u32 = 2;
    const MAX_CLIPBOARD_FILES: u32 = 100_000;
    const MAX_CLIPBOARD_PATH_LEN: u32 = 32_768;

    struct GlobalMemGuard(HGLOBAL);
    impl GlobalMemGuard {
        fn disarm(mut self) -> HGLOBAL {
            let h = self.0;
            self.0 = null_mut();
            h
        }
    }
    impl Drop for GlobalMemGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { GlobalFree(self.0) };
            }
        }
    }

    struct ClipboardOwnerWindow(HWND);
    impl ClipboardOwnerWindow {
        fn new() -> Self {
            let class_w: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let title_w: Vec<u16> = "\0".encode_utf16().collect();
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class_w.as_ptr(),
                    title_w.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    null_mut(),
                    null_mut(),
                    null(),
                )
            };
            Self(hwnd)
        }
    }
    impl Drop for ClipboardOwnerWindow {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { DestroyWindow(self.0) };
            }
        }
    }

    struct ClipboardGuard;
    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe { CloseClipboard() };
        }
    }

    fn preferred_drop_effect_format() -> u32 {
        let name: Vec<u16> = "Preferred DropEffect\0".encode_utf16().collect();
        unsafe { RegisterClipboardFormatW(name.as_ptr()) }
    }

    pub fn has_clipboard_files() -> bool {
        unsafe { IsClipboardFormatAvailable(CF_HDROP as u32) != 0 }
    }

    pub fn clear_clipboard_files() -> io::Result<()> {
        let owner = ClipboardOwnerWindow::new();
        unsafe {
            if OpenClipboard(owner.0) == 0 {
                return Err(io::Error::last_os_error());
            }
            let _guard = ClipboardGuard;
            if EmptyClipboard() == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    pub fn set_clipboard_files(paths: &[PathBuf], mode: OsClipboardMode) -> io::Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let wide = encode_dropfiles_wide(paths);
        let wide_bytes = wide
            .len()
            .checked_mul(size_of::<u16>())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Clipboard too large"))?;
        let total_bytes = size_of::<DROPFILES>()
            .checked_add(wide_bytes)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Clipboard too large"))?;

        let owner = ClipboardOwnerWindow::new();
        unsafe {
            if OpenClipboard(owner.0) == 0 {
                return Err(io::Error::last_os_error());
            }
            let _guard = ClipboardGuard;
            if EmptyClipboard() == 0 {
                return Err(io::Error::last_os_error());
            }

            let hmem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total_bytes);
            if hmem.is_null() {
                return Err(io::Error::last_os_error());
            }
            let hmem_guard = GlobalMemGuard(hmem);

            let ptr = GlobalLock(hmem_guard.0) as *mut u8;
            if ptr.is_null() {
                return Err(io::Error::last_os_error());
            }
            let header = DROPFILES {
                pFiles: size_of::<DROPFILES>() as u32,
                pt: POINT { x: 0, y: 0 },
                fNC: 0,
                fWide: 1,
            };
            std::ptr::copy_nonoverlapping(
                &header as *const DROPFILES as *const u8,
                ptr,
                size_of::<DROPFILES>(),
            );
            std::ptr::copy_nonoverlapping(
                wide.as_ptr() as *const u8,
                ptr.add(size_of::<DROPFILES>()),
                wide_bytes,
            );
            GlobalUnlock(hmem_guard.0);

            if SetClipboardData(CF_HDROP as u32, hmem_guard.0 as HANDLE).is_null() {
                return Err(io::Error::last_os_error());
            }
            // OS now owns hmem.
            let _ = hmem_guard.disarm();

            // Publish Preferred DropEffect so Windows Explorer knows Copy vs Cut.
            let fmt = preferred_drop_effect_format();
            if fmt != 0 {
                let heff = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size_of::<u32>());
                if !heff.is_null() {
                    let heff_guard = GlobalMemGuard(heff);
                    let eptr = GlobalLock(heff_guard.0) as *mut u32;
                    if !eptr.is_null() {
                        let val = match mode {
                            OsClipboardMode::Copy => DROPEFFECT_COPY,
                            OsClipboardMode::Cut => DROPEFFECT_MOVE,
                        };
                        std::ptr::write_unaligned(eptr, val);
                        GlobalUnlock(heff_guard.0);
                        if !SetClipboardData(fmt, heff_guard.0 as HANDLE).is_null() {
                            let _ = heff_guard.disarm();
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub fn get_clipboard_files() -> Option<OsClipboardFiles> {
        unsafe {
            if IsClipboardFormatAvailable(CF_HDROP as u32) == 0 {
                return None;
            }
            if OpenClipboard(null_mut()) == 0 {
                return None;
            }
            let _guard = ClipboardGuard;

            let hdrop = GetClipboardData(CF_HDROP as u32);
            if hdrop.is_null() {
                return None;
            }

            let count = DragQueryFileW(hdrop, u32::MAX, null_mut(), 0).min(MAX_CLIPBOARD_FILES);
            let mut paths = Vec::with_capacity((count as usize).min(256));
            for idx in 0..count {
                let len = DragQueryFileW(hdrop, idx, null_mut(), 0);
                if len == 0 || len > MAX_CLIPBOARD_PATH_LEN {
                    continue;
                }
                let Some(buf_len) = len.checked_add(1) else {
                    continue;
                };
                let mut buf = vec![0u16; buf_len as usize];
                let copied = DragQueryFileW(hdrop, idx, buf.as_mut_ptr(), buf_len) as usize;
                let clamped = copied.min(buf.len());
                if clamped > 0 {
                    let os = OsString::from_wide(&buf[..clamped]);
                    if !os.is_empty() {
                        paths.push(PathBuf::from(os));
                    }
                }
            }

            let mut mode = OsClipboardMode::Copy;
            let fmt = preferred_drop_effect_format();
            if fmt != 0 && IsClipboardFormatAvailable(fmt) != 0 {
                let heff = GetClipboardData(fmt);
                if !heff.is_null() && GlobalSize(heff as HGLOBAL) >= size_of::<u32>() {
                    let ptr = GlobalLock(heff as HGLOBAL) as *const u32;
                    if !ptr.is_null() {
                        let val = std::ptr::read_unaligned(ptr);
                        if (val & DROPEFFECT_MOVE) != 0 {
                            mode = OsClipboardMode::Cut;
                        }
                        GlobalUnlock(heff as HGLOBAL);
                    }
                }
            }

            if paths.is_empty() {
                None
            } else {
                Some(OsClipboardFiles { mode, paths })
            }
        }
    }
}

#[cfg(windows)]
pub use win::{
    clear_clipboard_files, get_clipboard_files, has_clipboard_files, set_clipboard_files,
};

#[cfg(not(windows))]
pub fn clear_clipboard_files() -> std::io::Result<()> {
    Ok(())
}

#[cfg(not(windows))]
pub fn set_clipboard_files(_paths: &[PathBuf], _mode: OsClipboardMode) -> std::io::Result<()> {
    Ok(())
}

#[cfg(not(windows))]
pub fn get_clipboard_files() -> Option<OsClipboardFiles> {
    None
}

#[cfg(not(windows))]
pub fn has_clipboard_files() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropfiles_wide_roundtrip() {
        let input = vec![
            PathBuf::from(r"C:\Users\Demo\hello.txt"),
            PathBuf::from(r"E:\Folder With Spaces\data.zip"),
        ];
        let encoded = encode_dropfiles_wide(&input);
        assert!(encoded.ends_with(&[0, 0]));
        let decoded = decode_dropfiles_wide(&encoded);
        assert_eq!(decoded, input);
    }
}
