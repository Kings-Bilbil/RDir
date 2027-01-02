use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveKind {
    Fixed,
    Removable,
    Network,
    Optical,
    RamDisk,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct DriveInfo {
    pub root: PathBuf,
    pub label: String,
    pub fs_name: String,
    pub kind: DriveKind,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

impl DriveInfo {
    pub fn display_name(&self) -> String {
        let root_str = self.root.to_string_lossy();
        let trimmed = root_str.trim_end_matches('\\');
        if self.label.is_empty() {
            if self.kind == DriveKind::Fixed && trimmed.len() == 2 && trimmed.ends_with(':') {
                format!("Local Disk ({trimmed})")
            } else {
                trimmed.to_string()
            }
        } else {
            format!("{} ({trimmed})", self.label)
        }
    }

    pub fn used_fraction(&self) -> f32 {
        if self.total_bytes == 0 {
            return 0.0;
        }
        let used = self.total_bytes.saturating_sub(self.free_bytes);
        (used as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32
    }
}

#[cfg(windows)]
pub fn list_drives() -> Vec<DriveInfo> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };
    use windows_sys::Win32::System::Diagnostics::Debug::{
        SetThreadErrorMode, SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX,
    };

    struct ErrorModeGuard(u32);
    impl Drop for ErrorModeGuard {
        fn drop(&mut self) {
            unsafe {
                let mut _ignored = 0u32;
                let _ = SetThreadErrorMode(self.0, &mut _ignored);
            }
        }
    }

    let mut old_mode = 0u32;
    let _err_guard = unsafe {
        if SetThreadErrorMode(
            SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX,
            &mut old_mode,
        ) != 0
        {
            Some(ErrorModeGuard(old_mode))
        } else {
            None
        }
    };

    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    const DRIVE_REMOTE: u32 = 4;
    const DRIVE_CDROM: u32 = 5;
    const DRIVE_RAMDISK: u32 = 6;

    fn utf16_buf_to_string(buf: &[u16]) -> String {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        OsString::from_wide(&buf[..len])
            .to_string_lossy()
            .into_owned()
    }

    let mut drives = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u8 {
        if (mask & (1u32 << i)) == 0 {
            continue;
        }
        let letter = (b'A' + i) as char;
        let root_str = format!("{letter}:\\");
        let wide_root: Vec<u16> = root_str.encode_utf16().chain(std::iter::once(0)).collect();

        let drive_type = unsafe { GetDriveTypeW(wide_root.as_ptr()) };
        let kind = match drive_type {
            DRIVE_REMOVABLE => DriveKind::Removable,
            DRIVE_FIXED => DriveKind::Fixed,
            DRIVE_REMOTE => DriveKind::Network,
            DRIVE_CDROM => DriveKind::Optical,
            DRIVE_RAMDISK => DriveKind::RamDisk,
            _ => DriveKind::Unknown,
        };

        // Avoid blocking network reconnect probes and optical media spin-ups during
        // background drive enumeration.
        let (label, fs_name, total_bytes, free_bytes) =
            if matches!(kind, DriveKind::Network | DriveKind::Optical) {
                (String::new(), String::new(), 0, 0)
            } else {
                let mut vol_name = [0u16; 261];
                let mut fs_buf = [0u16; 64];
                let vol_ok = unsafe {
                    GetVolumeInformationW(
                        wide_root.as_ptr(),
                        vol_name.as_mut_ptr(),
                        vol_name.len() as u32,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        fs_buf.as_mut_ptr(),
                        fs_buf.len() as u32,
                    )
                };

                let (label, fs_name) = if vol_ok != 0 {
                    (utf16_buf_to_string(&vol_name), utf16_buf_to_string(&fs_buf))
                } else {
                    (String::new(), String::new())
                };

                let mut free_avail: u64 = 0;
                let mut total_bytes: u64 = 0;
                let mut total_free: u64 = 0;
                let space_ok = unsafe {
                    GetDiskFreeSpaceExW(
                        wide_root.as_ptr(),
                        &mut free_avail,
                        &mut total_bytes,
                        &mut total_free,
                    )
                };

                if space_ok == 0 {
                    (label, fs_name, 0, 0)
                } else {
                    (label, fs_name, total_bytes, free_avail)
                }
            };

        drives.push(DriveInfo {
            root: PathBuf::from(root_str),
            label,
            fs_name,
            kind,
            total_bytes,
            free_bytes,
        });
    }
    drives
}

#[cfg(not(windows))]
pub fn list_drives() -> Vec<DriveInfo> {
    let mut drives = vec![DriveInfo {
        root: PathBuf::from("/"),
        label: String::from("Root"),
        fs_name: String::new(),
        kind: DriveKind::Fixed,
        total_bytes: 0,
        free_bytes: 0,
    }];
    for mount in ["/home", "/Volumes", "/mnt", "/media"] {
        let p = PathBuf::from(mount);
        if p.exists() {
            drives.push(DriveInfo {
                root: p,
                label: mount.trim_start_matches('/').to_string(),
                fs_name: String::new(),
                kind: DriveKind::Fixed,
                total_bytes: 0,
                free_bytes: 0,
            });
        }
    }
    drives
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_at_least_one_drive() {
        let drives = list_drives();
        assert!(!drives.is_empty());
        assert!(drives.iter().any(|d| d.root.exists()));
    }
}
