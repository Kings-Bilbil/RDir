use std::fs;
use std::path::PathBuf;

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::entry::{SortKey, SortOrder};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewMode {
    #[default]
    Details,
    Compact,
    MediumIcons,
    LargeIcons,
    ExtraLargeIcons,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub bookmarks: Vec<PathBuf>,
    pub show_hidden: bool,
    pub dark_mode: bool,
    pub show_preview: bool,
    pub dual_pane: bool,
    pub last_dir: Option<PathBuf>,
    pub sort_key: SortKey,
    pub sort_order: SortOrder,
    pub sidebar_width: f32,
    pub view_mode: ViewMode,
    pub dual_split_ratio: f32,
    pub preview_width: f32,
    pub window_width: f32,
    pub window_height: f32,
    pub col_name_width: f32,
    pub col_mod_width: f32,
    pub col_kind_width: f32,
    pub col_size_width: f32,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            bookmarks: Vec::new(),
            show_hidden: false,
            dark_mode: true,
            show_preview: false,
            dual_pane: false,
            last_dir: None,
            sort_key: SortKey::Name,
            sort_order: SortOrder::Asc,
            sidebar_width: 224.0,
            view_mode: ViewMode::Details,
            dual_split_ratio: 0.5,
            preview_width: 310.0,
            window_width: 1160.0,
            window_height: 660.0,
            col_name_width: 340.0,
            col_mod_width: 140.0,
            col_kind_width: 95.0,
            col_size_width: 90.0,
        }
    }
}

impl AppConfig {
    fn config_path() -> Option<PathBuf> {
        ProjectDirs::from("org", "RDir", "RDir").map(|dirs| dirs.config_dir().join("config.json"))
    }

    pub fn sanitize(&mut self) {
        let d = Self::default();
        let sanitize_f32 = |val: &mut f32, fallback: f32, min: f32, max: f32| {
            if !val.is_finite() {
                *val = fallback;
            } else {
                *val = val.clamp(min, max);
            }
        };
        sanitize_f32(&mut self.sidebar_width, d.sidebar_width, 170.0, 360.0);
        sanitize_f32(&mut self.dual_split_ratio, d.dual_split_ratio, 0.25, 0.75);
        sanitize_f32(&mut self.preview_width, d.preview_width, 220.0, 520.0);
        sanitize_f32(&mut self.window_width, d.window_width, 780.0, 2400.0);
        sanitize_f32(&mut self.window_height, d.window_height, 440.0, 1400.0);
        sanitize_f32(&mut self.col_name_width, d.col_name_width, 140.0, 900.0);
        sanitize_f32(&mut self.col_mod_width, d.col_mod_width, 90.0, 280.0);
        sanitize_f32(&mut self.col_kind_width, d.col_kind_width, 65.0, 220.0);
        sanitize_f32(&mut self.col_size_width, d.col_size_width, 65.0, 200.0);

        // Never auto-open UNC network paths on startup from config.json.
        if self
            .last_dir
            .as_deref()
            .is_some_and(crate::platform::is_unc_path)
        {
            self.last_dir = None;
        }
        let mut cleaned_bm: Vec<PathBuf> = Vec::with_capacity(self.bookmarks.len());
        for b in self.bookmarks.drain(..) {
            if crate::platform::is_unc_path(&b) {
                continue;
            }
            let fixed = repair_drive_relative_path(&b);
            if !cleaned_bm.iter().any(|existing| {
                existing
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&fixed.to_string_lossy())
            }) {
                cleaned_bm.push(fixed);
            }
        }
        self.bookmarks = cleaned_bm;
        const MAX_BOOKMARKS: usize = 200;
        if self.bookmarks.len() > MAX_BOOKMARKS {
            self.bookmarks.truncate(MAX_BOOKMARKS);
        }
    }

    pub fn load() -> Self {
        const MAX_CONFIG_BYTES: u64 = 1_048_576;
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(meta) = fs::metadata(&path) else {
            return Self::default();
        };
        if !meta.is_file() || meta.len() > MAX_CONFIG_BYTES {
            return Self::default();
        }
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        let mut cfg: Self = serde_json::from_str(&raw).unwrap_or_default();
        cfg.sanitize();
        cfg
    }

    /// Multi-instance safe atomic write via PID-unique temporary file + replace.
    pub fn save(&self) {
        use std::io::Write;
        use std::sync::atomic::{AtomicU64, Ordering};

        static SAVE_SEQ: AtomicU64 = AtomicU64::new(0);
        let Some(path) = Self::config_path() else {
            return;
        };
        let Some(parent) = path.parent() else {
            return;
        };
        let _ = fs::create_dir_all(parent);
        let Ok(json) = serde_json::to_string_pretty(self) else {
            return;
        };
        let seq = SAVE_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_path = parent.join(format!("config.{}.{}.tmp", std::process::id(), seq));

        let written = fs::File::create_new(&tmp_path).and_then(|mut f| {
            f.write_all(json.as_bytes())?;
            f.sync_data()
        });
        if written.is_err() {
            let _ = fs::remove_file(&tmp_path);
            return;
        }

        if replace_file_atomic(&tmp_path, &path).is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
    }
}

#[cfg(windows)]
fn replace_file_atomic(tmp: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let tmp_w: Vec<u16> = tmp
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let dst_w: Vec<u16> = dst
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let ok = unsafe {
        MoveFileExW(
            tmp_w.as_ptr(),
            dst_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
fn replace_file_atomic(tmp: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    fs::rename(tmp, dst)
}

/// Repairs malformed legacy drive-relative paths like `"E:Demo"` into `"E:\Demo"`.
fn repair_drive_relative_path(path: &std::path::Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let bytes = raw.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && bytes[2] != b'\\'
        && bytes[2] != b'/'
    {
        PathBuf::from(format!("{}:\\{}", &raw[..1], &raw[2..]))
    } else {
        path.to_path_buf()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_clamps_bad_floats_and_strips_unc_last_dir() {
        let mut cfg = AppConfig {
            sidebar_width: f32::NAN,
            dual_split_ratio: 99.0,
            window_width: -50.0,
            last_dir: Some(PathBuf::from(r"\\evil-server\share")),
            bookmarks: vec![
                PathBuf::from(r"C:\Users\Demo"),
                PathBuf::from(r"E:Demo"),
                PathBuf::from(r"e:\demo"),
                PathBuf::from(r"\\evil\share"),
            ],
            ..AppConfig::default()
        };
        cfg.sanitize();
        assert_eq!(cfg.sidebar_width, AppConfig::default().sidebar_width);
        assert_eq!(cfg.dual_split_ratio, 0.75);
        assert_eq!(cfg.window_width, 780.0);
        assert!(cfg.last_dir.is_none());
        assert_eq!(
            cfg.bookmarks,
            vec![PathBuf::from(r"C:\Users\Demo"), PathBuf::from(r"E:\Demo")]
        );
    }
}
