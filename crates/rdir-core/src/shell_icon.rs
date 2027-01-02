use std::path::Path;

use crate::preview::ThumbnailData;

/// Returns `true` for image extensions decoded directly by the pure-Rust `image` crate.
pub fn is_fast_image_thumb_ext(ext: &str) -> bool {
    matches!(ext, "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico")
}

/// Returns `true` for local media/document/image extensions eligible for OS Shell thumbnail
/// extraction via `IShellItemImageFactory::GetImage` (`SIIGBF_THUMBNAILONLY`).
///
/// Note: `"ts"` is intentionally excluded because it classifies as TypeScript (`FileCategory::Code`).
pub fn is_shell_thumbnail_ext(ext: &str) -> bool {
    matches!(
        ext,
        // Videos
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "m4v" | "flv" | "mpg" | "mpeg" | "3gp"
            | "mts" | "m2ts" | "ogv" | "asf" | "vob"
            // Extended images & 3D models not covered by the pure-Rust bounded decoder
            | "heic" | "heif" | "avif" | "tif" | "tiff" | "jfif" | "jxl" | "svg" | "psd"
            | "ai" | "eps" | "raw" | "cr2" | "cr3" | "nef" | "arw" | "dng" | "orf" | "rw2"
            | "stl" | "obj" | "glb" | "3mf"
            // Documents & audio album art
            | "pdf" | "docx" | "xlsx" | "pptx" | "doc" | "xls" | "ppt" | "odt" | "ods" | "odp"
            | "rtf" | "mp3" | "flac" | "m4a" | "ogg" | "wma"
    )
}

/// Returns `true` for file extensions that carry per-file embedded icons or shortcut targets
/// on local disks (safe to probe via `IShellItemImageFactory::GetImage(SIIGBF_ICONONLY)`).
pub fn is_per_file_icon_ext(ext: &str) -> bool {
    matches!(
        ext,
        "exe" | "ico" | "cur" | "ani" | "lnk" | "url" | "msi" | "msix" | "appx" | "cpl" | "scr"
    )
}

/// Returns `true` for any file extension for which RDir can request a thumbnail preview.
pub fn is_thumbnail_ext(ext: &str) -> bool {
    is_fast_image_thumb_ext(ext) || is_shell_thumbnail_ext(ext)
}

/// Returns `true` when an RGBA jumbo (256x256) icon actually contains a small
/// legacy icon tucked into its top-left corner (typical for older Win32 apps
/// like Photoshop CS6 that lack a 256px resource).
#[cfg(any(windows, test))]
pub(crate) fn is_small_in_jumbo_corner(data: &ThumbnailData) -> bool {
    if data.width < 128 || data.height < 128 {
        return false;
    }
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let mut any_visible = false;
    for y in 0..data.height {
        let row_off = y * data.width * 4;
        for x in 0..data.width {
            let a = data.rgba[row_off + x * 4 + 3];
            if a > 8 {
                any_visible = true;
                if x > max_x {
                    max_x = x;
                }
                if y > max_y {
                    max_y = y;
                }
            }
        }
    }
    any_visible && max_x < data.width / 2 && max_y < data.height / 2
}

#[cfg(windows)]
static SHELL_ICON_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Extracts the native OS icon for `path` (including `.lnk` target icons).
///
/// - `large = false`: returns a 32x32 icon (`SHIL_LARGE`) suited for Details / Compact rows.
/// - `large = true`: returns a crisp 256x256 (`SHIL_JUMBO`) or 48x48 (`SHIL_EXTRALARGE`) icon
///   suited for Medium / Large / ExtraLarge icon grid views.
#[cfg(windows)]
pub fn load_shell_icon(path: &Path, large: bool) -> Option<ThumbnailData> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        load_shell_icon_inner(path, large)
    }))
    .ok()
    .flatten()
}

#[cfg(windows)]
fn unknown_file_icon_index() -> Option<i32> {
    use std::mem::size_of;
    use std::sync::OnceLock;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
    use windows_sys::Win32::UI::Shell::{
        SHGetFileInfoW, SHFILEINFOW, SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES,
    };

    static UNKNOWN_IDX: OnceLock<Option<i32>> = OnceLock::new();
    *UNKNOWN_IDX.get_or_init(|| {
        let probe: Vec<u16> = "file.__rdir_no_assoc_probe__\0".encode_utf16().collect();
        unsafe {
            let mut shfi: SHFILEINFOW = std::mem::zeroed();
            let res = SHGetFileInfoW(
                probe.as_ptr(),
                FILE_ATTRIBUTE_NORMAL,
                &mut shfi,
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_USEFILEATTRIBUTES | SHGFI_SYSICONINDEX,
            );
            if res != 0 {
                Some(shfi.iIcon)
            } else {
                None
            }
        }
    })
}

#[cfg(windows)]
fn is_safe_local_icon_target(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FindClose, FindFirstFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        WIN32_FIND_DATAW,
    };

    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    const CLOUD_MASK: u32 = FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    const IO_REPARSE_TAG_APPEXECLINK: u32 = 0x8000_001B;

    let ext_path = crate::ops::to_extended_path(path);
    let wide: Vec<u16> = ext_path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let mut data: WIN32_FIND_DATAW = std::mem::zeroed();
        let h = FindFirstFileW(wide.as_ptr(), &mut data);
        if h != windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            FindClose(h);
            let attrs = data.dwFileAttributes;
            if (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0 || (attrs & CLOUD_MASK) != 0 {
                return false;
            }
            if (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                return data.dwReserved0 == IO_REPARSE_TAG_APPEXECLINK;
            }
            return true;
        }
    }
    std::fs::symlink_metadata(&ext_path).is_ok_and(|meta| {
        !meta.file_type().is_symlink()
            && meta.is_file()
            && (meta.file_attributes() & CLOUD_MASK) == 0
    })
}

#[cfg(windows)]
fn has_remote_pattern_ci(text: &str) -> bool {
    let lower = text.to_ascii_lowercase().replace('/', "\\");
    if [
        r"\\",
        r"http:\\",
        r"https:\\",
        r"ftp:\\",
        "file:",
        "dav:",
        "search-ms:",
        "ms-msdt:",
        "%logonserver%",
        "%homeshare%",
        "%userdnsdomain%",
    ]
    .iter()
    .any(|p| lower.contains(p))
    {
        return true;
    }
    // Reject unknown env-var path prefixes (e.g. %EVIL%\...) while allowing built-in local roots.
    let scrubbed = lower
        .replace(r"%systemroot%\", "")
        .replace(r"%windir%\", "")
        .replace(r"%programfiles%\", "")
        .replace(r"%programfiles(x86)%\", "");
    if scrubbed.contains(r"%\") {
        return true;
    }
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
            let pat = format!("{}:\\", (b'a' + i) as char);
            if lower.contains(&pat) {
                return true;
            }
        }
    }
    false
}

#[cfg(windows)]
pub(crate) fn desktop_ini_has_safe_local_icon(dir: &Path) -> bool {
    use std::fs::File;
    use std::io::Read;

    const MAX_INI_BYTES: u64 = 32 * 1024;
    if crate::platform::is_network_drive_path(dir)
        || crate::ops::ensure_no_symlink_components(dir).is_err()
    {
        return false;
    }
    let ini_path = crate::ops::to_extended_path(&dir.join("desktop.ini"));
    let Ok(meta) = crate::preview::is_safe_local_regular_file(&ini_path) else {
        return false;
    };
    if meta.len() == 0 || meta.len() > MAX_INI_BYTES {
        return false;
    }
    let Ok(mut f) = File::open(&ini_path) else {
        return false;
    };
    let mut buf = Vec::with_capacity((meta.len() as usize).min(4096));
    if f.by_ref()
        .take(MAX_INI_BYTES + 1)
        .read_to_end(&mut buf)
        .is_err()
        || (buf.len() as u64) > MAX_INI_BYTES
    {
        return false;
    }
    let Some(text) = crate::preview::decode_text_bytes(&buf, false) else {
        return false;
    };
    if has_remote_pattern_ci(&text) {
        return false;
    }
    text.lines().any(|line| {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with('#') {
            return false;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            !val.is_empty() && matches!(key.as_str(), "iconresource" | "iconfile" | "clsid")
        } else {
            false
        }
    })
}

#[cfg(windows)]
pub(crate) fn url_shortcut_has_safe_local_icon(path: &Path) -> bool {
    use std::fs::File;
    use std::io::Read;

    const MAX_URL_BYTES: u64 = 32 * 1024;
    if crate::platform::is_network_drive_path(path)
        || path
            .parent()
            .is_some_and(|p| crate::ops::ensure_no_symlink_components(p).is_err())
    {
        return false;
    }
    let ext_path = crate::ops::to_extended_path(path);
    let Ok(meta) = crate::preview::is_safe_local_regular_file(&ext_path) else {
        return false;
    };
    if meta.len() == 0 || meta.len() > MAX_URL_BYTES {
        return false;
    }
    let Ok(mut f) = File::open(&ext_path) else {
        return false;
    };
    let mut buf = Vec::with_capacity((meta.len() as usize).min(4096));
    if f.by_ref()
        .take(MAX_URL_BYTES + 1)
        .read_to_end(&mut buf)
        .is_err()
        || (buf.len() as u64) > MAX_URL_BYTES
    {
        return false;
    }
    let Some(text) = crate::preview::decode_text_bytes(&buf, false) else {
        return false;
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim().eq_ignore_ascii_case("iconfile") {
                let raw_val = v.trim().trim_matches('"');
                if raw_val.is_empty() || has_remote_pattern_ci(raw_val) {
                    return false;
                }
                let val_lower = raw_val.to_ascii_lowercase().replace('/', "\\");
                let bytes = val_lower.as_bytes();
                let starts_local_drive = bytes.len() >= 3
                    && bytes[0].is_ascii_alphabetic()
                    && bytes[1] == b':'
                    && bytes[2] == b'\\';
                let starts_safe_env = val_lower.starts_with(r"%systemroot%\")
                    || val_lower.starts_with(r"%windir%\")
                    || val_lower.starts_with(r"%programfiles%\")
                    || val_lower.starts_with(r"%programfiles(x86)%\");
                if (starts_local_drive || starts_safe_env)
                    && !crate::platform::is_network_drive_path(Path::new(raw_val))
                {
                    return true;
                }
                return false;
            }
        }
    }
    false
}

#[cfg(windows)]
fn load_shell_factory_icon(path: &Path, dim: u32) -> Option<ThumbnailData> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null_mut;

    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{SIZE, S_FALSE, S_OK};
    use windows_sys::Win32::Graphics::Gdi::HBITMAP;
    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows_sys::Win32::UI::Shell::{
        SHCreateItemFromParsingName, SIIGBF, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
    };

    const IID_ISHELLITEMIMAGEFACTORY: GUID =
        GUID::from_u128(0xbcc18b79_ba16_442f_80c4_8a59c30c463b);

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    struct ComObjGuard(*mut c_void);
    impl Drop for ComObjGuard {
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

    // Intentionally do NOT hold SHELL_ICON_LOCK so factory extraction stays concurrent.
    let hr = unsafe {
        CoInitializeEx(
            null_mut(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    };
    let _com = ComGuard(hr == S_OK || hr == S_FALSE);

    let normalized = crate::platform::normalize_shell_path(path);
    let path_w: Vec<u16> = normalized
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut factory_ptr: *mut c_void = null_mut();
    let create_hr = unsafe {
        SHCreateItemFromParsingName(
            path_w.as_ptr(),
            null_mut(),
            &IID_ISHELLITEMIMAGEFACTORY,
            &mut factory_ptr,
        )
    };
    if create_hr != S_OK || factory_ptr.is_null() {
        return None;
    }
    let factory = ComObjGuard(factory_ptr);

    let px = dim.clamp(16, 256) as i32;
    let size = SIZE { cx: px, cy: px };
    let flags: SIIGBF = SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK;

    let mut hbm: HBITMAP = null_mut();
    let get_hr = unsafe {
        let vtbl = *(factory.0 as *const *const usize);
        if vtbl.is_null() {
            return None;
        }
        let get_image_ptr = *vtbl.add(3);
        if get_image_ptr == 0 {
            return None;
        }
        let get_image: unsafe extern "system" fn(*mut c_void, SIZE, SIIGBF, *mut HBITMAP) -> i32 =
            std::mem::transmute(get_image_ptr);
        get_image(factory.0, size, flags, &mut hbm)
    };
    if get_hr != S_OK || hbm.is_null() {
        if !hbm.is_null() {
            unsafe {
                windows_sys::Win32::Graphics::Gdi::DeleteObject(hbm);
            }
        }
        return None;
    }

    let mut data = hbitmap_to_rgba(hbm, true)?;
    let cap = dim.saturating_mul(2);
    if cap > 0 && (data.width as u32 > cap || data.height as u32 > cap) {
        let img = image::RgbaImage::from_raw(data.width as u32, data.height as u32, data.rgba)?;
        let thumb = image::DynamicImage::ImageRgba8(img).thumbnail(dim, dim);
        let rgba = thumb.to_rgba8();
        data = ThumbnailData {
            width: rgba.width() as usize,
            height: rgba.height() as usize,
            rgba: rgba.into_raw(),
        };
    }
    Some(data)
}

#[cfg(windows)]
fn load_shell_icon_inner(path: &Path, large: bool) -> Option<ThumbnailData> {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};

    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{S_FALSE, S_OK};
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows_sys::Win32::UI::Shell::{
        SHGetFileInfoW, SHGetImageList, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON,
        SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES, SHIL_EXTRALARGE, SHIL_JUMBO, SHIL_LARGE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::HICON;

    const IID_IIMAGELIST: GUID = GUID::from_u128(0x46eb5926_582e_4017_9fdf_e8998daa0950);
    const ILD_TRANSPARENT: u32 = 0x0000_0001;

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    let dim: u32 = if large { 128 } else { 32 };
    let is_net = crate::platform::is_network_drive_path(path);
    let ancestor_ok = path
        .parent()
        .is_none_or(|p| crate::ops::ensure_no_symlink_components(p).is_ok());

    // Branch 1: Verified local folders with safe desktop.ini custom icon definitions.
    if !is_net && ancestor_ok {
        let ext_path = crate::ops::to_extended_path(path);
        if let Ok(meta) = std::fs::symlink_metadata(&ext_path) {
            if meta.is_dir() {
                if !meta.file_type().is_symlink() && desktop_ini_has_safe_local_icon(path) {
                    return load_shell_factory_icon(path, dim);
                }
                return None;
            }
        }
    }

    let ext_lower = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();

    // Branch 2: Render authentic embedded image for safe local `.ico` files.
    if ext_lower == "ico"
        && ancestor_ok
        && !is_net
        && crate::preview::is_safe_local_regular_file(&crate::ops::to_extended_path(path)).is_ok()
    {
        if let Some(thumb) = crate::preview::load_thumbnail(path, dim) {
            return Some(thumb);
        }
    }

    let is_per_file = is_per_file_icon_ext(&ext_lower);
    let is_shortcut = crate::platform::is_shortcut_ext(&ext_lower);
    let skip_live_probe = !is_per_file
        || !ancestor_ok
        || is_net
        || !is_safe_local_icon_target(path)
        || (is_shortcut
            && !(ext_lower == "url" && url_shortcut_has_safe_local_icon(path))
            && (crate::platform::has_internet_motw(path)
                || crate::platform::shortcut_has_remote_reference(path)));

    // Branch 3: Try IShellItemImageFactory(SIIGBF_ICONONLY) first for safe local per-file icons
    // (gives authentic Windows 11 logos for notepad.exe, Store/UWP .lnk, .exe, .msi, .msix, etc.).
    if !skip_live_probe {
        if let Some(data) = load_shell_factory_icon(path, dim) {
            return Some(data);
        }
    }

    // Serialize Shell/COM image-list icon extraction so parallel worker threads don't contend
    // on the Windows shell image list cache; drop guard before CPU image resizing.
    let shell_guard = SHELL_ICON_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let hr = unsafe {
        CoInitializeEx(
            null_mut(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    };
    let _com = ComGuard(hr == S_OK || hr == S_FALSE);

    let get_imagelist_icon = |shil: i32, icon_idx: i32| -> Option<HICON> {
        unsafe {
            let mut ilist_ptr: *mut c_void = null_mut();
            let hr = SHGetImageList(shil, &IID_IIMAGELIST, &mut ilist_ptr);
            if hr != S_OK || ilist_ptr.is_null() {
                return None;
            }
            struct IListGuard(*mut c_void);
            impl Drop for IListGuard {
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
            let _guard = IListGuard(ilist_ptr);
            // IImageList inherits IUnknown (slots 0..=2); slot 10 is GetIcon.
            let vtbl = *(ilist_ptr as *const *const usize);
            if vtbl.is_null() {
                return None;
            }
            let get_icon_ptr = *vtbl.add(10);
            if get_icon_ptr == 0 {
                return None;
            }
            let get_icon: unsafe extern "system" fn(*mut c_void, i32, u32, *mut HICON) -> i32 =
                std::mem::transmute(get_icon_ptr);

            let mut hicon: HICON = null_mut();
            let res = get_icon(ilist_ptr, icon_idx, ILD_TRANSPARENT, &mut hicon);

            if res == S_OK && !hicon.is_null() {
                Some(hicon)
            } else {
                None
            }
        }
    };

    let fetch_from_imagelist = |icon_idx: i32| -> Option<(ThumbnailData, bool)> {
        if !large {
            if let Some(hicon) = get_imagelist_icon(SHIL_LARGE as i32, icon_idx) {
                if let Some(data) = hicon_to_rgba(hicon) {
                    return Some((data, false));
                }
            }
            return None;
        }
        if let Some(hicon) = get_imagelist_icon(SHIL_JUMBO as i32, icon_idx) {
            if let Some(data) = hicon_to_rgba(hicon) {
                if !is_small_in_jumbo_corner(&data) {
                    let needs_downscale = data.width > 128 || data.height > 128;
                    return Some((data, needs_downscale));
                }
            }
        }
        if let Some(hicon) = get_imagelist_icon(SHIL_EXTRALARGE as i32, icon_idx) {
            if let Some(data) = hicon_to_rgba(hicon) {
                return Some((data, false));
            }
        }
        if let Some(hicon) = get_imagelist_icon(SHIL_LARGE as i32, icon_idx) {
            if let Some(data) = hicon_to_rgba(hicon) {
                return Some((data, false));
            }
        }
        None
    };

    let finalize_resize = |data: ThumbnailData, needs_resize: bool| -> Option<ThumbnailData> {
        if !needs_resize {
            return Some(data);
        }
        let img = image::RgbaImage::from_raw(data.width as u32, data.height as u32, data.rgba)?;
        let thumb = image::DynamicImage::ImageRgba8(img).thumbnail(128, 128);
        let rgba = thumb.to_rgba8();
        Some(ThumbnailData {
            width: rgba.width() as usize,
            height: rgba.height() as usize,
            rgba: rgba.into_raw(),
        })
    };

    // Branch 4: Extension-associated icon lookup without touching the file content on disk.
    if skip_live_probe {
        let fake_name = if ext_lower.is_empty() {
            String::from("file")
        } else {
            format!("file.{ext_lower}")
        };
        let fake_w: Vec<u16> = fake_name.encode_utf16().chain(std::iter::once(0)).collect();
        let icon_idx = unsafe {
            let mut shfi: SHFILEINFOW = std::mem::zeroed();
            let res = SHGetFileInfoW(
                fake_w.as_ptr(),
                FILE_ATTRIBUTE_NORMAL,
                &mut shfi,
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_USEFILEATTRIBUTES | SHGFI_SYSICONINDEX,
            );
            if res == 0 {
                return None;
            }
            shfi.iIcon
        };
        // Skip Windows' generic blank white paper icon so RDir paints its colorful Fluent emblem.
        if unknown_file_icon_index() == Some(icon_idx) {
            return None;
        }
        if large {
            let mut jumbo_ok = false;
            if let Some(hicon) = get_imagelist_icon(SHIL_JUMBO as i32, icon_idx) {
                if let Some(data) = hicon_to_rgba(hicon) {
                    if !is_small_in_jumbo_corner(&data) {
                        let needs_downscale = data.width > 128 || data.height > 128;
                        drop(shell_guard);
                        return finalize_resize(data, needs_downscale);
                    }
                    jumbo_ok = true;
                }
            }
            // If jumbo had only a tiny top-left icon (e.g. .js/.msi), try IShellItemImageFactory on
            // safe local non-shortcut files before falling back to SHIL_EXTRALARGE (48x48).
            if jumbo_ok
                && !is_net
                && ancestor_ok
                && !is_shortcut
                && crate::preview::is_safe_local_regular_file(&crate::ops::to_extended_path(path))
                    .is_ok()
            {
                drop(shell_guard);
                if let Some(data) = load_shell_factory_icon(path, 128) {
                    return Some(data);
                }
                let _guard2 = SHELL_ICON_LOCK.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(hicon) = get_imagelist_icon(SHIL_EXTRALARGE as i32, icon_idx) {
                    if let Some(data) = hicon_to_rgba(hicon) {
                        return Some(data);
                    }
                }
                if let Some(hicon) = get_imagelist_icon(SHIL_LARGE as i32, icon_idx) {
                    if let Some(data) = hicon_to_rgba(hicon) {
                        return Some(data);
                    }
                }
                return None;
            }
        }
        if let Some((data, needs_resize)) = fetch_from_imagelist(icon_idx) {
            drop(shell_guard);
            return finalize_resize(data, needs_resize);
        }
        let icon_res = unsafe {
            let mut shfi: SHFILEINFOW = std::mem::zeroed();
            let res = SHGetFileInfoW(
                fake_w.as_ptr(),
                FILE_ATTRIBUTE_NORMAL,
                &mut shfi,
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_USEFILEATTRIBUTES | SHGFI_ICON | SHGFI_LARGEICON,
            );
            if res != 0 && !shfi.hIcon.is_null() {
                hicon_to_rgba(shfi.hIcon)
            } else {
                None
            }
        };
        drop(shell_guard);
        return icon_res;
    }

    let normalized = crate::platform::normalize_shell_path(path);
    let path_w: Vec<u16> = normalized
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let fallback_large = || -> Option<ThumbnailData> {
        unsafe {
            let mut shfi: SHFILEINFOW = std::mem::zeroed();
            let res = SHGetFileInfoW(
                path_w.as_ptr(),
                0,
                &mut shfi,
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_LARGEICON,
            );
            if res != 0 && !shfi.hIcon.is_null() {
                hicon_to_rgba(shfi.hIcon)
            } else {
                None
            }
        }
    };

    let icon_idx = unsafe {
        let mut shfi: SHFILEINFOW = std::mem::zeroed();
        let res = SHGetFileInfoW(
            path_w.as_ptr(),
            0,
            &mut shfi,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_SYSICONINDEX,
        );
        if res == 0 {
            return fallback_large();
        }
        shfi.iIcon
    };
    if unknown_file_icon_index() == Some(icon_idx) {
        return None;
    }

    if let Some((data, needs_resize)) = fetch_from_imagelist(icon_idx) {
        drop(shell_guard);
        return finalize_resize(data, needs_resize);
    }

    let _ = null::<u16>();
    fallback_large()
}

/// Extracts an authentic OS thumbnail (e.g. video frame, PDF page, HEIC/RAW photo, album art)
/// via Windows `IShellItemImageFactory::GetImage` with `SIIGBF_THUMBNAILONLY`.
///
/// Strictly refuses non-allowlisted extensions, UNC/network drives, symlinks/junctions,
/// special devices, and OneDrive cloud-only placeholders.
#[cfg(windows)]
pub fn load_shell_thumbnail(path: &Path, max_dim: u32) -> Option<ThumbnailData> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        load_shell_thumbnail_inner(path, max_dim)
    }))
    .ok()
    .flatten()
}

#[cfg(windows)]
fn load_shell_thumbnail_inner(path: &Path, max_dim: u32) -> Option<ThumbnailData> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null_mut;

    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{SIZE, S_FALSE, S_OK};
    use windows_sys::Win32::Graphics::Gdi::HBITMAP;
    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows_sys::Win32::UI::Shell::{
        SHCreateItemFromParsingName, SIIGBF, SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY,
    };

    const IID_ISHELLITEMIMAGEFACTORY: GUID =
        GUID::from_u128(0xbcc18b79_ba16_442f_80c4_8a59c30c463b);

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    struct ComObjGuard(*mut c_void);
    impl Drop for ComObjGuard {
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

    // Security & safety gates before touching any Windows Shell COM handler.
    let ext_lower = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if !is_shell_thumbnail_ext(&ext_lower) {
        return None;
    }
    if crate::platform::is_unc_path(path) || crate::platform::is_network_drive_path(path) {
        return None;
    }
    if let Some(parent) = path.parent() {
        crate::ops::ensure_no_symlink_components(parent).ok()?;
    }
    if crate::preview::is_safe_local_regular_file(&crate::ops::to_extended_path(path)).is_err() {
        return None;
    }

    // Intentionally do NOT acquire SHELL_ICON_LOCK so slow video frame decoding on the
    // thumbnail worker pool never blocks fast shell icon extraction on the icon pool.
    let hr = unsafe {
        CoInitializeEx(
            null_mut(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    };
    let _com = ComGuard(hr == S_OK || hr == S_FALSE);

    let normalized = crate::platform::normalize_shell_path(path);
    let path_w: Vec<u16> = normalized
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut factory_ptr: *mut c_void = null_mut();
    let create_hr = unsafe {
        SHCreateItemFromParsingName(
            path_w.as_ptr(),
            null_mut(),
            &IID_ISHELLITEMIMAGEFACTORY,
            &mut factory_ptr,
        )
    };
    if create_hr != S_OK || factory_ptr.is_null() {
        return None;
    }
    let factory = ComObjGuard(factory_ptr);

    let dim = max_dim.clamp(48, 512) as i32;
    let size = SIZE { cx: dim, cy: dim };
    let flags: SIIGBF = SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK;

    let mut hbm: HBITMAP = null_mut();
    let get_hr = unsafe {
        let vtbl = *(factory.0 as *const *const usize);
        if vtbl.is_null() {
            return None;
        }
        // IShellItemImageFactory inherits IUnknown (slots 0..=2); slot 3 is GetImage.
        let get_image_ptr = *vtbl.add(3);
        if get_image_ptr == 0 {
            return None;
        }
        let get_image: unsafe extern "system" fn(*mut c_void, SIZE, SIIGBF, *mut HBITMAP) -> i32 =
            std::mem::transmute(get_image_ptr);
        get_image(factory.0, size, flags, &mut hbm)
    };
    if get_hr != S_OK || hbm.is_null() {
        if !hbm.is_null() {
            unsafe {
                windows_sys::Win32::Graphics::Gdi::DeleteObject(hbm);
            }
        }
        return None;
    }

    let mut data = hbitmap_to_rgba(hbm, true)?;
    let cap = max_dim.saturating_mul(2);
    if cap > 0 && (data.width as u32 > cap || data.height as u32 > cap) {
        let img = image::RgbaImage::from_raw(data.width as u32, data.height as u32, data.rgba)?;
        let thumb = image::DynamicImage::ImageRgba8(img).thumbnail(max_dim, max_dim);
        let rgba = thumb.to_rgba8();
        data = ThumbnailData {
            width: rgba.width() as usize,
            height: rgba.height() as usize,
            rgba: rgba.into_raw(),
        };
    }
    Some(data)
}

#[cfg(windows)]
fn read_hbitmap_rgba_raw(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    hbm: windows_sys::Win32::Graphics::Gdi::HBITMAP,
    max_side: u32,
) -> Option<(
    usize,
    usize,
    Vec<u8>,
    bool,
    windows_sys::Win32::Graphics::Gdi::BITMAPINFO,
)> {
    use std::ffi::c_void;
    use std::mem::size_of;
    use windows_sys::Win32::Graphics::Gdi::{
        GetDIBits, GetObjectW, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };

    let mut bm: BITMAP = unsafe { std::mem::zeroed() };
    if unsafe {
        GetObjectW(
            hbm,
            size_of::<BITMAP>() as i32,
            &mut bm as *mut _ as *mut c_void,
        )
    } == 0
    {
        return None;
    }

    let width_i = bm.bmWidth;
    let height_u = bm.bmHeight.unsigned_abs();
    if width_i <= 0 || width_i as u32 > max_side || height_u == 0 || height_u > max_side {
        return None;
    }
    let width = width_i as u32;
    let height = height_u;
    let pixel_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))?;

    let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bmi.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width_i,
        biHeight: -(height as i32), // top-down
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        biSizeImage: 0,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };

    let mut pixels = vec![0u8; pixel_bytes];
    let rows = unsafe {
        GetDIBits(
            hdc,
            hbm,
            0,
            height,
            pixels.as_mut_ptr() as *mut c_void,
            &mut bmi,
            DIB_RGB_COLORS,
        )
    };
    if rows == 0 {
        return None;
    }

    // BGRA -> RGBA and track whether alpha channel is populated.
    let mut any_alpha = false;
    for chunk in pixels.as_chunks_mut::<4>().0 {
        chunk.swap(0, 2);
        if chunk[3] != 0 {
            any_alpha = true;
        }
    }

    Some((width as usize, height as usize, pixels, any_alpha, bmi))
}

#[cfg(windows)]
fn hbitmap_to_rgba(
    hbm: windows_sys::Win32::Graphics::Gdi::HBITMAP,
    unpremultiply_alpha: bool,
) -> Option<ThumbnailData> {
    use std::ptr::null_mut;
    use windows_sys::Win32::Graphics::Gdi::{DeleteObject, GetDC, ReleaseDC};

    struct BitmapGuard(windows_sys::Win32::Graphics::Gdi::HBITMAP);
    impl Drop for BitmapGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { DeleteObject(self.0) };
            }
        }
    }

    struct DcGuard(windows_sys::Win32::Graphics::Gdi::HDC);
    impl Drop for DcGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { ReleaseDC(null_mut(), self.0) };
            }
        }
    }

    let _bmp = BitmapGuard(hbm);
    let hdc = unsafe { GetDC(null_mut()) };
    if hdc.is_null() {
        return None;
    }
    let _dc = DcGuard(hdc);

    let (width, height, mut pixels, any_alpha, _bmi) = read_hbitmap_rgba_raw(hdc, hbm, 2048)?;
    // Video thumbnails from IShellItemImageFactory frequently leave alpha == 0 for every pixel.
    if !any_alpha {
        for chunk in pixels.as_chunks_mut::<4>().0 {
            chunk[3] = 255;
        }
    } else if unpremultiply_alpha {
        for chunk in pixels.as_chunks_mut::<4>().0 {
            let a = chunk[3];
            if a > 0 && a < 255 {
                let a32 = a as u32;
                chunk[0] = ((chunk[0] as u32 * 255 + a32 / 2) / a32).min(255) as u8;
                chunk[1] = ((chunk[1] as u32 * 255 + a32 / 2) / a32).min(255) as u8;
                chunk[2] = ((chunk[2] as u32 * 255 + a32 / 2) / a32).min(255) as u8;
            }
        }
    }

    Some(ThumbnailData {
        width,
        height,
        rgba: pixels,
    })
}

#[cfg(windows)]
fn hicon_to_rgba(
    hicon: windows_sys::Win32::UI::WindowsAndMessaging::HICON,
) -> Option<ThumbnailData> {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    use windows_sys::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, ReleaseDC, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};

    struct IconGuard(windows_sys::Win32::UI::WindowsAndMessaging::HICON);
    impl Drop for IconGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { DestroyIcon(self.0) };
            }
        }
    }

    struct BitmapGuard(windows_sys::Win32::Graphics::Gdi::HBITMAP);
    impl Drop for BitmapGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { DeleteObject(self.0) };
            }
        }
    }

    struct DcGuard(windows_sys::Win32::Graphics::Gdi::HDC);
    impl Drop for DcGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { ReleaseDC(null_mut(), self.0) };
            }
        }
    }

    let _icon = IconGuard(hicon);

    let mut ii: ICONINFO = unsafe { std::mem::zeroed() };
    if unsafe { GetIconInfo(hicon, &mut ii) } == 0 {
        return None;
    }
    let _color = BitmapGuard(ii.hbmColor);
    let _mask = BitmapGuard(ii.hbmMask);

    let hdc = unsafe { GetDC(null_mut()) };
    if hdc.is_null() {
        return None;
    }
    let _dc = DcGuard(hdc);

    // Handle monochrome icons (hbmColor == NULL; hbmMask is double-height AND + XOR).
    if ii.hbmColor.is_null() {
        if ii.hbmMask.is_null() {
            return None;
        }
        let (mw, mh, mask_raw, _, _) = read_hbitmap_rgba_raw(hdc, ii.hbmMask, 1024)?;
        let out_h = mh / 2;
        if mw == 0 || out_h == 0 {
            return None;
        }
        let half = mw.checked_mul(out_h)?.checked_mul(4)?;
        let and_plane = mask_raw.get(..half)?;
        let xor_plane = mask_raw.get(half..half.checked_mul(2)?)?;
        let mut rgba = vec![0u8; half];
        for ((dst, a_px), x_px) in rgba
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(and_plane.as_chunks::<4>().0.iter())
            .zip(xor_plane.as_chunks::<4>().0.iter())
        {
            let and_white = a_px[2] > 127;
            let xor_white = x_px[2] > 127;
            match (and_white, xor_white) {
                (true, false) => *dst = [0, 0, 0, 0],
                (false, false) => *dst = [0, 0, 0, 255],
                (false, true) => *dst = [255, 255, 255, 255],
                (true, true) => *dst = [128, 128, 128, 255],
            }
        }
        return Some(ThumbnailData {
            width: mw,
            height: out_h,
            rgba,
        });
    }

    let (width, height, mut pixels, any_alpha, mut bmi) =
        read_hbitmap_rgba_raw(hdc, ii.hbmColor, 1024)?;

    // Legacy 24-bit icons leave alpha all zeros; reconstruct alpha from the AND mask bitmap.
    if !any_alpha {
        if !ii.hbmMask.is_null() {
            let mut mbm: windows_sys::Win32::Graphics::Gdi::BITMAP = unsafe { std::mem::zeroed() };
            let mask_dims_ok = unsafe {
                windows_sys::Win32::Graphics::Gdi::GetObjectW(
                    ii.hbmMask,
                    std::mem::size_of::<windows_sys::Win32::Graphics::Gdi::BITMAP>() as i32,
                    &mut mbm as *mut _ as *mut c_void,
                ) != 0
            } && mbm.bmWidth as usize == width
                && mbm.bmHeight.unsigned_abs() as usize == height;
            let mut mask_pixels = vec![0u8; pixels.len()];
            let mask_rows = if mask_dims_ok {
                unsafe {
                    GetDIBits(
                        hdc,
                        ii.hbmMask,
                        0,
                        height as u32,
                        mask_pixels.as_mut_ptr() as *mut c_void,
                        &mut bmi,
                        DIB_RGB_COLORS,
                    )
                }
            } else {
                0
            };
            if mask_rows != 0 {
                for (dst, m) in pixels
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(mask_pixels.as_chunks::<4>().0.iter())
                {
                    dst[3] = if m[2] == 0 { 255 } else { 0 };
                }
            } else {
                for chunk in pixels.as_chunks_mut::<4>().0 {
                    chunk[3] = 255;
                }
            }
        } else {
            for chunk in pixels.as_chunks_mut::<4>().0 {
                chunk[3] = 255;
            }
        }
    }

    Some(ThumbnailData {
        width,
        height,
        rgba: pixels,
    })
}

#[cfg(not(windows))]
pub fn load_shell_icon(_path: &Path, _large: bool) -> Option<ThumbnailData> {
    None
}

#[cfg(not(windows))]
pub fn load_shell_thumbnail(_path: &Path, _max_dim: u32) -> Option<ThumbnailData> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_top_left_small_in_jumbo_canvas() {
        let mut small_corner = ThumbnailData {
            width: 256,
            height: 256,
            rgba: vec![0u8; 256 * 256 * 4],
        };
        for y in 0..48 {
            for x in 0..48 {
                let idx = (y * 256 + x) * 4;
                small_corner.rgba[idx + 3] = 255;
            }
        }
        assert!(is_small_in_jumbo_corner(&small_corner));

        let mut full_jumbo = ThumbnailData {
            width: 256,
            height: 256,
            rgba: vec![0u8; 256 * 256 * 4],
        };
        for y in 16..240 {
            for x in 16..240 {
                let idx = (y * 256 + x) * 4;
                full_jumbo.rgba[idx + 3] = 255;
            }
        }
        assert!(!is_small_in_jumbo_corner(&full_jumbo));
    }

    #[cfg(windows)]
    #[test]
    fn extracts_shell_icon_for_windows_executable() {
        let notepad = Path::new(r"C:\Windows\notepad.exe");
        let small = load_shell_icon(notepad, false).expect("small shell icon should load");
        assert!(small.width > 0 && small.height > 0);
        assert!(small.rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0));

        let large = load_shell_icon(notepad, true).expect("large shell icon should load");
        assert!(large.width > 0 && large.height > 0);
        assert!(large.rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0));
    }

    #[cfg(windows)]
    #[test]
    fn load_shell_icon_returns_none_for_unassociated_extension() {
        let dummy = Path::new(r"C:\dummy.rdir_definitely_unassociated_ext_999");
        assert!(
            load_shell_icon(dummy, true).is_none(),
            "unassociated extension should return None instead of generic white paper"
        );
        let notepad = Path::new(r"C:\Windows\notepad.exe");
        assert!(load_shell_icon(notepad, true).is_some());
    }

    #[cfg(windows)]
    #[test]
    fn load_shell_thumbnail_rejects_unc_and_fast_image_and_unknown_ext() {
        use std::time::{SystemTime, UNIX_EPOCH};

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_shthumb_{nanos}"));
        std::fs::create_dir_all(&root).unwrap();

        let png = root.join("sample.png");
        let img = image::RgbaImage::from_pixel(64, 64, image::Rgba([40, 140, 240, 255]));
        img.save(&png).unwrap();

        let txt = root.join("note.txt");
        std::fs::write(&txt, "hello").unwrap();

        let lnk = root.join("fake.lnk");
        std::fs::write(&lnk, b"not a real lnk").unwrap();

        assert!(
            load_shell_thumbnail(&png, 128).is_none(),
            "fast image formats must stay on the bounded pure-Rust decoder"
        );
        assert!(load_shell_thumbnail(Path::new(r"\\evil-server\share\a.mp4"), 128).is_none());
        assert!(load_shell_thumbnail(&txt, 128).is_none());
        assert!(load_shell_thumbnail(&lnk, 128).is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ts_is_not_classified_as_shell_thumbnail_ext() {
        assert!(!is_shell_thumbnail_ext("ts"));
        assert!(!is_thumbnail_ext("ts"));
        assert!(is_shell_thumbnail_ext("mp4"));
        assert!(is_shell_thumbnail_ext("mkv"));
    }

    #[test]
    fn per_file_icon_ext_matches_expected_set() {
        for ext in [
            "exe", "msi", "msix", "appx", "ico", "lnk", "url", "cpl", "scr",
        ] {
            assert!(is_per_file_icon_ext(ext), "expected {ext}");
        }
        for ext in ["txt", "pdf", "docx", "png", "rs"] {
            assert!(!is_per_file_icon_ext(ext), "unexpected {ext}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn load_shell_icon_renders_real_ico_and_gates_desktop_ini_and_url() {
        use std::time::{SystemTime, UNIX_EPOCH};

        let ico_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("rdir-app")
            .join("rdir.ico");
        let ico_small = load_shell_icon(&ico_path, false).expect("small ico should load");
        let ico_large = load_shell_icon(&ico_path, true).expect("large ico should load");
        assert!(ico_small.width > 0 && ico_small.height > 0);
        assert!(ico_large.width > 0 && ico_large.height > 0);
        let generic_png = load_shell_icon(Path::new(r"C:\nonexistent\sample.png"), true);
        if let Some(png_icon) = generic_png {
            assert_ne!(ico_large.rgba, png_icon.rgba);
        }

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_icon_gate_{nanos}"));
        let good_dir = root.join("good_folder");
        let bad_unc_dir = root.join("bad_unc_folder");
        let bad_http_dir = root.join("bad_http_folder");
        std::fs::create_dir_all(&good_dir).unwrap();
        std::fs::create_dir_all(&bad_unc_dir).unwrap();
        std::fs::create_dir_all(&bad_http_dir).unwrap();

        std::fs::write(
            good_dir.join("desktop.ini"),
            "[.ShellClassInfo]\r\nIconResource=%SystemRoot%\\system32\\imageres.dll,-183\r\n",
        )
        .unwrap();
        std::fs::write(
            bad_unc_dir.join("desktop.ini"),
            "[.ShellClassInfo]\r\nIconFile=\\\\evil\\share\\a.ico\r\nIconIndex=0\r\n",
        )
        .unwrap();
        std::fs::write(
            bad_http_dir.join("desktop.ini"),
            "[.ShellClassInfo]\r\nIconResource=https://evil/a.ico,0\r\n",
        )
        .unwrap();
        assert!(desktop_ini_has_safe_local_icon(&good_dir));
        assert!(!desktop_ini_has_safe_local_icon(&bad_unc_dir));
        assert!(!desktop_ini_has_safe_local_icon(&bad_http_dir));

        let good_url = root.join("good.url");
        let bad_unc_url = root.join("bad_unc.url");
        let bad_http_url = root.join("bad_http.url");
        std::fs::write(
            &good_url,
            "[InternetShortcut]\r\nURL=https://example.com\r\nIconFile=C:\\Windows\\notepad.exe\r\nIconIndex=0\r\n",
        )
        .unwrap();
        std::fs::write(
            &bad_unc_url,
            "[InternetShortcut]\r\nURL=https://example.com\r\nIconFile=\\\\evil\\share\\a.ico\r\n",
        )
        .unwrap();
        std::fs::write(
            &bad_http_url,
            "[InternetShortcut]\r\nURL=https://example.com\r\nIconFile=https://evil/a.ico\r\n",
        )
        .unwrap();
        assert!(url_shortcut_has_safe_local_icon(&good_url));
        assert!(!url_shortcut_has_safe_local_icon(&bad_unc_url));
        assert!(!url_shortcut_has_safe_local_icon(&bad_http_url));

        let _ = std::fs::remove_dir_all(&root);
    }
}
