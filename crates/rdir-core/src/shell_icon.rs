use std::path::Path;

use crate::preview::ThumbnailData;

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

    // Serialize Shell/COM icon extraction so parallel worker threads don't contend
    // on the Windows shell image list cache.
    let _shell_guard = SHELL_ICON_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    // Never probe non-allowlisted extensions, remote UNC paths, or risky shortcuts live —
    // doing so can trigger outbound SMB requests and leak NTLM hashes without user interaction.
    let ext_lower = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let is_per_file_icon_ext = matches!(
        ext_lower.as_str(),
        "exe" | "ico" | "cur" | "ani" | "lnk" | "url"
    );
    let is_shortcut = matches!(ext_lower.as_str(), "lnk" | "url");
    let skip_live_probe = !is_per_file_icon_ext
        || crate::platform::is_unc_path(path)
        || (is_shortcut
            && (crate::platform::has_internet_motw(path)
                || crate::platform::is_removable_or_network_path(path)
                || crate::platform::shortcut_has_remote_reference(path)));
    if skip_live_probe {
        let fake_name = if ext_lower.is_empty() {
            String::from("file")
        } else {
            format!("file.{ext_lower}")
        };
        let fake_w: Vec<u16> = fake_name.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let mut shfi: SHFILEINFOW = std::mem::zeroed();
            let res = SHGetFileInfoW(
                fake_w.as_ptr(),
                FILE_ATTRIBUTE_NORMAL,
                &mut shfi,
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_USEFILEATTRIBUTES | SHGFI_ICON | SHGFI_LARGEICON,
            );
            return if res != 0 && !shfi.hIcon.is_null() {
                hicon_to_rgba(shfi.hIcon)
            } else {
                None
            };
        }
    }

    let normalized = crate::platform::normalize_shell_path(path);
    let path_w: Vec<u16> = normalized
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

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
            // IImageList inherits IUnknown (slots 0..=2), then:
            // 3=Add, 4=ReplaceIcon, 5=SetOverlayImage, 6=Replace, 7=AddMasked,
            // 8=Draw, 9=Remove, 10=GetIcon.
            let vtbl = *(ilist_ptr as *const *const usize);
            if vtbl.is_null() {
                return None;
            }
            let release_ptr = *vtbl.add(2);
            let get_icon_ptr = *vtbl.add(10);
            if release_ptr == 0 || get_icon_ptr == 0 {
                return None;
            }
            let get_icon: unsafe extern "system" fn(*mut c_void, i32, u32, *mut HICON) -> i32 =
                std::mem::transmute(get_icon_ptr);
            let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                std::mem::transmute(release_ptr);

            let mut hicon: HICON = null_mut();
            let res = get_icon(ilist_ptr, icon_idx, ILD_TRANSPARENT, &mut hicon);
            release(ilist_ptr);

            if res == S_OK && !hicon.is_null() {
                Some(hicon)
            } else {
                None
            }
        }
    };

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

    if !large {
        if let Some(hicon) = get_imagelist_icon(SHIL_LARGE as i32, icon_idx) {
            if let Some(data) = hicon_to_rgba(hicon) {
                return Some(data);
            }
        }
        return fallback_large();
    }

    if let Some(hicon) = get_imagelist_icon(SHIL_JUMBO as i32, icon_idx) {
        if let Some(data) = hicon_to_rgba(hicon) {
            if !is_small_in_jumbo_corner(&data) {
                return Some(data);
            }
        }
    }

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

    let _ = null::<u16>();
    fallback_large()
}

#[cfg(windows)]
fn hicon_to_rgba(
    hicon: windows_sys::Win32::UI::WindowsAndMessaging::HICON,
) -> Option<ThumbnailData> {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr::null_mut;

    use windows_sys::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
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

    if ii.hbmColor.is_null() {
        return None;
    }

    let mut bm: BITMAP = unsafe { std::mem::zeroed() };
    if unsafe {
        GetObjectW(
            ii.hbmColor,
            size_of::<BITMAP>() as i32,
            &mut bm as *mut _ as *mut c_void,
        )
    } == 0
    {
        return None;
    }

    let width_i = bm.bmWidth;
    let height_u = bm.bmHeight.unsigned_abs();
    if width_i <= 0 || width_i > 1024 || height_u == 0 || height_u > 1024 {
        return None;
    }
    let width = width_i as u32;
    let height = height_u;
    let pixel_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))?;

    let hdc = unsafe { GetDC(null_mut()) };
    if hdc.is_null() {
        return None;
    }
    let _dc = DcGuard(hdc);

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
            ii.hbmColor,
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

    // Legacy 24-bit icons leave alpha all zeros; reconstruct alpha from the AND mask bitmap.
    if !any_alpha && !ii.hbmMask.is_null() {
        let mut mask_pixels = vec![0u8; pixel_bytes];
        let mask_rows = unsafe {
            GetDIBits(
                hdc,
                ii.hbmMask,
                0,
                height,
                mask_pixels.as_mut_ptr() as *mut c_void,
                &mut bmi,
                DIB_RGB_COLORS,
            )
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
    }

    Some(ThumbnailData {
        width: width as usize,
        height: height as usize,
        rgba: pixels,
    })
}

#[cfg(not(windows))]
pub fn load_shell_icon(_path: &Path, _large: bool) -> Option<ThumbnailData> {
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
}
