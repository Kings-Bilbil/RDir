use std::io;
use std::path::PathBuf;

/// Outcome returned after completing an outbound OS drag-and-drop operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalDragOutcome {
    DroppedCopy,
    DroppedMove,
    DroppedLink,
    DroppedOther,
    Cancelled,
    Unsupported,
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};

    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{
        DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, POINT, S_FALSE, S_OK,
    };
    use windows_sys::Win32::System::Ole::{
        OleInitialize, OleUninitialize, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK,
        DROPEFFECT_MOVE, DROPEFFECT_NONE,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, ReleaseCapture, VK_LBUTTON, VK_RBUTTON,
    };
    use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows_sys::Win32::UI::Shell::{
        BHID_DataObject, ILCreateFromPathW, ILFree, SHCreateShellItemArrayFromIDLists, SHDoDragDrop,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetSystemMetrics, GetWindowThreadProcessId, WindowFromPoint, SM_SWAPBUTTON,
    };

    const IID_IDATAOBJECT: GUID = GUID::from_u128(0x0000010e_0000_0000_c000_000000000046);

    struct OleGuard(bool);
    impl Drop for OleGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { OleUninitialize() };
            }
        }
    }

    pub(crate) struct ComPtrGuard(pub(crate) *mut c_void);
    impl Drop for ComPtrGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let vtbl = *(self.0 as *const *const usize);
                    if !vtbl.is_null() {
                        let release_ptr = *vtbl.add(2);
                        if release_ptr != 0 {
                            let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                                std::mem::transmute(release_ptr);
                            release(self.0);
                        }
                    }
                }
            }
        }
    }

    struct PidlGuard(Vec<*mut ITEMIDLIST>);
    impl Drop for PidlGuard {
        fn drop(&mut self) {
            for pidl in self.0.drain(..) {
                if !pidl.is_null() {
                    unsafe { ILFree(pidl) };
                }
            }
        }
    }

    pub fn is_cursor_outside_own_windows() -> bool {
        let mut pt = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut pt) } == 0 {
            return false;
        }
        let hwnd = unsafe { WindowFromPoint(pt) };
        if hwnd.is_null() {
            return true;
        }
        let mut pid: u32 = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        pid != std::process::id()
    }

    pub fn is_primary_mouse_down() -> bool {
        let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
        let vk = if swapped { VK_RBUTTON } else { VK_LBUTTON } as i32;
        (unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000) != 0
    }

    pub(crate) fn create_shell_data_object(paths: &[PathBuf]) -> io::Result<*mut c_void> {
        if paths.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "No paths provided for drag-and-drop",
            ));
        }

        let mut pidls = PidlGuard(Vec::with_capacity(paths.len()));
        for path in paths {
            if crate::platform::is_unc_path(path) {
                continue;
            }
            if let Some(parent) = path.parent() {
                if crate::ops::ensure_no_symlink_components(parent).is_err() {
                    continue;
                }
            }
            let normalized = crate::platform::normalize_shell_path(path);
            let mut path_w: Vec<u16> = normalized
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let mut pidl = unsafe { ILCreateFromPathW(path_w.as_ptr()) };
            if pidl.is_null() && path_w.len() >= 260 {
                // Fallback to 8.3 short path so ILCreateFromPathW can resolve long paths.
                use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
                let ext = crate::ops::to_extended_path(path);
                let ext_w: Vec<u16> = ext
                    .as_os_str()
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect();
                let needed = unsafe { GetShortPathNameW(ext_w.as_ptr(), null_mut(), 0) };
                if needed > 0 && needed < 32_768 {
                    let mut short_w = vec![0u16; needed as usize];
                    let written =
                        unsafe { GetShortPathNameW(ext_w.as_ptr(), short_w.as_mut_ptr(), needed) };
                    if written > 0 && (written as usize) < short_w.len() {
                        path_w = short_w;
                        pidl = unsafe { ILCreateFromPathW(path_w.as_ptr()) };
                    }
                }
            }
            if !pidl.is_null() {
                pidls.0.push(pidl);
            }
        }

        if pidls.0.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "Could not resolve shell items for selected paths",
            ));
        }

        let mut psia_ptr: *mut c_void = null_mut();
        let hr = unsafe {
            SHCreateShellItemArrayFromIDLists(
                pidls.0.len() as u32,
                pidls.0.as_ptr() as *const *const ITEMIDLIST,
                &mut psia_ptr,
            )
        };
        if hr != S_OK || psia_ptr.is_null() {
            return Err(io::Error::from_raw_os_error(hr));
        }
        let psia = ComPtrGuard(psia_ptr);

        // IShellItemArray inherits IUnknown (slots 0..=2); slot 3 is BindToHandler.
        let mut pdata_ptr: *mut c_void = null_mut();
        let bind_hr = unsafe {
            let vtbl = *(psia.0 as *const *const usize);
            if vtbl.is_null() {
                return Err(io::Error::other("IShellItemArray vtable is null"));
            }
            let bind_ptr = *vtbl.add(3);
            if bind_ptr == 0 {
                return Err(io::Error::other(
                    "IShellItemArray::BindToHandler slot is null",
                ));
            }
            let bind_to_handler: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                *const GUID,
                *const GUID,
                *mut *mut c_void,
            ) -> i32 = std::mem::transmute(bind_ptr);
            bind_to_handler(
                psia.0,
                null_mut(),
                &BHID_DataObject,
                &IID_IDATAOBJECT,
                &mut pdata_ptr,
            )
        };
        if bind_hr != S_OK || pdata_ptr.is_null() {
            return Err(io::Error::from_raw_os_error(bind_hr));
        }
        Ok(pdata_ptr)
    }

    pub fn start_external_file_drag(paths: &[PathBuf]) -> io::Result<ExternalDragOutcome> {
        start_external_file_drag_with_hwnd(0, paths)
    }

    pub fn start_external_file_drag_with_hwnd(
        hwnd: isize,
        paths: &[PathBuf],
    ) -> io::Result<ExternalDragOutcome> {
        if paths.is_empty() || !is_primary_mouse_down() {
            return Ok(ExternalDragOutcome::Cancelled);
        }

        let ole_hr = unsafe { OleInitialize(null()) };
        let _ole = OleGuard(ole_hr == S_OK || ole_hr == S_FALSE);

        let data_obj = ComPtrGuard(create_shell_data_object(paths)?);
        unsafe { ReleaseCapture() };

        let allow_move = !paths
            .iter()
            .any(|p| crate::ops::is_protected_system_path(p));
        let allowed: DROPEFFECT = if allow_move {
            DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK
        } else {
            DROPEFFECT_COPY | DROPEFFECT_LINK
        };
        let mut out_effect: DROPEFFECT = DROPEFFECT_NONE;
        let owner = hwnd as *mut c_void;
        let hr = unsafe { SHDoDragDrop(owner, data_obj.0, null_mut(), allowed, &mut out_effect) };

        match hr {
            DRAGDROP_S_DROP => {
                if (out_effect & DROPEFFECT_MOVE) != 0 {
                    Ok(ExternalDragOutcome::DroppedMove)
                } else if (out_effect & DROPEFFECT_COPY) != 0 {
                    Ok(ExternalDragOutcome::DroppedCopy)
                } else if (out_effect & DROPEFFECT_LINK) != 0 {
                    Ok(ExternalDragOutcome::DroppedLink)
                } else {
                    // Explorer optimized moves frequently return DRAGDROP_S_DROP with DROPEFFECT_NONE.
                    Ok(ExternalDragOutcome::DroppedOther)
                }
            }
            DRAGDROP_S_CANCEL => Ok(ExternalDragOutcome::Cancelled),
            _ => Err(io::Error::from_raw_os_error(hr)),
        }
    }
}

#[cfg(windows)]
pub use win::{
    is_cursor_outside_own_windows, is_primary_mouse_down, start_external_file_drag,
    start_external_file_drag_with_hwnd,
};

#[cfg(not(windows))]
pub fn is_cursor_outside_own_windows() -> bool {
    false
}

#[cfg(not(windows))]
pub fn is_primary_mouse_down() -> bool {
    false
}

#[cfg(not(windows))]
pub fn start_external_file_drag(_paths: &[PathBuf]) -> io::Result<ExternalDragOutcome> {
    Ok(ExternalDragOutcome::Unsupported)
}

#[cfg(not(windows))]
pub fn start_external_file_drag_with_hwnd(
    _hwnd: isize,
    _paths: &[PathBuf],
) -> io::Result<ExternalDragOutcome> {
    Ok(ExternalDragOutcome::Unsupported)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::time::{SystemTime, UNIX_EPOCH};
    use windows_sys::Win32::Foundation::{S_FALSE, S_OK};
    use windows_sys::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
    use windows_sys::Win32::System::Ole::{OleInitialize, OleUninitialize, CF_HDROP};

    #[test]
    fn creates_shell_data_object_with_cf_hdrop_for_temp_files() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_dnd_{nanos}"));
        std::fs::create_dir_all(&root).unwrap();
        let f1 = root.join("alpha.txt");
        let f2 = root.join("beta.txt");
        std::fs::write(&f1, "hello").unwrap();
        std::fs::write(&f2, "world").unwrap();

        let ole_hr = unsafe { OleInitialize(null()) };
        let should_uninit = ole_hr == S_OK || ole_hr == S_FALSE;

        let res = win::create_shell_data_object(&[f1, f2]);
        let data_ptr = res.expect("create_shell_data_object should succeed for local files");
        let data_obj = win::ComPtrGuard(data_ptr);

        // IDataObject inherits IUnknown (slots 0..=2), then:
        // 3=GetData, 4=GetDataHere, 5=QueryGetData.
        let fmt = FORMATETC {
            cfFormat: CF_HDROP,
            ptd: null_mut(),
            dwAspect: DVASPECT_CONTENT,
            lindex: -1,
            tymed: TYMED_HGLOBAL as u32,
        };
        let qhr = unsafe {
            let vtbl = *(data_obj.0 as *const *const usize);
            let query_get_data_ptr = *vtbl.add(5);
            let query_get_data: unsafe extern "system" fn(*mut c_void, *const FORMATETC) -> i32 =
                std::mem::transmute(query_get_data_ptr);
            query_get_data(data_obj.0, &fmt)
        };
        drop(data_obj);

        if should_uninit {
            unsafe { OleUninitialize() };
        }
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(qhr, S_OK, "IDataObject must advertise CF_HDROP format");
    }
}
