use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use rayon::prelude::*;

use crate::drives::DriveKind;
use crate::entry::{classify_extension, format_timestamp, EntryKind, FileEntry};

const MAX_CONTENT_SCAN_BYTES: u64 = 256 * 1024;
const MAX_CONTENT_CANDIDATES: usize = 25_000;
const CONTENT_BINARY_PROBE_BYTES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchMatchKind {
    Name,
    Metadata,
    Content,
}

impl SearchMatchKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Metadata => "Metadata",
            Self::Content => "Content",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SearchHit {
    pub entry: FileEntry,
    pub parent_display: String,
    pub match_kind: SearchMatchKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SizeOp {
    Gt,
    Gte,
    Lt,
    Lte,
}

#[derive(Debug, Default)]
pub struct ParsedQuery {
    free_terms: Vec<String>,
    ext_filters: Vec<String>,
    kind_filter: Option<String>,
    date_filter: Option<String>,
    size_filters: Vec<(SizeOp, u64)>,
    pub content_terms: Vec<String>,
    has_structured_metadata: bool,
}

fn split_query_tokens(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in raw.chars() {
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch.is_whitespace() && !in_quotes {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

impl ParsedQuery {
    pub fn parse(raw: &str) -> Self {
        let mut q = Self::default();
        for tok in split_query_tokens(raw) {
            let lower = tok.to_lowercase();
            if let Some(val) = lower.strip_prefix("ext:") {
                let clean = val.trim_start_matches('.').trim();
                if !clean.is_empty() {
                    q.ext_filters.push(clean.to_string());
                    q.has_structured_metadata = true;
                }
            } else if let Some(val) = lower
                .strip_prefix("type:")
                .or_else(|| lower.strip_prefix("kind:"))
            {
                let clean = val.trim();
                if !clean.is_empty() {
                    q.kind_filter = Some(clean.to_string());
                    q.has_structured_metadata = true;
                }
            } else if let Some(val) = lower.strip_prefix("date:") {
                let clean = val.trim();
                if !clean.is_empty() {
                    q.date_filter = Some(clean.to_string());
                    q.has_structured_metadata = true;
                }
            } else if let Some(val) = lower.strip_prefix("size:") {
                if let Some(parsed) = parse_size_filter(val.trim()) {
                    q.size_filters.push(parsed);
                    q.has_structured_metadata = true;
                } else {
                    q.free_terms.push(lower);
                }
            } else if let Some(val) = lower.strip_prefix("content:") {
                let clean = val.trim();
                if !clean.is_empty() {
                    q.content_terms.push(clean.to_string());
                }
            } else if !lower.is_empty() {
                q.free_terms.push(lower);
            }
        }
        q
    }

    fn is_empty(&self) -> bool {
        self.free_terms.is_empty()
            && self.ext_filters.is_empty()
            && self.kind_filter.is_none()
            && self.date_filter.is_none()
            && self.size_filters.is_empty()
            && self.content_terms.is_empty()
    }

    pub fn metadata_filters_pass(&self, entry: &FileEntry) -> bool {
        if !self.ext_filters.is_empty() && !self.ext_filters.contains(&entry.ext) {
            return false;
        }
        if let Some(ref kind) = self.kind_filter {
            let label_lower = entry.kind_label().to_ascii_lowercase();
            if !label_lower.contains(kind) {
                return false;
            }
        }
        if let Some(ref date) = self.date_filter {
            if !entry.modified_label.to_ascii_lowercase().starts_with(date)
                && !entry.modified_label.to_ascii_lowercase().contains(date)
            {
                return false;
            }
        }
        if !self.size_filters.is_empty() {
            // Directories have no computed file size — exclude them from size: queries.
            let Some(sz) = entry.size else {
                return false;
            };
            for &(op, threshold) in &self.size_filters {
                let ok = match op {
                    SizeOp::Gt => sz > threshold,
                    SizeOp::Gte => sz >= threshold,
                    SizeOp::Lt => sz < threshold,
                    SizeOp::Lte => sz <= threshold,
                };
                if !ok {
                    return false;
                }
            }
        }
        true
    }

    pub fn name_matches_free_terms(&self, entry: &FileEntry) -> bool {
        self.free_terms
            .iter()
            .all(|t| entry.name_lower.contains(t.as_str()))
    }

    fn metadata_matches_free_terms(&self, entry: &FileEntry) -> bool {
        if self.free_terms.is_empty() {
            return self.has_structured_metadata;
        }
        let kind_lower = entry.kind_label().to_ascii_lowercase();
        let dot_ext = if entry.ext.is_empty() {
            String::new()
        } else {
            format!(".{}", entry.ext)
        };
        let mut used_metadata = false;
        for t in &self.free_terms {
            if entry.name_lower.contains(t.as_str()) {
                continue;
            }
            if t.starts_with('.') && !dot_ext.is_empty() && dot_ext == *t {
                used_metadata = true;
                continue;
            }
            if t.len() >= 3 && kind_lower.contains(t.as_str()) {
                used_metadata = true;
                continue;
            }
            if t.len() >= 4
                && t.as_bytes().first().is_some_and(|b| b.is_ascii_digit())
                && entry.modified_label.contains(t.as_str())
            {
                used_metadata = true;
                continue;
            }
            return false;
        }
        used_metadata || self.has_structured_metadata
    }

    fn wants_content_scan(&self) -> bool {
        !self.content_terms.is_empty() || self.free_terms.iter().any(|t| t.len() >= 3)
    }
}

fn parse_size_filter(s: &str) -> Option<(SizeOp, u64)> {
    let (op, rest) = if let Some(r) = s.strip_prefix(">=") {
        (SizeOp::Gte, r)
    } else if let Some(r) = s.strip_prefix("<=") {
        (SizeOp::Lte, r)
    } else if let Some(r) = s.strip_prefix('>') {
        (SizeOp::Gt, r)
    } else {
        let r = s.strip_prefix('<')?;
        (SizeOp::Lt, r)
    };

    let rest = rest.trim();
    let split_idx = rest
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(rest.len());
    let num: f64 = rest[..split_idx].parse().ok()?;
    let unit = rest[split_idx..].trim();
    let mult: f64 = match unit {
        "" | "b" => 1.0,
        "k" | "kb" => 1024.0,
        "m" | "mb" => 1024.0 * 1024.0,
        "g" | "gb" => 1024.0 * 1024.0 * 1024.0,
        "t" | "tb" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((op, (num * mult).max(0.0) as u64))
}

/// Unindexed OS/system/program/cache directories are deferred to Pass 3 so ALL user,
/// data, project, and build directories (`C:\Projects\RDir\target\release\rdir.exe`,
/// `C:\Users\Demo`, `D:\Users\Demo`, `target`, `node_modules`, `.git`, etc.) finish
/// in Pass 1 almost instantaneously — and nothing is ever skipped.
fn is_deprioritized_dir(name_lower: &str) -> bool {
    matches!(
        name_lower,
        "windows"
            | "program files"
            | "program files (x86)"
            | "programdata"
            | "appdata"
            | "winsxs"
            | "$recycle.bin"
            | "system volume information"
            | "$windows.~bt"
            | "softwaredistribution"
            | "servicing"
            | "installer"
            | "windowsapps"
    )
}

fn is_searchable_text_ext(ext: &str, explicit_content: bool) -> bool {
    // Never auto-scan `.env` files during free-text search (avoids accidentally surfacing secrets).
    if ext == "env" && !explicit_content {
        return false;
    }
    matches!(
        ext,
        "txt"
            | "md"
            | "markdown"
            | "rs"
            | "toml"
            | "json"
            | "yaml"
            | "yml"
            | "xml"
            | "csv"
            | "tsv"
            | "ini"
            | "cfg"
            | "conf"
            | "log"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "js"
            | "mjs"
            | "cjs"
            | "ts"
            | "tsx"
            | "jsx"
            | "py"
            | "c"
            | "h"
            | "cpp"
            | "cc"
            | "hpp"
            | "cs"
            | "java"
            | "kt"
            | "go"
            | "sql"
            | "sh"
            | "bat"
            | "cmd"
            | "ps1"
            | "env"
            | "rtf"
            | "svg"
    )
}

/// Determines whether text content scanning is enabled for `dir`.
/// External/removable/network/optical drives and OS/system/build/cache folders
/// only match by filename and basic metadata to keep search snappy.
pub fn is_content_indexed_dir(dir: &Path, drive_kinds: &[(String, DriveKind)]) -> bool {
    if crate::platform::is_unc_path(dir) {
        return false;
    }
    let raw = dir.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let normalized = stripped.replace('/', "\\");
    let lower = normalized.to_ascii_lowercase();

    // Require an explicit fixed local drive root (`X:\...`) on Windows.
    let bytes = lower.as_bytes();
    if cfg!(windows) && (bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':') {
        return false;
    }
    if bytes.len() >= 2 && bytes[1] == b':' {
        let prefix = &lower[..2];
        if let Some((_, kind)) = drive_kinds.iter().find(|(k, _)| k == prefix) {
            if *kind != DriveKind::Fixed {
                return false;
            }
        }
    }

    for seg in lower.split('\\') {
        if matches!(
            seg,
            "windows"
                | "program files"
                | "program files (x86)"
                | "programdata"
                | "$recycle.bin"
                | "system volume information"
                | "appdata"
                | "node_modules"
                | ".git"
                | "target"
                | "$windows.~bt"
                | "windowsapps"
                | "winsxs"
        ) {
            return false;
        }
    }
    true
}

fn contains_bytes_ascii_ci(haystack: &[u8], needle_lower: &[u8]) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.len() < needle_lower.len() {
        return false;
    }
    let first = needle_lower[0];
    let last_start = haystack.len() - needle_lower.len();
    let mut i = 0;
    while i <= last_start {
        if haystack[i].to_ascii_lowercase() == first {
            let mut matched = true;
            for j in 1..needle_lower.len() {
                if haystack[i + j].to_ascii_lowercase() != needle_lower[j] {
                    matched = false;
                    break;
                }
            }
            if matched {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn contains_text_ci(haystack: &[u8], needle_lower: &str) -> bool {
    if needle_lower.is_ascii() {
        contains_bytes_ascii_ci(haystack, needle_lower.as_bytes())
    } else {
        String::from_utf8_lossy(haystack)
            .to_lowercase()
            .contains(needle_lower)
    }
}

fn file_content_matches(path: &Path, query: &ParsedQuery, buf: &mut Vec<u8>) -> bool {
    let ext_path = crate::ops::to_extended_path(path);
    if crate::preview::is_safe_local_regular_file(&ext_path).is_err() {
        return false;
    }
    let Ok(mut f) = File::open(&ext_path) else {
        return false;
    };
    buf.clear();
    let Ok(read) = f.by_ref().take(MAX_CONTENT_SCAN_BYTES).read_to_end(buf) else {
        return false;
    };
    if read == 0 {
        return false;
    }
    let slice = &buf[..read];
    let has_utf16_bom = slice.len() >= 2
        && ((slice[0] == 0xFF && slice[1] == 0xFE) || (slice[0] == 0xFE && slice[1] == 0xFF));
    let needs_unicode = has_utf16_bom
        || query.content_terms.iter().any(|t| !t.is_ascii())
        || query.free_terms.iter().any(|t| !t.is_ascii());

    let terms_to_check: Vec<&str> = if !query.content_terms.is_empty() {
        query
            .content_terms
            .iter()
            .chain(query.free_terms.iter())
            .map(String::as_str)
            .collect()
    } else {
        query.free_terms.iter().map(String::as_str).collect()
    };

    if needs_unicode {
        let Some(text) = crate::preview::decode_text_bytes(slice, false) else {
            return false;
        };
        let lowered = text.to_lowercase();
        terms_to_check.iter().all(|t| lowered.contains(t))
    } else {
        let probe = read.min(CONTENT_BINARY_PROBE_BYTES);
        if slice[..probe].contains(&0) {
            return false;
        }
        terms_to_check.iter().all(|t| contains_text_ci(slice, t))
    }
}

fn normalize_for_compare(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('/', "\\");
    let trimmed = raw.trim_end_matches('\\');
    let with_sep = if trimmed.len() == 2 && trimmed.ends_with(':') {
        format!("{trimmed}\\")
    } else if trimmed.is_empty() {
        String::from("\\")
    } else {
        trimmed.to_string()
    };
    if cfg!(windows) {
        with_sep.to_ascii_lowercase()
    } else {
        with_sep
    }
}

fn path_is_same_or_descendant(candidate: &Path, ancestor: &Path) -> bool {
    let c = normalize_for_compare(candidate);
    let a = normalize_for_compare(ancestor);
    if c == a {
        return true;
    }
    if a.ends_with('\\') {
        c.starts_with(&a)
    } else {
        c.starts_with(&format!("{a}\\"))
    }
}

/// Removes non-existent roots and drops any root that is equal to or nested inside
/// another root (e.g., `Home` quick-access Desktop/Downloads when the user home
/// directory is already included).
pub fn deduplicate_roots(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut existing: Vec<PathBuf> = roots
        .iter()
        .filter(|p| std::fs::metadata(crate::ops::to_extended_path(p)).is_ok_and(|m| m.is_dir()))
        .cloned()
        .collect();
    existing.sort_by_key(|p| normalize_for_compare(p).len());

    let mut out: Vec<PathBuf> = Vec::with_capacity(existing.len());
    for candidate in existing {
        if out
            .iter()
            .any(|kept| path_is_same_or_descendant(&candidate, kept))
        {
            continue;
        }
        out.push(candidate);
    }
    out
}

struct RawEntry {
    name: String,
    os_name: std::ffi::OsString,
    is_dir: bool,
    is_symlink: bool,
    is_reparse: bool,
    is_hidden: bool,
    not_content_indexed: bool,
    is_cloud_offline: bool,
    readonly: bool,
    size: u64,
    modified_secs: i64,
}

#[cfg(windows)]
fn enumerate_dir(dir: &Path, mut on_entry: impl FnMut(RawEntry) -> bool) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::ptr::null;

    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
        FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
    };

    const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
    const FILE_ATTRIBUTE_NOT_CONTENT_INDEXED: u32 = 0x2000;
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    const CLOUD_MASK: u32 = FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;

    struct FindGuard(HANDLE);
    impl Drop for FindGuard {
        fn drop(&mut self) {
            if self.0 != INVALID_HANDLE_VALUE {
                unsafe { FindClose(self.0) };
            }
        }
    }

    let raw_str = dir.to_string_lossy().replace('/', "\\");
    let trimmed = raw_str.trim_end_matches('\\');
    let mut pattern = if trimmed.len() >= 240 && !trimmed.starts_with(r"\\?\") {
        if let Some(unc) = trimmed.strip_prefix(r"\\") {
            format!(r"\\?\UNC\{unc}\*")
        } else {
            format!(r"\\?\{trimmed}\*")
        }
    } else {
        format!(r"{trimmed}\*")
    };
    pattern.push('\0');
    let pattern_w: Vec<u16> = OsStr::new(&pattern).encode_wide().collect();

    unsafe {
        let mut data: WIN32_FIND_DATAW = std::mem::zeroed();
        let handle = FindFirstFileExW(
            pattern_w.as_ptr(),
            FindExInfoBasic,
            &mut data as *mut _ as *mut core::ffi::c_void,
            FindExSearchNameMatch,
            null(),
            FIND_FIRST_EX_LARGE_FETCH,
        );
        if handle == INVALID_HANDLE_VALUE {
            return;
        }
        let _guard = FindGuard(handle);

        loop {
            let len = data
                .cFileName
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(data.cFileName.len());
            let name_slice = &data.cFileName[..len];
            let is_dot = (len == 1 && name_slice[0] == b'.' as u16)
                || (len == 2 && name_slice[0] == b'.' as u16 && name_slice[1] == b'.' as u16);

            if !is_dot {
                let os_name = std::ffi::OsString::from_wide(name_slice);
                let name = os_name.to_string_lossy().into_owned();
                let attrs = data.dwFileAttributes;
                let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
                let is_reparse = (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
                // Only treat actual symlinks & mount points/junctions as symlinks so
                // OneDrive Files On-Demand cloud folders/files and WOF files stay searchable.
                const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
                const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000_000C;
                let is_symlink = is_reparse
                    && matches!(
                        data.dwReserved0,
                        IO_REPARSE_TAG_MOUNT_POINT | IO_REPARSE_TAG_SYMLINK
                    );
                let is_hidden = (attrs & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM)) != 0
                    || (name.starts_with('.') && name.len() > 1);
                let not_content_indexed = (attrs & FILE_ATTRIBUTE_NOT_CONTENT_INDEXED) != 0;
                let is_cloud_offline = (attrs & CLOUD_MASK) != 0;
                let readonly = (attrs & FILE_ATTRIBUTE_READONLY) != 0;
                let size = ((data.nFileSizeHigh as u64) << 32) | (data.nFileSizeLow as u64);
                let ticks = ((data.ftLastWriteTime.dwHighDateTime as u64) << 32)
                    | (data.ftLastWriteTime.dwLowDateTime as u64);
                let modified_secs = if ticks == 0 {
                    0
                } else {
                    (ticks / 10_000_000) as i64 - 11_644_473_600
                };

                let keep_going = on_entry(RawEntry {
                    name,
                    os_name,
                    is_dir,
                    is_symlink,
                    is_reparse: is_symlink,
                    is_hidden,
                    not_content_indexed,
                    is_cloud_offline,
                    readonly,
                    size,
                    modified_secs,
                });
                if !keep_going {
                    break;
                }
            }

            if FindNextFileW(handle, &mut data) == 0 {
                break;
            }
        }
    }
}

#[cfg(not(windows))]
fn enumerate_dir(dir: &Path, mut on_entry: impl FnMut(RawEntry) -> bool) {
    use crate::entry::system_time_to_secs;
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for item in rd {
        let Ok(raw) = item else {
            continue;
        };
        let Ok(ft) = raw.file_type() else {
            continue;
        };
        let os_name = raw.file_name();
        let name = os_name.to_string_lossy().into_owned();
        let meta = std::fs::symlink_metadata(raw.path()).ok();
        let is_dir = ft.is_dir();
        let is_symlink = ft.is_symlink();
        let is_hidden = name.starts_with('.');
        let readonly = meta
            .as_ref()
            .map(|m| m.permissions().readonly())
            .unwrap_or(false);
        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified_secs = system_time_to_secs(meta.as_ref().and_then(|m| m.modified().ok()));

        let keep_going = on_entry(RawEntry {
            name,
            os_name,
            is_dir,
            is_symlink,
            is_reparse: is_symlink,
            is_hidden,
            not_content_indexed: false,
            is_cloud_offline: false,
            readonly,
            size,
            modified_secs,
        });
        if !keep_going {
            break;
        }
    }
}

#[cfg(windows)]
fn build_drive_kinds() -> Vec<(String, DriveKind)> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    const DRIVE_REMOTE: u32 = 4;
    const DRIVE_CDROM: u32 = 5;
    const DRIVE_RAMDISK: u32 = 6;

    let mut out = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u8 {
        if (mask & (1u32 << i)) == 0 {
            continue;
        }
        let letter = (b'A' + i) as char;
        let root_w: Vec<u16> = format!("{letter}:\\\0").encode_utf16().collect();
        let kind = match unsafe { GetDriveTypeW(root_w.as_ptr()) } {
            DRIVE_REMOVABLE => DriveKind::Removable,
            DRIVE_FIXED => DriveKind::Fixed,
            DRIVE_REMOTE => DriveKind::Network,
            DRIVE_CDROM => DriveKind::Optical,
            DRIVE_RAMDISK => DriveKind::RamDisk,
            _ => DriveKind::Unknown,
        };
        out.push((format!("{}:", (b'a' + i) as char), kind));
    }
    out
}

#[cfg(not(windows))]
fn build_drive_kinds() -> Vec<(String, DriveKind)> {
    Vec::new()
}

/// Parallel multi-root Breadth-First (BFS) recursive search in 3 fast passes:
/// - **Pass 1 (Name + Metadata, zero file opens):** Pure `FindFirstFileExW` across all
///   normal folders (including `target`, `node_modules`, `.git`, `packages`, etc.) so
///   deep files like `C:\Projects\RDir\target\release\rdir.exe` are found
///   almost immediately from `This PC`.
/// - **Pass 2 (Text Content):** Runs only on indexed fixed-drive user/project directories
///   collected during Pass 1 (skips external/removable drives, OS/system folders, and
///   `NotContentIndexed` files).
/// - **Pass 3 (Deferred OS-internal folders):** Scans `WinSxS`, `$Recycle.Bin`, etc.
///   by Name + Metadata so nothing is ever skipped.
pub fn search_roots_bfs(
    roots: &[PathBuf],
    query: &str,
    include_hidden: bool,
    max_results: usize,
    cancel: Arc<AtomicBool>,
    on_hit: impl Fn(SearchHit) + Send + Sync,
) {
    let parsed = ParsedQuery::parse(query);
    if parsed.is_empty() || max_results == 0 || roots.is_empty() {
        return;
    }

    let initial_roots = deduplicate_roots(roots);
    if initial_roots.is_empty() {
        return;
    }

    let drive_kinds = build_drive_kinds();
    let wants_content = parsed.wants_content_scan();
    let explicit_content_only = !parsed.content_terms.is_empty();
    let found = AtomicUsize::new(0);

    type ContentCandidate = (PathBuf, FileEntry);
    type LevelOut = (Vec<PathBuf>, Vec<PathBuf>, Vec<ContentCandidate>);

    let mut current_level = initial_roots;
    let mut deferred_dirs: Vec<PathBuf> = Vec::new();
    let mut content_candidates: Vec<ContentCandidate> = Vec::new();

    let needs_date_label_always = parsed.date_filter.is_some()
        || parsed
            .free_terms
            .iter()
            .any(|t| t.len() >= 4 && t.as_bytes().first().is_some_and(|b| b.is_ascii_digit()));

    // Helper pass: BFS over `start_dirs` matching Name + Metadata only (zero File::open calls).
    let run_bfs_pass =
        |start_dirs: &mut Vec<PathBuf>,
         collect_deferred: Option<&mut Vec<PathBuf>>,
         collect_content: Option<&mut Vec<ContentCandidate>>| {
            let mut deferred_sink = collect_deferred;
            let mut content_sink = collect_content;

            while !start_dirs.is_empty() {
                if cancel.load(Ordering::Relaxed) || found.load(Ordering::Relaxed) >= max_results {
                    break;
                }

                let level_out: Vec<LevelOut> = start_dirs
                    .par_iter()
                    .map(|dir| {
                        let mut next_normal = Vec::new();
                        let mut next_deferred = Vec::new();
                        let mut local_content = Vec::new();
                        if cancel.load(Ordering::Relaxed)
                            || found.load(Ordering::Relaxed) >= max_results
                        {
                            return (next_normal, next_deferred, local_content);
                        }

                        let dir_content_ok = content_sink.is_some()
                            && wants_content
                            && (explicit_content_only || is_content_indexed_dir(dir, &drive_kinds))
                            && !crate::platform::is_network_drive_path(dir);
                        let parent_display = dir.to_string_lossy().into_owned();

                        enumerate_dir(dir, |raw| {
                            if cancel.load(Ordering::Relaxed)
                                || found.load(Ordering::Relaxed) >= max_results
                            {
                                return false;
                            }
                            if raw.is_hidden && !include_hidden {
                                return true;
                            }

                            let name_lower = raw.name.to_lowercase();
                            let path = dir.join(&raw.os_name);

                            let kind = if raw.is_symlink {
                                EntryKind::Symlink
                            } else if raw.is_dir {
                                EntryKind::Dir
                            } else {
                                EntryKind::File
                            };
                            let size = if kind == EntryKind::Dir {
                                None
                            } else {
                                Some(raw.size)
                            };
                            let ext = if kind == EntryKind::Dir {
                                String::new()
                            } else {
                                path.extension()
                                    .map(|e| e.to_string_lossy().to_ascii_lowercase())
                                    .unwrap_or_default()
                            };
                            let category = classify_extension(kind, &ext);
                            let modified_label = if needs_date_label_always {
                                format_timestamp(raw.modified_secs)
                            } else {
                                String::new()
                            };

                            let mut entry = FileEntry {
                                name: raw.name,
                                name_lower: name_lower.clone(),
                                path: path.clone(),
                                kind,
                                size,
                                modified_secs: raw.modified_secs,
                                modified_label,
                                ext,
                                is_hidden: raw.is_hidden,
                                readonly: raw.readonly,
                                category,
                            };

                            if parsed.metadata_filters_pass(&entry) {
                                let matched_nm = if explicit_content_only {
                                    None
                                } else if parsed.name_matches_free_terms(&entry) {
                                    if parsed.free_terms.is_empty() {
                                        Some(SearchMatchKind::Metadata)
                                    } else {
                                        Some(SearchMatchKind::Name)
                                    }
                                } else if parsed.metadata_matches_free_terms(&entry) {
                                    Some(SearchMatchKind::Metadata)
                                } else {
                                    None
                                };

                                if let Some(mk) = matched_nm {
                                    if found.fetch_add(1, Ordering::Relaxed) < max_results {
                                        if entry.modified_label.is_empty() {
                                            entry.modified_label =
                                                format_timestamp(entry.modified_secs);
                                        }
                                        on_hit(SearchHit {
                                            entry,
                                            parent_display: parent_display.clone(),
                                            match_kind: mk,
                                        });
                                    }
                                } else if dir_content_ok
                                    && !raw.is_dir
                                    && !raw.is_reparse
                                    && !raw.is_cloud_offline
                                    && !raw.not_content_indexed
                                    && is_searchable_text_ext(&entry.ext, explicit_content_only)
                                    && raw.size > 0
                                    && raw.size <= MAX_CONTENT_SCAN_BYTES
                                    && local_content.len() < 4_096
                                {
                                    local_content.push((dir.clone(), entry));
                                }
                            }

                            if raw.is_dir && !raw.is_reparse {
                                if deferred_sink.is_some() && is_deprioritized_dir(&name_lower) {
                                    next_deferred.push(path);
                                } else {
                                    next_normal.push(path);
                                }
                            }
                            true
                        });

                        (next_normal, next_deferred, local_content)
                    })
                    .collect();

                start_dirs.clear();
                for (mut n, mut d, mut c) in level_out {
                    start_dirs.append(&mut n);
                    if let Some(sink) = deferred_sink.as_deref_mut() {
                        sink.append(&mut d);
                    }
                    if let Some(sink) = content_sink.as_deref_mut() {
                        if sink.len() < MAX_CONTENT_CANDIDATES {
                            let rem = MAX_CONTENT_CANDIDATES - sink.len();
                            if c.len() <= rem {
                                sink.append(&mut c);
                            } else {
                                sink.extend(c.drain(..rem));
                            }
                        }
                    }
                }
            }
        };

    // Pass 1: fast Name + Metadata BFS across all normal & project/build dirs.
    run_bfs_pass(
        &mut current_level,
        Some(&mut deferred_dirs),
        if wants_content {
            Some(&mut content_candidates)
        } else {
            None
        },
    );

    // Pass 2: parallel text content scan across collected indexed text files.
    if wants_content
        && !content_candidates.is_empty()
        && !cancel.load(Ordering::Relaxed)
        && found.load(Ordering::Relaxed) < max_results
    {
        content_candidates.par_iter().for_each(|(dir, entry)| {
            if cancel.load(Ordering::Relaxed) || found.load(Ordering::Relaxed) >= max_results {
                return;
            }
            let mut buf = Vec::new();
            if file_content_matches(&entry.path, &parsed, &mut buf)
                && found.fetch_add(1, Ordering::Relaxed) < max_results
            {
                let mut matched = entry.clone();
                if matched.modified_label.is_empty() {
                    matched.modified_label = format_timestamp(matched.modified_secs);
                }
                on_hit(SearchHit {
                    entry: matched,
                    parent_display: dir.to_string_lossy().into_owned(),
                    match_kind: SearchMatchKind::Content,
                });
            }
        });
    }

    // Pass 3: deferred Windows OS-internal folders (Name + Metadata only).
    if !deferred_dirs.is_empty()
        && !cancel.load(Ordering::Relaxed)
        && found.load(Ordering::Relaxed) < max_results
    {
        run_bfs_pass(&mut deferred_dirs, None, None);
    }
}

/// Convenience single-root wrapper around [`search_roots_bfs`].
pub fn search_recursive(
    root: &Path,
    query: &str,
    include_hidden: bool,
    max_results: usize,
    cancel: Arc<AtomicBool>,
    on_hit: impl Fn(SearchHit) + Send + Sync,
) {
    search_roots_bfs(
        &[root.to_path_buf()],
        query,
        include_hidden,
        max_results,
        cancel,
        on_hit,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::Mutex;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn finds_nested_matches_and_respects_cap() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_search_{nanos}"));
        let nested = root.join("alpha").join("beta");
        fs::create_dir_all(&nested).unwrap();
        fs::write(root.join("match_one.txt"), b"1").unwrap();
        fs::write(nested.join("MATCH_two.rs"), b"2").unwrap();
        fs::write(nested.join("other.log"), b"3").unwrap();

        let hits = Arc::new(Mutex::new(Vec::new()));
        let hits_cb = Arc::clone(&hits);
        search_recursive(
            &root,
            "match",
            true,
            10,
            Arc::new(AtomicBool::new(false)),
            move |h| hits_cb.lock().unwrap().push(h),
        );
        let collected = hits.lock().unwrap();
        assert_eq!(collected.len(), 2);
        assert!(collected.iter().any(|h| h.entry.name == "match_one.txt"));
        assert!(collected.iter().any(|h| h.entry.name == "MATCH_two.rs"));
        drop(collected);

        let capped = Arc::new(Mutex::new(Vec::new()));
        let capped_cb = Arc::clone(&capped);
        search_recursive(
            &root,
            "match",
            true,
            1,
            Arc::new(AtomicBool::new(false)),
            move |h| capped_cb.lock().unwrap().push(h),
        );
        assert_eq!(capped.lock().unwrap().len(), 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn bfs_finds_target_in_pass_one_and_defers_os_winsxs() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("rdir_bfs_{nanos}"));
        let r1 = base.join("drive_c");
        let r2 = base.join("drive_e");
        let r1_winsxs = r1.join("WinSxS");
        let r2_release = r2.join("RDir").join("target").join("release");
        fs::create_dir_all(&r1_winsxs).unwrap();
        fs::create_dir_all(&r2_release).unwrap();

        fs::write(r1_winsxs.join("rdir_old.exe"), b"x").unwrap();
        fs::write(r2_release.join("rdir.exe"), b"y").unwrap();

        let deduped = deduplicate_roots(&[r2.clone(), r2_release.clone(), r1.clone()]);
        assert_eq!(deduped.len(), 2);

        let hits = Arc::new(Mutex::new(Vec::new()));
        let hits_cb = Arc::clone(&hits);
        search_roots_bfs(
            &[r1, r2],
            "rdir",
            true,
            10,
            Arc::new(AtomicBool::new(false)),
            move |h| hits_cb.lock().unwrap().push(h),
        );
        let collected = hits.lock().unwrap();
        let names: Vec<&str> = collected.iter().map(|h| h.entry.name.as_str()).collect();
        // `target\release\rdir.exe` must be reached in Pass 1 before `WinSxS\rdir_old.exe`
        let pos_exe = names.iter().position(|&n| n == "rdir.exe").unwrap();
        let pos_winsxs = names.iter().position(|&n| n == "rdir_old.exe").unwrap();
        assert!(
            pos_exe < pos_winsxs,
            "expected rdir.exe before WinSxS: {names:?}"
        );
        drop(collected);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn matches_metadata_and_text_content_but_skips_unindexed_content() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_3elem_{nanos}"));
        let docs = root.join("docs");
        fs::create_dir_all(&docs).unwrap();
        fs::write(docs.join("notes.txt"), b"secret needle phrase inside text").unwrap();
        fs::write(docs.join("lib.rs"), b"pub fn alpha() {}").unwrap();

        // 1. Metadata search via ext:
        let meta_hits = Arc::new(Mutex::new(Vec::new()));
        let meta_cb = Arc::clone(&meta_hits);
        search_recursive(
            &root,
            "ext:rs",
            true,
            10,
            Arc::new(AtomicBool::new(false)),
            move |h| meta_cb.lock().unwrap().push(h),
        );
        let m = meta_hits.lock().unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].entry.name, "lib.rs");
        assert_eq!(m[0].match_kind, SearchMatchKind::Metadata);
        drop(m);

        // 2. Content search finds phrase inside file text (on non-temp indexed path check separately).
        let drive_kinds = vec![
            (String::from("c:"), DriveKind::Fixed),
            (String::from("g:"), DriveKind::Removable),
        ];
        assert!(is_content_indexed_dir(
            Path::new(r"C:\Users\Demo\Documents"),
            &drive_kinds
        ));
        assert!(!is_content_indexed_dir(
            Path::new(r"C:\Windows\System32"),
            &drive_kinds
        ));
        assert!(!is_content_indexed_dir(
            Path::new(r"C:\Program Files\App"),
            &drive_kinds
        ));
        assert!(!is_content_indexed_dir(
            Path::new(r"G:\Backup\Docs"),
            &drive_kinds
        ));
        assert!(!is_content_indexed_dir(
            Path::new(r"\\server\share\Docs"),
            &drive_kinds
        ));
        assert!(!is_content_indexed_dir(
            Path::new(r"\\?\GLOBALROOT\Device\HarddiskVolume1"),
            &drive_kinds
        ));

        // Direct helper check for content match (including Unicode case folding)
        let unicode_file = docs.join("cafe.txt");
        fs::write(&unicode_file, "Menu: CAFÉ latte\n").unwrap();
        let parsed_u = ParsedQuery::parse("content:café");
        let mut ubuf = Vec::new();
        assert!(file_content_matches(&unicode_file, &parsed_u, &mut ubuf));
        let parsed = ParsedQuery::parse("needle");
        let mut buf = Vec::new();
        assert!(file_content_matches(
            &docs.join("notes.txt"),
            &parsed,
            &mut buf
        ));
        assert!(!is_searchable_text_ext("env", false));
        assert!(is_searchable_text_ext("env", true));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn audit_regression_quoted_phrase_multi_filters_terabyte_and_dirs() {
        let q = ParsedQuery::parse("\"hello world\" ext:rs ext:toml size:>10b size:<1k");
        assert_eq!(q.free_terms, vec!["hello world".to_string()]);
        assert_eq!(q.ext_filters, vec!["rs".to_string(), "toml".to_string()]);
        assert_eq!(q.size_filters.len(), 2);

        let rs_ok = FileEntry {
            name: "main.rs".into(),
            name_lower: "main.rs".into(),
            path: PathBuf::from("main.rs"),
            kind: EntryKind::File,
            size: Some(128),
            modified_secs: 0,
            modified_label: String::new(),
            category: crate::FileCategory::Code,
            ext: "rs".into(),
            is_hidden: false,
            readonly: false,
        };
        let dir_entry = FileEntry {
            name: "src".into(),
            name_lower: "src".into(),
            path: PathBuf::from("src"),
            kind: EntryKind::Dir,
            size: None,
            modified_secs: 0,
            modified_label: String::new(),
            category: crate::FileCategory::Folder,
            ext: String::new(),
            is_hidden: false,
            readonly: false,
        };
        let q_size = ParsedQuery::parse("size:>10b size:<1k");
        assert!(q_size.metadata_filters_pass(&rs_ok));
        assert!(!q_size.metadata_filters_pass(&dir_entry));

        let q_multi_ext = ParsedQuery::parse("ext:rs ext:toml");
        assert!(q_multi_ext.metadata_filters_pass(&rs_ok));

        assert_eq!(
            parse_size_filter(">=1t"),
            Some((SizeOp::Gte, 1024u64 * 1024 * 1024 * 1024))
        );
        assert_eq!(
            parse_size_filter(">=2tb"),
            Some((SizeOp::Gte, 2u64 * 1024 * 1024 * 1024 * 1024))
        );
    }
}
