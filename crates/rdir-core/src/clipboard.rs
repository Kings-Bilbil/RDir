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

/// Encodes a string into null-terminated UTF-16 for `CF_UNICODETEXT`.
pub fn encode_clipboard_text_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Decodes a null-terminated UTF-16 slice from `CF_UNICODETEXT`.
pub fn decode_clipboard_text_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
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
    use windows_sys::Win32::System::Ole::{CF_HDROP, CF_UNICODETEXT};
    use windows_sys::Win32::UI::Shell::DROPFILES;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, HWND_MESSAGE};

    const DROPEFFECT_COPY: u32 = 1;
    const DROPEFFECT_MOVE: u32 = 2;
    const MAX_CLIPBOARD_FILES: usize = 100_000;
    const MAX_CLIPBOARD_BYTES: usize = 16 * 1024 * 1024;
    const MAX_CLIPBOARD_PATH_LEN: usize = 32_768;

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

    struct GlobalUnlockGuard(HGLOBAL);
    impl Drop for GlobalUnlockGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { GlobalUnlock(self.0) };
            }
        }
    }

    thread_local! {
        static CLIPBOARD_OWNER: std::cell::Cell<HWND> = const { std::cell::Cell::new(null_mut()) };
    }

    fn clipboard_owner_hwnd() -> HWND {
        CLIPBOARD_OWNER.with(|cell| {
            let existing = cell.get();
            if !existing.is_null() {
                return existing;
            }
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
            cell.set(hwnd);
            hwnd
        })
    }

    /// Single-pass O(N) parser for a `CF_HDROP` `HGLOBAL` containing a `DROPFILES` header.
    ///
    /// # Safety
    /// `hglobal` must either be null or a valid Windows `HGLOBAL` allocated for `CF_HDROP`.
    pub unsafe fn parse_hdrop_hglobal(
        hglobal: *mut std::ffi::c_void,
        max_files: usize,
        max_bytes: usize,
    ) -> Vec<PathBuf> {
        if hglobal.is_null() || max_files == 0 {
            return Vec::new();
        }
        let total_size = GlobalSize(hglobal as HGLOBAL);
        if total_size < size_of::<DROPFILES>() {
            return Vec::new();
        }
        let ptr = GlobalLock(hglobal as HGLOBAL) as *const u8;
        if ptr.is_null() {
            return Vec::new();
        }
        let _unlock = GlobalUnlockGuard(hglobal as HGLOBAL);
        let header = std::ptr::read_unaligned(ptr as *const DROPFILES);
        let offset = header.pFiles as usize;
        if offset < size_of::<DROPFILES>() || offset >= total_size {
            return Vec::new();
        }
        let data_len = (total_size - offset).min(max_bytes);
        let data = std::slice::from_raw_parts(ptr.add(offset), data_len);

        let mut paths = Vec::new();
        if header.fWide != 0 {
            let mut cur: Vec<u16> = Vec::new();
            let mut prev_nul = false;
            for &chunk in data.as_chunks::<2>().0 {
                let unit = u16::from_le_bytes(chunk);
                if unit == 0 {
                    if cur.is_empty() {
                        if prev_nul {
                            break;
                        }
                        break;
                    }
                    prev_nul = true;
                    paths.push(PathBuf::from(OsString::from_wide(&cur)));
                    cur.clear();
                    if paths.len() >= max_files {
                        break;
                    }
                } else {
                    prev_nul = false;
                    if cur.len() < MAX_CLIPBOARD_PATH_LEN {
                        cur.push(unit);
                    }
                }
            }
            if !cur.is_empty() && paths.len() < max_files {
                paths.push(PathBuf::from(OsString::from_wide(&cur)));
            }
        } else {
            use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_ACP};
            for seg in data.split(|&b| b == 0) {
                if seg.is_empty() {
                    break;
                }
                let capped = &seg[..seg.len().min(MAX_CLIPBOARD_PATH_LEN)];
                let wlen = MultiByteToWideChar(
                    CP_ACP,
                    0,
                    capped.as_ptr(),
                    capped.len() as i32,
                    null_mut(),
                    0,
                );
                if wlen > 0 {
                    let mut wide = vec![0u16; wlen as usize];
                    let written = MultiByteToWideChar(
                        CP_ACP,
                        0,
                        capped.as_ptr(),
                        capped.len() as i32,
                        wide.as_mut_ptr(),
                        wlen,
                    );
                    if written > 0 {
                        paths.push(PathBuf::from(OsString::from_wide(
                            &wide[..written as usize],
                        )));
                        if paths.len() >= max_files {
                            break;
                        }
                    }
                }
            }
        }
        paths
    }

    fn open_clipboard_retry(owner: HWND) -> io::Result<()> {
        let mut last_err = io::Error::last_os_error();
        for attempt in 0..5 {
            if unsafe { OpenClipboard(owner) } != 0 {
                return Ok(());
            }
            last_err = io::Error::last_os_error();
            if attempt < 4 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        Err(last_err)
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
        let owner = clipboard_owner_hwnd();
        open_clipboard_retry(owner)?;
        unsafe {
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

        let owner = clipboard_owner_hwnd();
        open_clipboard_retry(owner)?;
        unsafe {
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
            if open_clipboard_retry(null_mut()).is_err() {
                return None;
            }
            let _guard = ClipboardGuard;

            let hdrop = GetClipboardData(CF_HDROP as u32);
            if hdrop.is_null() {
                return None;
            }

            let paths = parse_hdrop_hglobal(hdrop, MAX_CLIPBOARD_FILES, MAX_CLIPBOARD_BYTES);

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

    pub fn set_clipboard_text(text: &str) -> io::Result<()> {
        let wide = encode_clipboard_text_wide(text);
        let bytes = wide
            .len()
            .checked_mul(size_of::<u16>())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Text too large"))?;

        let owner = clipboard_owner_hwnd();
        open_clipboard_retry(owner)?;
        unsafe {
            let _guard = ClipboardGuard;
            if EmptyClipboard() == 0 {
                return Err(io::Error::last_os_error());
            }

            let hmem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes);
            if hmem.is_null() {
                return Err(io::Error::last_os_error());
            }
            let hmem_guard = GlobalMemGuard(hmem);

            let ptr = GlobalLock(hmem_guard.0) as *mut u16;
            if ptr.is_null() {
                return Err(io::Error::last_os_error());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
            GlobalUnlock(hmem_guard.0);

            if SetClipboardData(CF_UNICODETEXT as u32, hmem_guard.0 as HANDLE).is_null() {
                return Err(io::Error::last_os_error());
            }
            let _ = hmem_guard.disarm();
        }
        Ok(())
    }

    pub fn get_clipboard_text() -> Option<String> {
        const MAX_TEXT_UNITS: usize = 1024 * 1024;
        unsafe {
            if IsClipboardFormatAvailable(CF_UNICODETEXT as u32) == 0 {
                return None;
            }
            if open_clipboard_retry(null_mut()).is_err() {
                return None;
            }
            let _guard = ClipboardGuard;

            let handle = GetClipboardData(CF_UNICODETEXT as u32);
            if handle.is_null() {
                return None;
            }
            let byte_len = GlobalSize(handle as HGLOBAL);
            let max_units = (byte_len / size_of::<u16>()).min(MAX_TEXT_UNITS);
            if max_units == 0 {
                return None;
            }
            let ptr = GlobalLock(handle as HGLOBAL) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let slice = std::slice::from_raw_parts(ptr, max_units);
            let result = decode_clipboard_text_wide(slice);
            GlobalUnlock(handle as HGLOBAL);
            Some(result)
        }
    }
}

#[cfg(windows)]
pub use win::{
    clear_clipboard_files, get_clipboard_files, get_clipboard_text, has_clipboard_files,
    parse_hdrop_hglobal, set_clipboard_files, set_clipboard_text,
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

#[cfg(not(windows))]
pub fn set_clipboard_text(_text: &str) -> std::io::Result<()> {
    Ok(())
}

#[cfg(not(windows))]
pub fn get_clipboard_text() -> Option<String> {
    None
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

    #[test]
    fn clipboard_text_wide_roundtrip() {
        let sample = "Halo RDir — file 🚀.txt";
        let encoded = encode_clipboard_text_wide(sample);
        assert_eq!(encoded.last(), Some(&0));
        assert_eq!(decode_clipboard_text_wide(&encoded), sample);
        assert_eq!(decode_clipboard_text_wide(&[65, 66, 0, 67]), "AB");
    }
}
