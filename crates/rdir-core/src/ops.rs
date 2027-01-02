use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

const COPY_BUF_SIZE: usize = 256 * 1024;
const TRASH_BATCH_SIZE: usize = 16;
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictPolicy {
    AutoRename,
    Overwrite,
    Skip,
}

#[derive(Debug, Clone)]
pub struct TransferProgress {
    pub done_items: usize,
    pub total_items: usize,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub current_name: String,
}

#[derive(Debug, Clone)]
pub struct OpResult {
    pub completed: usize,
    pub cancelled: bool,
    pub errors: Vec<String>,
    /// Pairs of `(source_path, actual_destination_path)` for top-level copy/move items.
    pub moved_or_created: Vec<(PathBuf, PathBuf)>,
    /// Top-level destination paths that existed and were overwritten (should not be undone as "newly created").
    pub overwritten_targets: Vec<PathBuf>,
}

/// Lexically resolves `.`, `..`, and redundant `\` separators without touching the disk.
fn lexical_normalize_path(raw: &str) -> String {
    let s = raw.replace('/', "\\");
    let is_unc_verbatim = s.len() >= 8 && s[..8].eq_ignore_ascii_case(r"\\?\UNC\");
    let is_local_verbatim = s.starts_with(r"\\?\") && !is_unc_verbatim;
    let is_device = s.starts_with(r"\\.\");
    let is_unc = !is_unc_verbatim && !is_local_verbatim && !is_device && s.starts_with(r"\\");

    let (prefix, rest) = if is_unc_verbatim {
        (r"\\?\UNC\".to_string(), &s[8..])
    } else if is_local_verbatim {
        (r"\\?\".to_string(), &s[4..])
    } else if is_device {
        (r"\\.\".to_string(), &s[4..])
    } else if is_unc {
        (r"\\".to_string(), &s[2..])
    } else {
        (String::new(), s.as_str())
    };

    let mut root_parts: Vec<&str> = Vec::new();
    let mut stack: Vec<&str> = Vec::new();
    let mut is_drive = false;
    let mut skip = 0usize;

    let parts: Vec<&str> = rest.split('\\').filter(|p| !p.is_empty()).collect();
    if is_unc || is_unc_verbatim {
        if let Some(srv) = parts.first() {
            root_parts.push(*srv);
            skip = 1;
            if let Some(share) = parts.get(1) {
                root_parts.push(*share);
                skip = 2;
            }
        }
    } else if let Some(first) = parts.first() {
        let b = first.as_bytes();
        if b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            is_drive = true;
            root_parts.push(*first);
            skip = 1;
        }
    }

    let is_rooted = !prefix.is_empty() || is_drive || rest.starts_with('\\');
    for seg in parts.iter().skip(skip) {
        match *seg {
            "." => {}
            ".." => {
                if !stack.is_empty() && stack.last().copied() != Some("..") {
                    stack.pop();
                } else if !is_rooted {
                    stack.push("..");
                }
            }
            other => stack.push(other),
        }
    }

    let mut out = prefix;
    if !root_parts.is_empty() {
        out.push_str(&root_parts.join("\\"));
        if is_drive || !stack.is_empty() {
            out.push('\\');
        }
    } else if rest.starts_with('\\') && out.is_empty() {
        out.push('\\');
    }
    if !stack.is_empty() {
        out.push_str(&stack.join("\\"));
    }
    out
}

/// Converts long Windows paths (`>= 240` UTF-16 code units) to extended verbatim paths
/// (`\\?\` / `\\?\UNC\`), normalizing `/`, `.`, `..`, and duplicate `\` while preserving
/// unpaired UTF-16 surrogates when no normalization is required.
#[cfg(windows)]
pub fn to_extended_path(path: &Path) -> PathBuf {
    use std::os::windows::ffi::OsStrExt;
    let wide_len = path.as_os_str().encode_wide().count();
    let raw = path.to_string_lossy();
    if raw.starts_with(r"\\?\") || raw.starts_with(r"\\.\") || raw.starts_with(r"\??\") {
        return path.to_path_buf();
    }
    let needs_norm = raw.contains('/')
        || raw.contains(r"\\") && !raw.starts_with(r"\\")
        || raw.contains(r"\.\")
        || raw.contains(r"\..\")
        || raw.ends_with(r"\.")
        || raw.ends_with(r"\..");
    if wide_len < 240 && !needs_norm {
        return path.to_path_buf();
    }
    // Preserve relative paths unchanged so CWD-relative calls aren't mangled with `\\?\`.
    let is_abs = raw.starts_with(r"\\")
        || raw.starts_with("//")
        || (raw.len() >= 3
            && raw.as_bytes()[0].is_ascii_alphabetic()
            && raw.as_bytes()[1] == b':'
            && matches!(raw.as_bytes()[2], b'\\' | b'/'));
    if !is_abs {
        if needs_norm {
            return PathBuf::from(lexical_normalize_path(&raw));
        }
        return path.to_path_buf();
    }
    let normalized = lexical_normalize_path(&raw);
    let norm_wide_len = OsStr::new(&normalized).encode_wide().count();
    if norm_wide_len < 240 {
        return PathBuf::from(normalized);
    }
    let verbatim = if let Some(unc) = normalized.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{unc}")
    } else {
        format!(r"\\?\{normalized}")
    };
    PathBuf::from(verbatim)
}

#[cfg(not(windows))]
pub fn to_extended_path(path: &Path) -> PathBuf {
    path.to_path_buf()
}

pub(crate) fn path_key(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('/', "\\");
    let stripped = raw
        .strip_prefix(r"\\?\UNC\")
        .map(|r| format!(r"\\{r}"))
        .or_else(|| raw.strip_prefix(r"\\?\").map(|r| r.to_string()))
        .or_else(|| raw.strip_prefix(r"\\.\").map(|r| r.to_string()))
        .unwrap_or(raw);
    let norm = lexical_normalize_path(&stripped);
    let trimmed = norm.trim_end_matches('\\');
    let canonical = if trimmed.len() == 2 && trimmed.ends_with(':') {
        format!("{trimmed}\\")
    } else if trimmed.is_empty() {
        String::from("\\")
    } else {
        trimmed.to_string()
    };
    if cfg!(windows) {
        canonical.to_lowercase()
    } else {
        canonical
    }
}

pub fn same_path_ci(a: &Path, b: &Path) -> bool {
    path_key(a) == path_key(b)
}

fn name_key(name: &OsStr) -> String {
    let s = name.to_string_lossy().into_owned();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

#[cfg(windows)]
fn resolve_long_path_best_effort(path: &Path) -> String {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Storage::FileSystem::GetLongPathNameW;

    let raw_w: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let needed = unsafe { GetLongPathNameW(raw_w.as_ptr(), std::ptr::null_mut(), 0) };
    if needed > 0 && needed < 32_768 {
        let mut buf = vec![0u16; needed as usize];
        let written = unsafe { GetLongPathNameW(raw_w.as_ptr(), buf.as_mut_ptr(), needed) };
        if written > 0 && (written as usize) < buf.len() {
            return OsString::from_wide(&buf[..written as usize])
                .to_string_lossy()
                .into_owned();
        }
    }
    path.to_string_lossy().into_owned()
}

fn normalize_for_system_check(path: &Path) -> String {
    let mut raw = path.to_string_lossy().replace('/', "\\");
    if let Some(rest) = raw.strip_prefix(r"\\?\") {
        raw = rest.to_string();
    } else if let Some(rest) = raw.strip_prefix(r"\\.\") {
        raw = rest.to_string();
    }
    let norm = lexical_normalize_path(&raw);
    #[cfg(windows)]
    let expanded = if norm.contains('~') && !crate::platform::is_unc_path(Path::new(&norm)) {
        lexical_normalize_path(&resolve_long_path_best_effort(Path::new(&norm)))
    } else {
        norm
    };
    #[cfg(not(windows))]
    let expanded = norm;
    expanded.trim_end_matches('\\').to_lowercase()
}

/// Returns `true` if `path` is a filesystem root (`C:\`, `D:\`, `/`, `\\?\C:\`, `\\.\C:\`).
pub fn is_drive_root_path(path: &Path) -> bool {
    let stripped = normalize_for_system_check(path);
    if stripped.is_empty() {
        return true;
    }
    let b = stripped.as_bytes();
    b.len() == 2 && b[1] == b':' && b[0].is_ascii_alphabetic()
}

/// Returns `true` for drive roots, critical Windows OS directories (including nested paths,
/// 8.3 short names like `PROGRA~1`, `\\.\C:\Windows`, dot segments), and `X:\Users`.
pub fn is_protected_system_path(path: &Path) -> bool {
    if is_drive_root_path(path) {
        return true;
    }
    let stripped = normalize_for_system_check(path);
    let bytes = stripped.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return false;
    }
    let after_root = &stripped[3..];
    let (first_seg, has_children) = match after_root.split_once('\\') {
        Some((first, rest)) => (first, !rest.is_empty()),
        None => (after_root, false),
    };
    if first_seg == "users" {
        return !has_children
            || !after_root
                .split_once('\\')
                .is_some_and(|(_, rest)| rest.contains('\\'));
    }
    matches!(
        first_seg,
        "windows"
            | "program files"
            | "program files (x86)"
            | "programdata"
            | "system volume information"
            | "$recycle.bin"
            | "recovery"
            | "boot"
    )
}

fn path_exists_no_follow(path: &Path) -> bool {
    fs::symlink_metadata(to_extended_path(path)).is_ok()
}

pub fn ensure_no_symlink_components(path: &Path) -> io::Result<()> {
    let norm_buf = if cfg!(windows) {
        PathBuf::from(lexical_normalize_path(&path.to_string_lossy()))
    } else {
        path.to_path_buf()
    };
    let mut cur = PathBuf::new();
    for comp in norm_buf.components() {
        cur.push(comp.as_os_str());
        if matches!(comp, std::path::Component::Normal(_)) {
            if let Ok(meta) = fs::symlink_metadata(to_extended_path(&cur)) {
                if meta.file_type().is_symlink() {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        format!("Refusing to traverse symlink/junction '{}'", cur.display()),
                    ));
                }
            }
        }
    }
    Ok(())
}

pub fn ensure_safe_dir_chain(root: &Path, rel: &Path) -> io::Result<PathBuf> {
    ensure_no_symlink_components(root)?;
    let mut cur = root.to_path_buf();
    for comp in rel.components() {
        match comp {
            std::path::Component::Normal(seg) => {
                cur.push(seg);
                let ext_cur = to_extended_path(&cur);
                if let Ok(meta) = fs::symlink_metadata(&ext_cur) {
                    if meta.file_type().is_symlink() || !meta.is_dir() {
                        return Err(io::Error::new(
                            io::ErrorKind::Unsupported,
                            format!(
                                "Refusing to traverse symlink/junction or non-directory '{}'",
                                cur.display()
                            ),
                        ));
                    }
                } else {
                    fs::create_dir(&ext_cur)?;
                }
            }
            std::path::Component::CurDir => {}
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Unsafe relative directory component",
                ));
            }
        }
    }
    Ok(cur)
}

/// Checks whether two paths refer to the exact same physical file (including via
/// case differences on Windows or hardlinks). Symlinks/junctions are never followed.
#[cfg(windows)]
pub fn same_physical_file(a: &Path, b: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    if same_path_ci(a, b) {
        return true;
    }
    if fs::symlink_metadata(to_extended_path(a)).is_ok_and(|m| m.file_type().is_symlink())
        || fs::symlink_metadata(to_extended_path(b)).is_ok_and(|m| m.file_type().is_symlink())
    {
        return false;
    }
    let ca = fs::canonicalize(to_extended_path(a));
    let cb = fs::canonicalize(to_extended_path(b));
    if let (Ok(ref pa), Ok(ref pb)) = (ca, cb) {
        if same_path_ci(pa, pb) {
            return true;
        }
    }

    let open_info = |p: &Path| -> Option<BY_HANDLE_FILE_INFORMATION> {
        let f = fs::OpenOptions::new()
            .access_mode(0)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(to_extended_path(p))
            .ok()?;
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        let ok = unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) };
        if ok != 0 {
            Some(info)
        } else {
            None
        }
    };

    if let (Some(ia), Some(ib)) = (open_info(a), open_info(b)) {
        return ia.dwVolumeSerialNumber == ib.dwVolumeSerialNumber
            && ia.nFileIndexHigh == ib.nFileIndexHigh
            && ia.nFileIndexLow == ib.nFileIndexLow;
    }
    false
}

#[cfg(not(windows))]
pub fn same_physical_file(a: &Path, b: &Path) -> bool {
    if same_path_ci(a, b) {
        return true;
    }
    if fs::symlink_metadata(a).is_ok_and(|m| m.file_type().is_symlink())
        || fs::symlink_metadata(b).is_ok_and(|m| m.file_type().is_symlink())
    {
        return false;
    }
    if let (Ok(pa), Ok(pb)) = (fs::canonicalize(a), fs::canonicalize(b)) {
        return pa == pb;
    }
    false
}

/// Removes duplicate selections and drops any child path whose ancestor folder is already
/// present in `paths` (prevents double-copy/double-zip and delete errors from flat Search lists).
pub fn deduplicate_selected_paths(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut indexed: Vec<(usize, String, PathBuf)> = paths
        .iter()
        .enumerate()
        .map(|(i, p)| (i, path_key(p), p.clone()))
        .collect();
    indexed.sort_by_key(|(_, k, _)| k.len());

    let mut kept_keys: Vec<String> = Vec::with_capacity(indexed.len());
    let mut kept: Vec<(usize, PathBuf)> = Vec::with_capacity(indexed.len());

    for (orig_idx, key, path) in indexed {
        let covered = kept_keys.iter().any(|anc| {
            if key == *anc {
                return true;
            }
            if anc.ends_with('\\') {
                key.starts_with(anc.as_str())
            } else {
                key.starts_with(anc.as_str()) && key.as_bytes().get(anc.len()) == Some(&b'\\')
            }
        });
        if !covered {
            kept_keys.push(key);
            kept.push((orig_idx, path));
        }
    }

    kept.sort_by_key(|(i, _)| *i);
    kept.into_iter().map(|(_, p)| p).collect()
}

fn canonicalize_best_effort(path: &Path) -> PathBuf {
    let ext = to_extended_path(path);
    if let Ok(canon) = fs::canonicalize(&ext) {
        return canon;
    }
    // For non-existent targets (e.g. a new `.zip` file), canonicalize the nearest existing
    // ancestor so Windows 8.3 short names (`RUNNER~1`) and symlinks still normalize identically.
    let mut tail: Vec<OsString> = Vec::new();
    let mut cur = path;
    while let Some(name) = cur.file_name() {
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            break;
        };
        if let Ok(mut canon_parent) = fs::canonicalize(to_extended_path(parent)) {
            for part in tail.into_iter().rev() {
                canon_parent.push(part);
            }
            return canon_parent;
        }
        cur = parent;
    }
    path.to_path_buf()
}

pub fn is_descendant(src: &Path, dest: &Path) -> bool {
    let src_canon = canonicalize_best_effort(src);
    let dest_canon = canonicalize_best_effort(dest);
    let s = path_key(&src_canon);
    let d = path_key(&dest_canon);
    if d == s {
        return true;
    }
    if s.ends_with('\\') {
        d.starts_with(&s)
    } else {
        d.starts_with(&s) && d.as_bytes().get(s.len()) == Some(&b'\\')
    }
}

/// Returns filenames that would collide with existing entries in `dest_dir` OR with
/// another source item in the same batch (e.g. multi-folder Search Cut/Copy).
pub fn find_conflicts(sources: &[PathBuf], dest_dir: &Path) -> Vec<String> {
    let deduped = deduplicate_selected_paths(sources);
    let mut conflicts = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();

    for src in &deduped {
        let Some(name_os) = src.file_name() else {
            continue;
        };
        let key = name_key(name_os);
        let name_display = name_os.to_string_lossy().into_owned();
        let same_parent = src.parent().is_some_and(|p| same_path_ci(p, dest_dir));

        if !seen_names.insert(key) {
            conflicts.push(format!("{name_display} (duplicate in selection)"));
            continue;
        }
        if same_parent {
            continue;
        }
        if path_exists_no_follow(&dest_dir.join(name_os)) {
            conflicts.push(name_display);
        }
    }
    conflicts
}

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let upper = stem.to_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "CONIN$"
            | "CONOUT$"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM0"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "COM\u{00B9}"
            | "COM\u{00B2}"
            | "COM\u{00B3}"
            | "LPT0"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
            | "LPT\u{00B9}"
            | "LPT\u{00B2}"
            | "LPT\u{00B3}"
    )
}

pub fn validate_entry_name(name: &str) -> io::Result<&str> {
    if name.chars().any(crate::entry::is_dangerous_display_char) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Name contains invalid control or invisible Unicode characters",
        ));
    }
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid file or folder name",
        ));
    }
    if trimmed.encode_utf16().count() > 255 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Name exceeds the 255 UTF-16 character Windows limit",
        ));
    }
    if trimmed.ends_with('.') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Name cannot end with a trailing dot on Windows",
        ));
    }
    let bad_chars = ['/', '\\', ':', '*', '?', '"', '<', '>', '|'];
    if trimmed.chars().any(|c| bad_chars.contains(&c)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Name contains invalid or control characters (\\ / : * ? \" < > |)",
        ));
    }
    if is_windows_reserved_name(trimmed) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("'{trimmed}' is a reserved Windows device name"),
        ));
    }
    Ok(trimmed)
}

pub fn validate_archive_segment(raw: &str) -> io::Result<&str> {
    if raw != raw.trim() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Archive entry segment has leading or trailing whitespace",
        ));
    }
    if raw.chars().any(|c| {
        (c as u32) < 0x20
            || c == '\x7f'
            || matches!(
                c,
                '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{061C}'
                    | '\u{2028}'
                    | '\u{2029}'
                    | '\u{200B}'..='\u{200D}'
                    | '\u{FEFF}'
                    | '\u{00AD}'
            )
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Archive entry segment contains unsafe Unicode or control characters",
        ));
    }
    validate_entry_name(raw)
}

pub fn create_dir(parent: &Path, name: &str) -> io::Result<PathBuf> {
    let valid = validate_entry_name(name)?;
    ensure_no_symlink_components(parent)?;
    let target = parent.join(valid);
    fs::create_dir(to_extended_path(&target))?;
    Ok(target)
}

pub fn create_file(parent: &Path, name: &str) -> io::Result<PathBuf> {
    let valid = validate_entry_name(name)?;
    ensure_no_symlink_components(parent)?;
    let target = parent.join(valid);
    let ext_target = to_extended_path(&target);
    if path_exists_no_follow(&target) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "A file with that name already exists",
        ));
    }
    File::create_new(&ext_target)?;
    Ok(target)
}

pub fn rename_item(path: &Path, new_name: &str) -> io::Result<PathBuf> {
    let valid = validate_entry_name(new_name)?;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Cannot rename root path"))?;
    ensure_no_symlink_components(parent)?;
    let target = parent.join(valid);
    if target == path {
        return Ok(target);
    }
    let ext_target = to_extended_path(&target);
    if path_exists_no_follow(&target) {
        // On Windows, Unicode case-only renames (café -> CAFÉ) make target exist.
        let same_case_insensitive = path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase() == valid.to_lowercase())
            .unwrap_or(false);
        if !same_case_insensitive {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "An item with that name already exists",
            ));
        }
    }
    fs::rename(to_extended_path(path), &ext_target)?;
    Ok(target)
}

pub fn unique_dest_path_os(dir: &Path, file_name: &OsStr) -> PathBuf {
    let candidate = dir.join(file_name);
    if !path_exists_no_follow(&candidate) {
        return candidate;
    }
    let p = Path::new(file_name);
    let stem = p.file_stem().unwrap_or(file_name);
    let ext = p.extension();

    for idx in 2..10_000 {
        let mut next_name = OsString::from(stem);
        next_name.push(format!(" ({idx})"));
        if let Some(e) = ext {
            next_name.push(".");
            next_name.push(e);
        }
        let next = dir.join(&next_name);
        if !path_exists_no_follow(&next) {
            return next;
        }
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut fallback = OsString::from(stem);
    fallback.push(format!(" (copy-{}-{seq})", std::process::id()));
    if let Some(e) = ext {
        fallback.push(".");
        fallback.push(e);
    }
    dir.join(fallback)
}

pub fn unique_dest_path(dir: &Path, file_name: &str) -> PathBuf {
    unique_dest_path_os(dir, OsStr::new(file_name))
}

struct TempFileGuard {
    path: PathBuf,
    armed: bool,
}
impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }
    fn disarm(&mut self) {
        self.armed = false;
    }
}
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(windows)]
fn clear_readonly_attr(path: &Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileAttributesW, SetFileAttributesW, FILE_ATTRIBUTE_READONLY, INVALID_FILE_ATTRIBUTES,
    };

    let wide: Vec<u16> = to_extended_path(path)
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let attrs = GetFileAttributesW(wide.as_ptr());
        if attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_READONLY) != 0 {
            let _ = SetFileAttributesW(wide.as_ptr(), attrs & !FILE_ATTRIBUTE_READONLY);
        }
    }
}

#[cfg(not(windows))]
fn clear_readonly_attr(_path: &Path) {}

#[cfg(windows)]
fn atomic_replace_file(tmp: &Path, dst: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let ext_dst = to_extended_path(dst);
    if let Ok(dm) = fs::symlink_metadata(&ext_dst) {
        if dm.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Refusing to overwrite symlink or junction",
            ));
        }
        clear_readonly_attr(&ext_dst);
    }
    let tmp_w: Vec<u16> = to_extended_path(tmp)
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let dst_w: Vec<u16> = ext_dst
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
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
fn atomic_replace_file(tmp: &Path, dst: &Path) -> io::Result<()> {
    fs::rename(tmp, dst)
}

fn collect_stats(sources: &[PathBuf], cancel: &AtomicBool) -> (usize, u64) {
    let mut items = 0usize;
    let mut bytes = 0u64;
    let mut stack: Vec<PathBuf> = sources.to_vec();

    while let Some(path) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(meta) = fs::symlink_metadata(to_extended_path(&path)) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            items += 1;
        } else if meta.is_file() {
            items += 1;
            bytes = bytes.saturating_add(meta.len());
        } else if meta.is_dir() {
            items += 1;
            if let Ok(rd) = fs::read_dir(to_extended_path(&path)) {
                for entry in rd.flatten() {
                    stack.push(entry.path());
                }
            }
        }
    }
    (items.max(1), bytes)
}

struct CopyCtx<'a> {
    buf: &'a mut [u8],
    policy: ConflictPolicy,
    cancel: &'a AtomicBool,
    done_items: usize,
    total_items: usize,
    done_bytes: u64,
    total_bytes: u64,
}

/// Crash-safe, cancel-safe, MotW-preserving file copy using a temporary sibling file
/// with `sync_data()` and atomic replace. Never truncates `dst` on Cancel or Disk Full.
fn copy_file_stream(
    src: &Path,
    dst: &Path,
    ctx: &mut CopyCtx<'_>,
    current_name: &str,
    on_progress: &mut impl FnMut(TransferProgress),
) -> io::Result<bool> {
    if same_physical_file(src, dst) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Refusing to overwrite '{current_name}' with itself"),
        ));
    }

    let ext_src = to_extended_path(src);
    let src_meta = fs::symlink_metadata(&ext_src)?;
    if src_meta.file_type().is_symlink() || !src_meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("Skipped non-regular file or symlink '{current_name}'"),
        ));
    }

    let parent = dst.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "Destination has no parent dir")
    })?;
    if let Ok(pm) = fs::symlink_metadata(to_extended_path(parent)) {
        if pm.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("Refusing to write into symlink/junction parent for '{current_name}'"),
            ));
        }
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{}.{}.rdir.tmp", std::process::id(), seq));
    let ext_tmp = to_extended_path(&tmp_path);

    let mut reader = File::open(&ext_src)?;
    let mut writer = File::create_new(&ext_tmp)?;
    let mut tmp_guard = TempFileGuard::new(ext_tmp.clone());

    loop {
        if ctx.cancel.load(Ordering::Relaxed) {
            drop(writer);
            return Ok(false);
        }
        let read = reader.read(ctx.buf)?;
        if read == 0 {
            break;
        }
        writer.write_all(&ctx.buf[..read])?;
        ctx.done_bytes = ctx.done_bytes.saturating_add(read as u64);
        on_progress(TransferProgress {
            done_items: ctx.done_items,
            total_items: ctx.total_items,
            done_bytes: ctx.done_bytes,
            total_bytes: ctx.total_bytes,
            current_name: current_name.to_string(),
        });
    }
    writer.flush()?;
    writer.sync_data()?;
    if let Ok(modified) = src_meta.modified() {
        let _ = writer.set_modified(modified);
    }
    drop(writer);
    drop(reader);

    // Preserve Windows Mark-of-the-Web (:Zone.Identifier) or stamp ZoneId=3 from network sources.
    crate::platform::ensure_motw_on_copy(&ext_src, &ext_tmp);

    // Atomic replace ensures existing `dst` stays untouched on any error before this line.
    atomic_replace_file(&ext_tmp, dst)?;
    tmp_guard.disarm();
    Ok(true)
}

fn resolve_target_os(dest_dir: &Path, name: &OsStr, policy: ConflictPolicy) -> Option<PathBuf> {
    let raw = dest_dir.join(name);
    if !path_exists_no_follow(&raw) {
        return Some(raw);
    }
    match policy {
        ConflictPolicy::AutoRename => Some(unique_dest_path_os(dest_dir, name)),
        ConflictPolicy::Overwrite => Some(raw),
        ConflictPolicy::Skip => None,
    }
}

fn next_unique_candidate(dest_dir: &Path, name: &OsStr, used_targets: &HashSet<String>) -> PathBuf {
    let p = Path::new(name);
    let stem = p.file_stem().unwrap_or(name);
    let ext = p.extension();
    for tries in 2..10_000usize {
        let mut next_name = OsString::from(stem);
        next_name.push(format!(" ({tries})"));
        if let Some(e) = ext {
            next_name.push(".");
            next_name.push(e);
        }
        let candidate = dest_dir.join(next_name);
        if !used_targets.contains(&path_key(&candidate)) && !path_exists_no_follow(&candidate) {
            return candidate;
        }
    }
    loop {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let mut next_name = OsString::from(stem);
        next_name.push(format!(" (copy-{}-{seq})", std::process::id()));
        if let Some(e) = ext {
            next_name.push(".");
            next_name.push(e);
        }
        let candidate = dest_dir.join(next_name);
        if !used_targets.contains(&path_key(&candidate)) && !path_exists_no_follow(&candidate) {
            return candidate;
        }
    }
}

fn resolve_unique_in_batch(
    dest_dir: &Path,
    name: &OsStr,
    policy: ConflictPolicy,
    used_targets: &mut HashSet<String>,
) -> Option<(PathBuf, bool)> {
    let raw = dest_dir.join(name);
    let raw_key = path_key(&raw);
    let exists = path_exists_no_follow(&raw);

    // Never allow two source items from the same batch to overwrite each other
    // or collide with an existing file on disk.
    if used_targets.contains(&raw_key) {
        if policy == ConflictPolicy::Skip {
            return None;
        }
        let candidate = next_unique_candidate(dest_dir, name, used_targets);
        used_targets.insert(path_key(&candidate));
        return Some((candidate, false));
    }

    if !exists {
        used_targets.insert(raw_key);
        return Some((raw, false));
    }

    match policy {
        ConflictPolicy::AutoRename => {
            let candidate = next_unique_candidate(dest_dir, name, used_targets);
            used_targets.insert(path_key(&candidate));
            Some((candidate, false))
        }
        ConflictPolicy::Overwrite => {
            used_targets.insert(raw_key);
            Some((raw, true))
        }
        ConflictPolicy::Skip => None,
    }
}

/// Iterative heap-worklist copy (eliminates STATUS_STACK_OVERFLOW on deep NTFS trees).
/// Returns `Ok((not_cancelled, skipped_any))`.
fn copy_tree_iterative(
    root_src: &Path,
    root_dst: &Path,
    ctx: &mut CopyCtx<'_>,
    on_progress: &mut impl FnMut(TransferProgress),
) -> io::Result<(bool, bool)> {
    let mut stack: Vec<(PathBuf, PathBuf)> = vec![(root_src.to_path_buf(), root_dst.to_path_buf())];
    let mut skipped_any = false;

    while let Some((src, dst)) = stack.pop() {
        if ctx.cancel.load(Ordering::Relaxed) {
            return Ok((false, skipped_any));
        }
        let meta = fs::symlink_metadata(to_extended_path(&src))?;
        let name = src
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        if meta.file_type().is_symlink() {
            if src == root_src {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!("Skipped symlink/junction '{name}'"),
                ));
            }
            skipped_any = true;
            continue;
        }

        if meta.is_dir() {
            ensure_no_symlink_components(&dst)?;
            let ext_dst = to_extended_path(&dst);
            if let Ok(dst_meta) = fs::symlink_metadata(&ext_dst) {
                if dst_meta.file_type().is_symlink() || !dst_meta.is_dir() {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        format!("Refusing to copy into symlink/junction or non-directory '{name}'"),
                    ));
                }
            } else {
                fs::create_dir(&ext_dst)?;
            }
            ctx.done_items += 1;
            on_progress(TransferProgress {
                done_items: ctx.done_items,
                total_items: ctx.total_items,
                done_bytes: ctx.done_bytes,
                total_bytes: ctx.total_bytes,
                current_name: name,
            });
            for child in fs::read_dir(to_extended_path(&src))? {
                if ctx.cancel.load(Ordering::Relaxed) {
                    return Ok((false, skipped_any));
                }
                let child = child?;
                let child_src = child.path();
                let child_name = child.file_name();
                let Some(child_dst) = resolve_target_os(&dst, &child_name, ctx.policy) else {
                    skipped_any = true;
                    continue;
                };
                stack.push((child_src, child_dst));
            }
        } else if meta.is_file() {
            let ok = copy_file_stream(&src, &dst, ctx, &name, on_progress)?;
            if !ok {
                return Ok((false, skipped_any));
            }
            ctx.done_items += 1;
            on_progress(TransferProgress {
                done_items: ctx.done_items,
                total_items: ctx.total_items,
                done_bytes: ctx.done_bytes,
                total_bytes: ctx.total_bytes,
                current_name: name,
            });
        } else {
            skipped_any = true;
        }
    }
    Ok((true, skipped_any))
}

pub fn copy_items(
    sources: &[PathBuf],
    dest_dir: &Path,
    policy: ConflictPolicy,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(TransferProgress),
) -> OpResult {
    if let Err(e) = ensure_no_symlink_components(dest_dir) {
        return OpResult {
            completed: 0,
            cancelled: false,
            errors: vec![e.to_string()],
            moved_or_created: Vec::new(),
            overwritten_targets: Vec::new(),
        };
    }
    let deduped = deduplicate_selected_paths(sources);
    let (total_items, total_bytes) = collect_stats(&deduped, cancel);
    let mut completed = 0usize;
    let mut errors = Vec::new();
    let mut moved_or_created = Vec::new();
    let mut overwritten_targets = Vec::new();
    let mut used_targets: HashSet<String> = HashSet::new();
    let mut buf = vec![0u8; COPY_BUF_SIZE];
    let mut ctx = CopyCtx {
        buf: &mut buf,
        policy,
        cancel,
        done_items: 0,
        total_items,
        done_bytes: 0,
        total_bytes,
    };

    for src in &deduped {
        if cancel.load(Ordering::Relaxed) {
            return OpResult {
                completed,
                cancelled: true,
                errors,
                moved_or_created,
                overwritten_targets,
            };
        }
        let Some(name_os) = src.file_name() else {
            errors.push(format!("Invalid source path: {}", src.display()));
            continue;
        };
        let name = name_os.to_string_lossy().into_owned();
        let Ok(src_meta) = fs::symlink_metadata(to_extended_path(src)) else {
            errors.push(format!("Source not found: '{name}'"));
            continue;
        };
        if src_meta.is_dir() && !src_meta.file_type().is_symlink() && is_descendant(src, dest_dir) {
            errors.push(format!("Cannot copy folder '{name}' into itself"));
            continue;
        }
        // Prevent self-overwrite when copying a file onto its own physical location.
        let effective_policy = if path_exists_no_follow(&dest_dir.join(name_os))
            && same_physical_file(src, &dest_dir.join(name_os))
        {
            ConflictPolicy::AutoRename
        } else {
            policy
        };
        let Some((target, was_overwritten)) =
            resolve_unique_in_batch(dest_dir, name_os, effective_policy, &mut used_targets)
        else {
            continue;
        };
        match copy_tree_iterative(src, &target, &mut ctx, &mut on_progress) {
            Ok((true, _skipped)) => {
                completed += 1;
                if was_overwritten {
                    overwritten_targets.push(target.clone());
                }
                moved_or_created.push((src.clone(), target));
            }
            Ok((false, _)) => {
                return OpResult {
                    completed,
                    cancelled: true,
                    errors,
                    moved_or_created,
                    overwritten_targets,
                };
            }
            Err(e) => errors.push(format!("Copy '{name}' failed: {e}")),
        }
    }

    OpResult {
        completed,
        cancelled: false,
        errors,
        moved_or_created,
        overwritten_targets,
    }
}

/// Iterative post-order removal (eliminates STATUS_STACK_OVERFLOW on deep NTFS trees).
fn remove_path_force_readonly(root: &Path, cancel: &AtomicBool) -> io::Result<()> {
    if let Some(parent) = root.parent() {
        ensure_no_symlink_components(parent)?;
    }
    let mut stack: Vec<(PathBuf, bool)> = vec![(root.to_path_buf(), false)];
    while let Some((path, visited)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
        }
        let ext = to_extended_path(&path);
        if visited {
            clear_readonly_attr(&ext);
            fs::remove_dir(&ext)?;
            continue;
        }
        let meta = fs::symlink_metadata(&ext)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
            if meta.file_type().is_symlink() {
                clear_readonly_attr(&ext);
                if (meta.file_attributes() & FILE_ATTRIBUTE_DIRECTORY) != 0 {
                    fs::remove_dir(&ext)?;
                } else {
                    fs::remove_file(&ext)?;
                }
                continue;
            }
        }
        #[cfg(not(windows))]
        {
            if meta.file_type().is_symlink() {
                fs::remove_file(&ext)?;
                continue;
            }
        }
        if meta.is_dir() {
            stack.push((path.clone(), true));
            for entry in fs::read_dir(&ext)? {
                if cancel.load(Ordering::Relaxed) {
                    return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
                }
                let child = entry?.path();
                stack.push((child, false));
            }
        } else {
            clear_readonly_attr(&ext);
            fs::remove_file(&ext)?;
        }
    }
    Ok(())
}

pub fn move_items(
    sources: &[PathBuf],
    dest_dir: &Path,
    policy: ConflictPolicy,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(TransferProgress),
) -> OpResult {
    if let Err(e) = ensure_no_symlink_components(dest_dir) {
        return OpResult {
            completed: 0,
            cancelled: false,
            errors: vec![e.to_string()],
            moved_or_created: Vec::new(),
            overwritten_targets: Vec::new(),
        };
    }
    let deduped = deduplicate_selected_paths(sources);
    let mut completed = 0usize;
    let mut errors = Vec::new();
    let mut moved_or_created = Vec::new();
    let mut overwritten_targets = Vec::new();
    let mut used_targets: HashSet<String> = HashSet::new();
    let total_items = deduped.len().max(1);

    for (idx, src) in deduped.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return OpResult {
                completed,
                cancelled: true,
                errors,
                moved_or_created,
                overwritten_targets,
            };
        }
        let Some(name_os) = src.file_name() else {
            errors.push(format!("Invalid source path: {}", src.display()));
            continue;
        };
        let name = name_os.to_string_lossy().into_owned();
        if src.parent().is_some_and(|p| same_path_ci(p, dest_dir)) {
            continue;
        }
        let Ok(src_meta) = fs::symlink_metadata(to_extended_path(src)) else {
            errors.push(format!("Source not found: '{name}'"));
            continue;
        };
        if src_meta.is_dir() && !src_meta.file_type().is_symlink() && is_descendant(src, dest_dir) {
            errors.push(format!("Cannot move folder '{name}' into itself"));
            continue;
        }
        let raw_target = dest_dir.join(name_os);
        if path_exists_no_follow(&raw_target) && same_physical_file(src, &raw_target) {
            continue;
        }
        let Some((target, was_overwritten)) =
            resolve_unique_in_batch(dest_dir, name_os, policy, &mut used_targets)
        else {
            continue;
        };
        if let Ok(tm) = fs::symlink_metadata(to_extended_path(&target)) {
            if tm.file_type().is_symlink() {
                errors.push(format!("Refusing to overwrite symlink/junction '{name}'"));
                continue;
            }
        }

        on_progress(TransferProgress {
            done_items: idx,
            total_items,
            done_bytes: 0,
            total_bytes: 0,
            current_name: name.clone(),
        });

        // Fast path: atomic rename on same volume.
        let rename_err = match fs::rename(to_extended_path(src), to_extended_path(&target)) {
            Ok(()) => {
                completed += 1;
                if was_overwritten {
                    overwritten_targets.push(target.clone());
                }
                moved_or_created.push((src.clone(), target));
                continue;
            }
            Err(e) => e,
        };
        // Fast path: same-volume overwrite of a read-only regular file.
        if was_overwritten
            && src_meta.is_file()
            && fs::symlink_metadata(to_extended_path(&target))
                .is_ok_and(|tm| !tm.file_type().is_symlink() && tm.is_file())
            && atomic_replace_file(src, &target).is_ok()
        {
            completed += 1;
            overwritten_targets.push(target.clone());
            moved_or_created.push((src.clone(), target));
            continue;
        }

        // Only fall back to copy+delete on cross-volume moves (ERROR_NOT_SAME_DEVICE = 17,
        // EXDEV = 18) or directory merges when overwriting. Never copy+partial-delete on
        // same-volume sharing violations / locked files!
        let is_cross_device = if cfg!(windows) {
            rename_err.raw_os_error() == Some(17)
        } else {
            rename_err.raw_os_error() == Some(18)
        };
        let is_dir_merge = was_overwritten
            && src_meta.is_dir()
            && fs::symlink_metadata(to_extended_path(&target))
                .is_ok_and(|tm| !tm.file_type().is_symlink() && tm.is_dir());
        if !is_cross_device && !is_dir_merge {
            errors.push(format!("Move '{name}' failed: {rename_err}"));
            continue;
        }

        // Cross-volume fallback: crash-safe copy (with sync_data) to explicit target, then delete source.
        let mut buf = vec![0u8; COPY_BUF_SIZE];
        let (sub_items, sub_bytes) = collect_stats(std::slice::from_ref(src), cancel);
        let mut ctx = CopyCtx {
            buf: &mut buf,
            policy,
            cancel,
            done_items: 0,
            total_items: sub_items,
            done_bytes: 0,
            total_bytes: sub_bytes,
        };
        match copy_tree_iterative(src, &target, &mut ctx, &mut on_progress) {
            Ok((true, false)) => {
                // Only remove source after 100% complete copy with zero skipped entries.
                match remove_path_force_readonly(src, cancel) {
                    Ok(()) => {
                        completed += 1;
                        if was_overwritten {
                            overwritten_targets.push(target.clone());
                        }
                        moved_or_created.push((src.clone(), target));
                    }
                    Err(e) => {
                        errors.push(format!("Copied '{name}' but failed to remove source: {e}"))
                    }
                }
            }
            Ok((true, true)) => {
                errors.push(format!(
                    "Copied '{name}' with skipped items (symlinks/conflicts); source kept intact"
                ));
            }
            Ok((false, _)) => {
                if !was_overwritten {
                    let _ = remove_path_force_readonly(&target, &AtomicBool::new(false));
                }
                return OpResult {
                    completed,
                    cancelled: true,
                    errors,
                    moved_or_created,
                    overwritten_targets,
                };
            }
            Err(e) => {
                if !was_overwritten {
                    let _ = remove_path_force_readonly(&target, &AtomicBool::new(false));
                }
                errors.push(format!(
                    "Move '{name}' stopped ({e}); source file/folder is still intact"
                ));
            }
        }
    }

    OpResult {
        completed,
        cancelled: false,
        errors,
        moved_or_created,
        overwritten_targets,
    }
}

/// Safe deletion with batch cancellation: moves files and folders into the OS Recycle Bin / Trash.
pub fn trash_items_cancellable(
    paths: &[PathBuf],
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(TransferProgress),
) -> OpResult {
    let deduped = deduplicate_selected_paths(paths);
    if deduped.is_empty() {
        return OpResult {
            completed: 0,
            cancelled: false,
            errors: Vec::new(),
            moved_or_created: Vec::new(),
            overwritten_targets: Vec::new(),
        };
    }

    let mut valid_paths = Vec::with_capacity(deduped.len());
    let mut errors = Vec::new();
    for p in deduped {
        if is_drive_root_path(&p) || is_protected_system_path(&p) {
            errors.push(format!(
                "Refusing to delete protected path: {}",
                p.display()
            ));
        } else {
            valid_paths.push(p);
        }
    }

    let total_items = valid_paths.len().max(1);
    let mut completed = 0usize;
    let mut moved_or_created = Vec::new();

    for chunk in valid_paths.chunks(TRASH_BATCH_SIZE) {
        if cancel.load(Ordering::Relaxed) {
            return OpResult {
                completed,
                cancelled: true,
                errors,
                moved_or_created,
                overwritten_targets: Vec::new(),
            };
        }
        let current_name = chunk
            .first()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        on_progress(TransferProgress {
            done_items: completed,
            total_items,
            done_bytes: 0,
            total_bytes: 0,
            current_name,
        });
        let norm_chunk: Vec<PathBuf> = chunk
            .iter()
            .map(|p| crate::platform::normalize_shell_path(p))
            .collect();
        match trash::delete_all(&norm_chunk) {
            Ok(()) => {
                completed += chunk.len();
                for p in chunk {
                    moved_or_created.push((p.clone(), p.clone()));
                }
            }
            Err(_) => {
                // Fall back per-item so Undo tracks every file that actually reached Recycle Bin.
                for (orig, norm) in chunk.iter().zip(norm_chunk.iter()) {
                    if cancel.load(Ordering::Relaxed) {
                        return OpResult {
                            completed,
                            cancelled: true,
                            errors,
                            moved_or_created,
                            overwritten_targets: Vec::new(),
                        };
                    }
                    match trash::delete(norm) {
                        Ok(()) => {
                            completed += 1;
                            moved_or_created.push((orig.clone(), orig.clone()));
                        }
                        Err(e) => {
                            let name = orig
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| orig.display().to_string());
                            errors.push(format!("Recycle Bin failed for '{name}': {e}"));
                        }
                    }
                }
            }
        }
    }

    OpResult {
        completed,
        cancelled: false,
        errors,
        moved_or_created,
        overwritten_targets: Vec::new(),
    }
}

/// Safe deletion convenience wrapper: moves files and folders into the OS Recycle Bin / Trash.
pub fn trash_items(paths: &[PathBuf]) -> OpResult {
    trash_items_cancellable(paths, &AtomicBool::new(false), |_| {})
}

/// Permanent deletion (only invoked after explicit Shift+Delete confirmation).
/// Safely unlinks directory symlinks/junctions without deleting targets and clears
/// Read-Only attributes so folders like `.git` are not left half-deleted.
pub fn delete_permanent(
    paths: &[PathBuf],
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(TransferProgress),
) -> OpResult {
    let deduped = deduplicate_selected_paths(paths);
    let total_items = deduped.len().max(1);
    let mut completed = 0usize;
    let mut errors = Vec::new();
    let mut deleted = Vec::new();

    for (idx, path) in deduped.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return OpResult {
                completed,
                cancelled: true,
                errors,
                moved_or_created: deleted,
                overwritten_targets: Vec::new(),
            };
        }
        if is_drive_root_path(path) || is_protected_system_path(path) {
            errors.push(format!(
                "Refusing to delete protected path: {}",
                path.display()
            ));
            continue;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        on_progress(TransferProgress {
            done_items: idx,
            total_items,
            done_bytes: 0,
            total_bytes: 0,
            current_name: name.clone(),
        });
        match remove_path_force_readonly(path, cancel) {
            Ok(()) => {
                completed += 1;
                deleted.push((path.clone(), path.clone()));
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                return OpResult {
                    completed,
                    cancelled: true,
                    errors,
                    moved_or_created: deleted,
                    overwritten_targets: Vec::new(),
                };
            }
            Err(e) => errors.push(format!("Delete '{name}' failed: {e}")),
        }
    }

    OpResult {
        completed,
        cancelled: false,
        errors,
        moved_or_created: deleted,
        overwritten_targets: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("rdir_test_{tag}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn create_rename_copy_move_delete_roundtrip() {
        let root = make_temp_dir("roundtrip");
        let sub = create_dir(&root, "sub").unwrap();
        let file = create_file(&root, "hello.txt").unwrap();
        fs::write(&file, b"hello rdir").unwrap();

        let renamed = rename_item(&file, "world.txt").unwrap();
        assert_eq!(renamed.file_name().unwrap(), "world.txt");

        let cancel = AtomicBool::new(false);
        let copy_res = copy_items(
            std::slice::from_ref(&renamed),
            &sub,
            ConflictPolicy::AutoRename,
            &cancel,
            |_| {},
        );
        assert_eq!(copy_res.completed, 1);
        assert!(copy_res.errors.is_empty());
        assert!(sub.join("world.txt").exists());

        // Auto-rename conflict check
        let copy_res2 = copy_items(
            std::slice::from_ref(&renamed),
            &sub,
            ConflictPolicy::AutoRename,
            &cancel,
            |_| {},
        );
        assert_eq!(copy_res2.completed, 1);
        assert!(sub.join("world (2).txt").exists());

        // Self-copy protection
        let self_res = copy_items(
            std::slice::from_ref(&sub),
            &sub,
            ConflictPolicy::AutoRename,
            &cancel,
            |_| {},
        );
        assert!(!self_res.errors.is_empty());

        // Move check
        let dst = create_dir(&root, "dst").unwrap();
        let mv = move_items(
            std::slice::from_ref(&renamed),
            &dst,
            ConflictPolicy::AutoRename,
            &cancel,
            |_| {},
        );
        assert_eq!(mv.completed, 1);
        assert!(!renamed.exists());
        assert!(dst.join("world.txt").exists());

        // Permanent delete cleanup
        let del = delete_permanent(std::slice::from_ref(&root), &cancel, |_| {});
        assert_eq!(del.completed, 1);
        assert!(!root.exists());
    }

    #[test]
    fn rejects_invalid_and_reserved_names() {
        assert!(validate_entry_name("").is_err());
        assert!(validate_entry_name("..").is_err());
        assert!(validate_entry_name("a/b").is_err());
        assert!(validate_entry_name("bad:name").is_err());
        assert!(validate_entry_name("CON").is_err());
        assert!(validate_entry_name("nul.txt").is_err());
        assert!(validate_entry_name("COM1").is_err());
        assert!(validate_entry_name("LPT9.log").is_err());
        assert!(validate_entry_name("trailing.").is_err());
        assert!(validate_entry_name("bad\x07name").is_err());
        assert_eq!(validate_entry_name("  ok.txt  ").unwrap(), "ok.txt");
    }

    #[test]
    fn prevents_self_overwrite_and_cancel_preserves_existing() {
        let root = make_temp_dir("safety");
        let original = root.join("important.txt");
        fs::write(&original, b"precious original content").unwrap();

        // Copy onto same folder even with Overwrite must NOT truncate to 0 bytes.
        let cancel = AtomicBool::new(false);
        let res = copy_items(
            std::slice::from_ref(&original),
            &root,
            ConflictPolicy::Overwrite,
            &cancel,
            |_| {},
        );
        assert!(res.errors.is_empty());
        assert_eq!(fs::read(&original).unwrap(), b"precious original content");

        // Cancel during overwrite leaves existing destination 100% intact.
        let src_dir = create_dir(&root, "src").unwrap();
        let dst_dir = create_dir(&root, "dst").unwrap();
        let src_file = src_dir.join("doc.txt");
        let dst_file = dst_dir.join("doc.txt");
        fs::write(&src_file, vec![b'N'; 600_000]).unwrap();
        fs::write(&dst_file, b"keep old version").unwrap();

        let cancel_mid = AtomicBool::new(false);
        let res_cancel = copy_items(
            std::slice::from_ref(&src_file),
            &dst_dir,
            ConflictPolicy::Overwrite,
            &cancel_mid,
            |_| cancel_mid.store(true, Ordering::Relaxed),
        );
        assert!(res_cancel.cancelled);
        assert_eq!(fs::read(&dst_file).unwrap(), b"keep old version");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn intra_batch_duplicates_under_overwrite_keep_all_files() {
        let root = make_temp_dir("intrabatch");
        let d1 = create_dir(&root, "jan").unwrap();
        let d2 = create_dir(&root, "feb").unwrap();
        let dst = create_dir(&root, "backup").unwrap();
        let f1 = d1.join("report.txt");
        let f2 = d2.join("report.txt");
        fs::write(&f1, b"JAN").unwrap();
        fs::write(&f2, b"FEB").unwrap();
        fs::write(dst.join("report.txt"), b"OLD").unwrap();

        let cancel = AtomicBool::new(false);
        let mv = move_items(&[f1, f2], &dst, ConflictPolicy::Overwrite, &cancel, |_| {});
        assert_eq!(mv.completed, 2);
        assert!(mv.errors.is_empty());
        assert_eq!(fs::read(dst.join("report.txt")).unwrap(), b"JAN");
        assert_eq!(fs::read(dst.join("report (2).txt")).unwrap(), b"FEB");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn deduplicates_parent_and_child_selections() {
        let parent = PathBuf::from(r"E:\Project\Folder");
        let child = PathBuf::from(r"E:\Project\Folder\sub\file.txt");
        let sibling = PathBuf::from(r"E:\Project\Folder2\other.txt");
        let out = deduplicate_selected_paths(&[child, parent.clone(), sibling.clone()]);
        assert_eq!(out, vec![parent, sibling]);
    }

    #[test]
    fn detects_drive_roots_and_protected_dirs() {
        assert!(is_drive_root_path(Path::new(r"C:\")));
        assert!(is_drive_root_path(Path::new(r"E:")));
        assert!(is_protected_system_path(Path::new(r"C:\Windows")));
        assert!(is_protected_system_path(Path::new(r"C:\Windows\System32")));
        assert!(is_protected_system_path(Path::new(r"C:\Program Files")));
        assert!(is_protected_system_path(Path::new(r"C:\Users")));
        assert!(!is_protected_system_path(Path::new(
            r"C:\Users\Demo\Downloads\test.txt"
        )));
        assert!(!is_protected_system_path(Path::new(r"E:\MyProjects\Demo")));
    }

    #[cfg(windows)]
    #[test]
    fn refuses_to_copy_into_destination_junction() {
        use std::process::Command;
        let root = make_temp_dir("dst_junction");
        let src_parent = create_dir(&root, "src").unwrap();
        let src_sub = create_dir(&src_parent, "merge").unwrap();
        fs::write(src_sub.join("payload.txt"), b"overwrite attempt").unwrap();

        let outside = create_dir(&root, "outside").unwrap();
        let outside_file = outside.join("keep.txt");
        fs::write(&outside_file, b"untouched").unwrap();

        let dst_parent = create_dir(&root, "dst").unwrap();
        let junction_path = dst_parent.join("merge");
        let status = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&junction_path)
            .arg(&outside)
            .status()
            .expect("mklink /J should run");
        assert!(status.success(), "failed to create NTFS junction");

        let res = copy_items(
            std::slice::from_ref(&src_sub),
            &dst_parent,
            ConflictPolicy::Overwrite,
            &AtomicBool::new(false),
            |_| {},
        );
        assert!(
            !res.errors.is_empty(),
            "expected copy into junction to fail"
        );
        assert!(!outside.join("payload.txt").exists());
        assert_eq!(fs::read(&outside_file).unwrap(), b"untouched");

        let _ = fs::remove_dir(&junction_path);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn is_descendant_handles_nonexistent_child_and_short_paths() {
        let root = make_temp_dir("descendant_canon");
        let nonexistent_zip = root.join("nested").join("self.zip");
        assert!(is_descendant(&root, &nonexistent_zip));

        let sibling = root.with_file_name(format!(
            "{}_sibling",
            root.file_name().unwrap().to_string_lossy()
        ));
        assert!(!is_descendant(&root, &sibling.join("out.zip")));

        #[cfg(windows)]
        {
            use std::os::windows::ffi::{OsStrExt, OsStringExt};
            use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

            let wide_src: Vec<u16> = root
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let mut buf = vec![0u16; 512];
            let len = unsafe { GetShortPathNameW(wide_src.as_ptr(), buf.as_mut_ptr(), 512) };
            if len > 0 && (len as usize) < buf.len() {
                let short_root = PathBuf::from(OsString::from_wide(&buf[..len as usize]));
                assert!(is_descendant(&short_root, &nonexistent_zip));
                assert!(is_descendant(&root, &short_root.join("self.zip")));
            }
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn extended_path_normalizes_slashes() {
        let long = format!("E:/{}/file.txt", "a".repeat(250));
        let ext = to_extended_path(Path::new(&long));
        let s = ext.to_string_lossy();
        assert!(s.starts_with(r"\\?\E:\"));
        assert!(!s.contains('/'));
    }

    #[test]
    fn delete_permanent_removes_readonly_files() {
        let root = make_temp_dir("readonly");
        let f = root.join("locked.txt");
        fs::write(&f, b"ro").unwrap();
        let mut perms = fs::metadata(&f).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&f, perms).unwrap();

        let res = delete_permanent(std::slice::from_ref(&root), &AtomicBool::new(false), |_| {});
        assert_eq!(res.completed, 1);
        assert!(res.errors.is_empty());
        assert!(!root.exists());
    }

    #[test]
    fn protects_user_profile_root_and_skips_intra_batch_duplicates() {
        assert!(is_protected_system_path(Path::new(r"C:\Users")));
        assert!(is_protected_system_path(Path::new(r"C:\Users\Alice")));
        assert!(!is_protected_system_path(Path::new(
            r"C:\Users\Alice\Documents"
        )));

        let root = make_temp_dir("skip_dup");
        let d1 = root.join("d1");
        let d2 = root.join("d2");
        let out = root.join("out");
        fs::create_dir_all(&d1).unwrap();
        fs::create_dir_all(&d2).unwrap();
        fs::create_dir_all(&out).unwrap();
        let f1 = d1.join("dup.txt");
        let f2 = d2.join("dup.txt");
        fs::write(&f1, b"first").unwrap();
        fs::write(&f2, b"second").unwrap();

        let res = copy_items(
            &[f1, f2],
            &out,
            ConflictPolicy::Skip,
            &AtomicBool::new(false),
            |_| {},
        );
        assert_eq!(res.completed, 1);
        assert_eq!(fs::read(out.join("dup.txt")).unwrap(), b"first");
        assert!(!out.join("dup (2).txt").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn validate_archive_segment_rejects_whitespace_and_invisible_chars() {
        assert!(validate_archive_segment("bad ").is_err());
        assert!(validate_archive_segment(" bad").is_err());
        assert!(validate_archive_segment("a\u{2028}b.txt").is_err());
        assert!(validate_archive_segment("a\u{061C}b.txt").is_err());
        assert!(validate_archive_segment("a\nb.txt").is_err());
        assert_eq!(validate_archive_segment("clean.txt").unwrap(), "clean.txt");
    }

    #[test]
    fn audit_regression_reserved_protected_validation_batch_move_trash() {
        for name in [
            "CONIN$",
            "CONOUT$",
            "COM0",
            "LPT0",
            "COM\u{00B9}",
            "LPT\u{00B3}",
        ] {
            assert!(is_windows_reserved_name(name), "should reject {name}");
        }

        assert!(is_protected_system_path(Path::new(r"\\.\C:\Windows")));
        assert!(is_protected_system_path(Path::new(r"C:\Windows\.")));
        assert!(is_protected_system_path(Path::new(
            r"C:\Windows\System32\.."
        )));

        assert!(validate_entry_name("evil\u{202E}fdp.exe").is_err());
        assert!(validate_entry_name("evil\u{3164}.txt").is_err());
        let too_long_utf16 = "😀".repeat(128); // 256 UTF-16 code units
        assert!(validate_entry_name(&too_long_utf16).is_err());

        let root = make_temp_dir("batch_unique");
        fs::write(root.join("a.txt"), b"0").unwrap();
        fs::write(root.join("a (2).txt"), b"1").unwrap();
        let mut used = HashSet::new();
        let (p1, ov1) = resolve_unique_in_batch(
            &root,
            OsStr::new("a.txt"),
            ConflictPolicy::AutoRename,
            &mut used,
        )
        .unwrap();
        let (p2, ov2) = resolve_unique_in_batch(
            &root,
            OsStr::new("a.txt"),
            ConflictPolicy::AutoRename,
            &mut used,
        )
        .unwrap();
        assert!(!ov1 && !ov2);
        assert_ne!(p1, p2);
        assert_ne!(p1.file_name().unwrap(), OsStr::new("a.txt"));
        assert_ne!(p1.file_name().unwrap(), OsStr::new("a (2).txt"));

        // move_items must NOT delete source when ConflictPolicy::Skip hits existing destination.
        let src_dir = root.join("src");
        let dst_dir = root.join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();
        let src_f = src_dir.join("keep.txt");
        let dst_f = dst_dir.join("keep.txt");
        fs::write(&src_f, b"src_data").unwrap();
        fs::write(&dst_f, b"dst_data").unwrap();
        let mv = move_items(
            std::slice::from_ref(&src_f),
            &dst_dir,
            ConflictPolicy::Skip,
            &AtomicBool::new(false),
            |_| {},
        );
        assert_eq!(mv.completed, 0);
        assert!(src_f.exists(), "source must remain when skipped");
        assert_eq!(fs::read(&dst_f).unwrap(), b"dst_data");

        // trash_items_cancellable refuses protected system path without touching disk.
        let sys = PathBuf::from(r"C:\Windows\System32");
        let tr =
            trash_items_cancellable(std::slice::from_ref(&sys), &AtomicBool::new(false), |_| {});
        assert_eq!(tr.completed, 0);
        assert!(!tr.errors.is_empty());

        let _ = fs::remove_dir_all(&root);
    }
}
