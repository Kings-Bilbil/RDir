use std::cmp::Ordering;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EntryKind {
    Dir,
    File,
    Symlink,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileCategory {
    Folder,
    Code,
    Text,
    Image,
    Audio,
    Video,
    Archive,
    Document,
    Shortcut,
    Script,
    Executable,
    Other,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortKey {
    #[default]
    Name,
    Size,
    Modified,
    Kind,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortOrder {
    #[default]
    Asc,
    Desc,
}

impl SortOrder {
    pub fn toggle(self) -> Self {
        match self {
            Self::Asc => Self::Desc,
            Self::Desc => Self::Asc,
        }
    }
}

/// Lightweight, allocation-friendly representation of a directory entry.
/// Lowercase name, extension, and category are precomputed once on load so
/// in-memory filtering and sorting over 50,000+ entries allocate zero strings.
#[derive(Debug, Clone)]
pub struct FileEntry {
    pub name: String,
    pub name_lower: String,
    pub path: PathBuf,
    pub kind: EntryKind,
    pub size: Option<u64>,
    pub modified_secs: i64,
    pub modified_label: String,
    pub ext: String,
    pub is_hidden: bool,
    pub readonly: bool,
    pub category: FileCategory,
}

impl FileEntry {
    pub fn is_dir(&self) -> bool {
        self.kind == EntryKind::Dir
    }

    pub fn kind_label(&self) -> &'static str {
        match self.category {
            FileCategory::Folder => "Folder",
            FileCategory::Code => "Code",
            FileCategory::Text => "Text",
            FileCategory::Image => "Image",
            FileCategory::Audio => "Audio",
            FileCategory::Video => "Video",
            FileCategory::Archive => "Archive",
            FileCategory::Document => "Document",
            FileCategory::Shortcut => "Shortcut",
            FileCategory::Script => "Script",
            FileCategory::Executable => "Application",
            FileCategory::Other => "File",
        }
    }

    /// Display name matching Windows File Explorer (hides `.lnk` / `.url` suffixes on shortcuts).
    pub fn display_name(&self) -> &str {
        if self.category == FileCategory::Shortcut {
            if let Some(stem) = self
                .name
                .strip_suffix(".lnk")
                .or_else(|| self.name.strip_suffix(".LNK"))
                .or_else(|| self.name.strip_suffix(".url"))
                .or_else(|| self.name.strip_suffix(".URL"))
            {
                if !stem.is_empty() {
                    return stem;
                }
            }
        }
        &self.name
    }

    /// Display name sanitized against Unicode BiDi override and control-char spoofing.
    pub fn safe_display_name(&self) -> String {
        sanitize_display_name(self.display_name())
    }
}

/// Replaces Unicode Bidirectional override characters (`U+202A..=U+202E`, `U+2066..=U+2069`,
/// `U+200E`, `U+200F`) and ASCII control characters with visible warning markers so filenames
/// cannot visually spoof their extension (e.g. `report[RLO]fdp.exe`).
pub fn sanitize_display_name(s: &str) -> String {
    let mut needs_clean = false;
    for ch in s.chars() {
        if is_dangerous_display_char(ch) {
            needs_clean = true;
            break;
        }
    }
    if !needs_clean {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        if matches!(
            ch,
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}'
        ) {
            out.push_str("[BiDi]");
        } else if ch.is_control() {
            out.push('?');
        } else {
            out.push(ch);
        }
    }
    out
}

fn is_dangerous_display_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}'
    ) || ch.is_control()
}

pub fn classify_extension(kind: EntryKind, ext: &str) -> FileCategory {
    if kind == EntryKind::Dir {
        return FileCategory::Folder;
    }
    match ext {
        "rs" | "py" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "c" | "h" | "cpp" | "cc" | "hpp"
        | "cs" | "go" | "java" | "kt" | "swift" | "rb" | "php" | "lua" | "zig" | "sql" | "html"
        | "htm" | "css" | "scss" | "sass" | "json" | "toml" | "yaml" | "yml" | "xml" | "vue"
        | "svelte" | "dart" => FileCategory::Code,
        "txt" | "md" | "markdown" | "log" | "ini" | "cfg" | "conf" | "env" | "csv" | "tsv"
        | "rtf" | "gitignore" | "license" => FileCategory::Text,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "svg" | "tiff" | "tif"
        | "avif" | "heic" | "heif" | "jfif" | "jxl" | "psd" | "raw" | "cr2" | "cr3" | "nef"
        | "arw" | "dng" | "orf" | "rw2" => FileCategory::Image,
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "wma" | "opus" => FileCategory::Audio,
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "flv" | "m4v" | "mpg" | "mpeg" | "3gp"
        | "mts" | "m2ts" | "ogv" | "asf" | "vob" => FileCategory::Video,
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "zst" | "iso" | "cab" => {
            FileCategory::Archive
        }
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp"
        | "epub" => FileCategory::Document,
        "lnk" | "url" => FileCategory::Shortcut,
        "bat" | "cmd" | "ps1" | "vbs" | "vbe" | "js" | "jse" | "wsf" | "wsh" | "hta" | "reg"
        | "inf" | "scf" | "gadget" | "jar" | "sh" => FileCategory::Script,
        "exe" | "msi" | "dll" | "sys" | "appimage" | "deb" | "rpm" | "apk" | "com" | "scr"
        | "pif" | "cpl" | "msc" => FileCategory::Executable,
        _ => FileCategory::Other,
    }
}

pub fn system_time_to_secs(time: Option<SystemTime>) -> i64 {
    time.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn format_timestamp(secs: i64) -> String {
    if secs <= 0 {
        return String::from("—");
    }
    match DateTime::from_timestamp(secs, 0) {
        Some(utc) => utc
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M")
            .to_string(),
        None => String::from("—"),
    }
}

pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;

    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.1} KB", b / KB)
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else if b < TB {
        format!("{:.2} GB", b / GB)
    } else {
        format!("{:.2} TB", b / TB)
    }
}

/// Zero-allocation natural alphanumeric comparison matching Windows `StrCmpLogicalW`
/// so `img2.jpg` sorts before `img10.jpg`.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut i = 0;
    let mut j = 0;

    while i < ab.len() && j < bb.len() {
        let ca = ab[i];
        let cb = bb[j];
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let a_start = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let b_start = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let a_trim = {
                let mut s = a_start;
                while s + 1 < i && ab[s] == b'0' {
                    s += 1;
                }
                &ab[s..i]
            };
            let b_trim = {
                let mut s = b_start;
                while s + 1 < j && bb[s] == b'0' {
                    s += 1;
                }
                &bb[s..j]
            };
            let cmp = a_trim
                .len()
                .cmp(&b_trim.len())
                .then_with(|| a_trim.cmp(b_trim));
            if cmp != Ordering::Equal {
                return cmp;
            }
            // Equal numeric value: prefer shorter leading-zero run for deterministic order.
            let len_cmp = (i - a_start).cmp(&(j - b_start));
            if len_cmp != Ordering::Equal {
                return len_cmp;
            }
        } else {
            let cmp = ca.cmp(&cb);
            if cmp != Ordering::Equal {
                return cmp;
            }
            i += 1;
            j += 1;
        }
    }

    ab.len().cmp(&bb.len())
}

/// Sort directory entries with folders grouped first by default.
/// Automatically switches to parallel sorting via `rayon` for large directories.
pub fn sort_entries(entries: &mut [FileEntry], key: SortKey, order: SortOrder, dirs_first: bool) {
    let cmp = |a: &FileEntry, b: &FileEntry| {
        if dirs_first {
            let da = a.is_dir();
            let db = b.is_dir();
            if da != db {
                return db.cmp(&da);
            }
        }
        let primary = match key {
            SortKey::Name => natural_cmp(&a.name_lower, &b.name_lower),
            SortKey::Size => a.size.unwrap_or(0).cmp(&b.size.unwrap_or(0)),
            SortKey::Modified => a.modified_secs.cmp(&b.modified_secs),
            SortKey::Kind => a
                .ext
                .cmp(&b.ext)
                .then_with(|| natural_cmp(&a.name_lower, &b.name_lower)),
        };
        let ordered = match order {
            SortOrder::Asc => primary,
            SortOrder::Desc => primary.reverse(),
        };
        ordered.then_with(|| natural_cmp(&a.name_lower, &b.name_lower))
    };

    if entries.len() >= 2048 {
        entries.par_sort_unstable_by(cmp);
    } else {
        entries.sort_unstable_by(cmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_entry(name: &str, kind: EntryKind, size: Option<u64>, secs: i64) -> FileEntry {
        let ext = name
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default();
        FileEntry {
            name: name.to_string(),
            name_lower: name.to_ascii_lowercase(),
            path: PathBuf::from(name),
            kind,
            size,
            modified_secs: secs,
            modified_label: String::new(),
            category: classify_extension(kind, &ext),
            ext,
            is_hidden: false,
            readonly: false,
        }
    }

    #[test]
    fn format_size_scales_properly() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(2048), "2.0 KB");
        assert_eq!(format_size(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn sort_keeps_dirs_first() {
        let mut items = vec![
            mk_entry("z.txt", EntryKind::File, Some(10), 1),
            mk_entry("alpha", EntryKind::Dir, None, 2),
            mk_entry("a.txt", EntryKind::File, Some(99), 3),
        ];
        sort_entries(&mut items, SortKey::Name, SortOrder::Asc, true);
        assert_eq!(items[0].name, "alpha");
        assert_eq!(items[1].name, "a.txt");
        assert_eq!(items[2].name, "z.txt");

        sort_entries(&mut items, SortKey::Size, SortOrder::Desc, true);
        assert_eq!(items[0].name, "alpha");
        assert_eq!(items[1].name, "a.txt");
        assert_eq!(items[2].name, "z.txt");
    }

    #[test]
    fn natural_sort_orders_numbers_logically() {
        let mut items = vec![
            mk_entry("img10.jpg", EntryKind::File, Some(1), 1),
            mk_entry("img2.jpg", EntryKind::File, Some(1), 1),
            mk_entry("img1.jpg", EntryKind::File, Some(1), 1),
            mk_entry("img02.jpg", EntryKind::File, Some(1), 1),
        ];
        sort_entries(&mut items, SortKey::Name, SortOrder::Asc, true);
        let names: Vec<&str> = items.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["img1.jpg", "img2.jpg", "img02.jpg", "img10.jpg"]
        );
    }

    #[test]
    fn sanitizes_bidi_spoofing_and_classifies_dangerous_exts() {
        let spoofed = "report\u{202E}fdp.exe";
        let safe = sanitize_display_name(spoofed);
        assert!(safe.contains("[BiDi]"));
        assert!(!safe.contains('\u{202E}'));

        assert_eq!(
            classify_extension(EntryKind::File, "scr"),
            FileCategory::Executable
        );
        assert_eq!(
            classify_extension(EntryKind::File, "pif"),
            FileCategory::Executable
        );
        assert_eq!(
            classify_extension(EntryKind::File, "hta"),
            FileCategory::Script
        );
        assert_eq!(
            classify_extension(EntryKind::File, "vbs"),
            FileCategory::Script
        );
        assert_eq!(
            classify_extension(EntryKind::File, "reg"),
            FileCategory::Script
        );
        assert_eq!(
            classify_extension(EntryKind::File, "wsf"),
            FileCategory::Script
        );
    }
}
