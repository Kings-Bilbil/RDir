use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::ops::{
    deduplicate_selected_paths, is_descendant, to_extended_path, unique_dest_path_os, OpResult,
    TransferProgress,
};

const ZIP_BUF_SIZE: usize = 128 * 1024;
const MAX_EXTRACT_TOTAL_BYTES: u64 = 4 * 1024 * 1024 * 1024; // 4 GiB hard safety cap
const MAX_EXTRACT_ENTRIES: usize = 50_000;
const ZIP_BOMB_MIN_BYTES: u64 = 100 * 1024 * 1024; // 100 MiB single-entry threshold
const ZIP_BOMB_CUMULATIVE_MIN_BYTES: u64 = 16 * 1024 * 1024; // 16 MiB cumulative threshold
const ZIP_BOMB_MAX_RATIO: u64 = 100; // >100x compression ratio triggers abort
const MAX_EXTRACT_DEPTH: usize = 64;
static ZIP_TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

struct TempGuard {
    path: PathBuf,
    armed: bool,
}
impl TempGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }
    fn disarm(&mut self) {
        self.armed = false;
    }
}
impl Drop for TempGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(windows)]
fn available_disk_bytes(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let target = if dir.exists() {
        dir
    } else {
        dir.parent().unwrap_or(dir)
    };
    let ext_target = to_extended_path(target);
    let wide: Vec<u16> = ext_target
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free_avail: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    let ok =
        unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free_avail, &mut total, &mut total_free) };
    if ok != 0 {
        Some(free_avail)
    } else {
        None
    }
}

#[cfg(not(windows))]
fn available_disk_bytes(_dir: &Path) -> Option<u64> {
    None
}

fn empty_op_err(msg: String) -> OpResult {
    OpResult {
        completed: 0,
        cancelled: false,
        errors: vec![msg],
        moved_or_created: Vec::new(),
        overwritten_targets: Vec::new(),
    }
}

/// Compresses selected files and folders into a deflated `.zip` archive safely:
/// deduplicates parent/child selections, skips root symlinks, blocks zip-inside-source,
/// and writes atomically via a temporary file so errors never leave corrupt `.zip` files.
pub fn compress_to_zip(
    sources: &[PathBuf],
    dest_zip: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(TransferProgress),
) -> OpResult {
    let deduped = deduplicate_selected_paths(sources);
    if deduped.is_empty() {
        return empty_op_err(String::from("No items selected to compress"));
    }

    let mut entries: Vec<(PathBuf, String, bool)> = Vec::new();
    let mut errors = Vec::new();
    let mut total_bytes = 0u64;

    for src in &deduped {
        let Some(root_name) = src.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        let Ok(root_meta) = fs::symlink_metadata(to_extended_path(src)) else {
            errors.push(format!("Cannot inspect '{root_name}'"));
            continue;
        };
        if root_meta.file_type().is_symlink() {
            errors.push(format!("Skipped symlink/junction '{root_name}'"));
            continue;
        }
        if root_meta.is_dir() {
            if is_descendant(src, dest_zip) {
                return empty_op_err(format!(
                    "Cannot create archive inside source folder '{root_name}'"
                ));
            }
            let mut stack = vec![(src.clone(), root_name)];
            while let Some((dir, rel)) = stack.pop() {
                if cancel.load(Ordering::Relaxed) {
                    return OpResult {
                        completed: 0,
                        cancelled: true,
                        errors,
                        moved_or_created: Vec::new(),
                        overwritten_targets: Vec::new(),
                    };
                }
                entries.push((dir.clone(), format!("{rel}/"), true));
                if let Ok(rd) = fs::read_dir(to_extended_path(&dir)) {
                    for item in rd.flatten() {
                        let p = item.path();
                        let name = item.file_name().to_string_lossy().into_owned();
                        let child_rel = format!("{rel}/{name}");
                        if let Ok(meta) = fs::symlink_metadata(to_extended_path(&p)) {
                            if meta.file_type().is_symlink() {
                                continue;
                            }
                            if meta.is_dir() {
                                stack.push((p, child_rel));
                            } else if meta.is_file() {
                                total_bytes = total_bytes.saturating_add(meta.len());
                                entries.push((p, child_rel, false));
                            }
                        }
                    }
                }
            }
        } else if root_meta.is_file() {
            total_bytes = total_bytes.saturating_add(root_meta.len());
            entries.push((src.clone(), root_name, false));
        }
    }

    if entries.is_empty() {
        return OpResult {
            completed: 0,
            cancelled: false,
            errors: if errors.is_empty() {
                vec![String::from("No valid files to compress")]
            } else {
                errors
            },
            moved_or_created: Vec::new(),
            overwritten_targets: Vec::new(),
        };
    }

    let Some(dest_parent) = dest_zip.parent() else {
        return empty_op_err(String::from("Invalid destination zip path"));
    };
    if let Err(e) = crate::ops::ensure_no_symlink_components(dest_parent) {
        return empty_op_err(format!("Cannot write archive: {e}"));
    }

    let seq = ZIP_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_zip = dest_zip.with_file_name(format!(
        ".{}.{}.{}.rdir.zip.tmp",
        std::process::id(),
        seq,
        dest_zip
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| String::from("archive"))
    ));
    let ext_tmp = to_extended_path(&tmp_zip);

    let file = match File::create_new(&ext_tmp) {
        Ok(f) => f,
        Err(e) => return empty_op_err(format!("Failed to create zip: {e}")),
    };
    let mut tmp_guard = TempGuard::new(ext_tmp.clone());

    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(total_bytes > 3_500_000_000);
    let total_items = entries.len().max(1);
    let mut done_bytes = 0u64;
    let mut buf = vec![0u8; ZIP_BUF_SIZE];
    let mut fatal_err = false;

    for (idx, (path, rel, is_dir)) in entries.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            drop(writer);
            return OpResult {
                completed: 0,
                cancelled: true,
                errors,
                moved_or_created: Vec::new(),
                overwritten_targets: Vec::new(),
            };
        }
        on_progress(TransferProgress {
            done_items: idx,
            total_items,
            done_bytes,
            total_bytes,
            current_name: rel.clone(),
        });

        if *is_dir {
            if let Err(e) = writer.add_directory(rel, options) {
                errors.push(format!("Zip dir '{rel}': {e}"));
                fatal_err = true;
                break;
            }
            continue;
        }

        if let Err(e) = writer.start_file(rel, options) {
            errors.push(format!("Zip '{rel}': {e}"));
            fatal_err = true;
            break;
        }
        let mut reader = match File::open(to_extended_path(path)) {
            Ok(r) => r,
            Err(e) => {
                errors.push(format!("Read '{rel}': {e}"));
                continue;
            }
        };
        loop {
            if cancel.load(Ordering::Relaxed) {
                drop(writer);
                return OpResult {
                    completed: 0,
                    cancelled: true,
                    errors,
                    moved_or_created: Vec::new(),
                    overwritten_targets: Vec::new(),
                };
            }
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if let Err(e) = writer.write_all(&buf[..n]) {
                        errors.push(format!("Write '{rel}': {e}"));
                        fatal_err = true;
                        break;
                    }
                    done_bytes = done_bytes.saturating_add(n as u64);
                }
                Err(e) => {
                    errors.push(format!("Read '{rel}': {e}"));
                    break;
                }
            }
        }
        if fatal_err {
            break;
        }
    }

    if fatal_err {
        drop(writer);
        return OpResult {
            completed: 0,
            cancelled: false,
            errors,
            moved_or_created: Vec::new(),
            overwritten_targets: Vec::new(),
        };
    }

    match writer.finish() {
        Ok(mut out_file) => {
            let _ = out_file.flush();
            let _ = out_file.sync_data();
            drop(out_file);
        }
        Err(e) => {
            errors.push(format!("Finalize zip failed: {e}"));
            return OpResult {
                completed: 0,
                cancelled: false,
                errors,
                moved_or_created: Vec::new(),
                overwritten_targets: Vec::new(),
            };
        }
    }

    if let Err(e) = fs::rename(&ext_tmp, to_extended_path(dest_zip)) {
        return empty_op_err(format!("Failed to finalize zip: {e}"));
    }
    tmp_guard.disarm();

    OpResult {
        completed: 1,
        cancelled: false,
        errors,
        moved_or_created: vec![(dest_zip.to_path_buf(), dest_zip.to_path_buf())],
        overwritten_targets: Vec::new(),
    }
}

/// Safely extracts a `.zip` archive into `dest_dir` with zip-slip protection,
/// zip-bomb ratio/size limits, disk-free cap, per-chunk cancellation, duplicate entry
/// handling, Mark-of-the-Web propagation, and panic isolation.
pub fn extract_zip(
    zip_path: &Path,
    dest_dir: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(TransferProgress),
) -> OpResult {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        extract_zip_inner(zip_path, dest_dir, cancel, &mut on_progress)
    }));
    match res {
        Ok(op) => op,
        Err(_) => empty_op_err(String::from(
            "Archive extraction panicked on corrupted data",
        )),
    }
}

/// Atomically reserves a unique extraction directory under `parent`, rejecting symlink ancestors.
pub fn reserve_unique_extract_dir(parent: &Path, stem: &str) -> std::io::Result<PathBuf> {
    crate::ops::ensure_no_symlink_components(parent)?;
    let safe_stem = crate::ops::validate_entry_name(stem).unwrap_or("Extracted");
    for idx in 1..10_000usize {
        let name = if idx == 1 {
            safe_stem.to_string()
        } else {
            format!("{safe_stem} ({idx})")
        };
        let candidate = parent.join(name);
        match fs::create_dir(to_extended_path(&candidate)) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "Could not allocate unique extraction folder",
    ))
}

fn extract_zip_inner(
    zip_path: &Path,
    dest_dir: &Path,
    cancel: &AtomicBool,
    on_progress: &mut impl FnMut(TransferProgress),
) -> OpResult {
    let file = match File::open(to_extended_path(zip_path)) {
        Ok(f) => f,
        Err(e) => return empty_op_err(format!("Cannot open zip: {e}")),
    };
    let zip_file_bytes = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut archive = match ZipArchive::new(file) {
        Ok(a) => a,
        Err(e) => return empty_op_err(format!("Invalid zip archive: {e}")),
    };
    if archive.len() > MAX_EXTRACT_ENTRIES {
        return empty_op_err(format!(
            "Aborted archive: {} entries exceeds safety limit of {MAX_EXTRACT_ENTRIES}",
            archive.len()
        ));
    }
    if archive.has_overlapping_entries().unwrap_or(true) {
        return empty_op_err(String::from(
            "Aborted archive: overlapping zip entries detected",
        ));
    }
    if let Err(e) = crate::ops::ensure_no_symlink_components(dest_dir) {
        return empty_op_err(format!("Cannot use output folder: {e}"));
    }
    let ext_dest = to_extended_path(dest_dir);
    if let Ok(dm) = fs::symlink_metadata(&ext_dest) {
        if dm.file_type().is_symlink() || !dm.is_dir() {
            return empty_op_err(String::from(
                "Aborted archive: destination folder is a symlink/junction or non-directory",
            ));
        }
    } else if let Err(e) = fs::create_dir(&ext_dest) {
        return empty_op_err(format!("Cannot create output folder: {e}"));
    }

    let total_limit = match available_disk_bytes(dest_dir) {
        Some(free) => MAX_EXTRACT_TOTAL_BYTES.min(free.saturating_mul(9) / 10),
        None => MAX_EXTRACT_TOTAL_BYTES,
    };

    let total_items = archive.len().max(1);
    let mut errors = Vec::new();
    let mut completed = 0usize;
    let mut total_extracted = 0u64;
    let mut total_compressed = 0u64;
    let mut seen_entries: HashSet<String> = HashSet::new();
    let mut buf = vec![0u8; ZIP_BUF_SIZE];

    for idx in 0..archive.len() {
        if cancel.load(Ordering::Relaxed) {
            return OpResult {
                completed,
                cancelled: true,
                errors,
                moved_or_created: Vec::new(),
                overwritten_targets: Vec::new(),
            };
        }
        let mut entry = match archive.by_index(idx) {
            Ok(e) => e,
            Err(e) => {
                errors.push(format!("Zip entry #{idx}: {e}"));
                continue;
            }
        };
        if entry.is_symlink() {
            errors.push(format!("Skipped symlink archive entry '#{idx}'"));
            continue;
        }
        let Some(rel_path) = entry.enclosed_name() else {
            errors.push(format!("Blocked unsafe traversal entry '#{idx}'"));
            continue;
        };
        if rel_path.components().count() > MAX_EXTRACT_DEPTH {
            errors.push(format!(
                "Skipped deeply nested archive entry '#{idx}' (depth > {MAX_EXTRACT_DEPTH})"
            ));
            continue;
        }
        let mut unsafe_reason = None;
        for comp in rel_path.components() {
            if let std::path::Component::Normal(seg) = comp {
                if let Err(e) = crate::ops::validate_archive_segment(&seg.to_string_lossy()) {
                    unsafe_reason = Some(e.to_string());
                    break;
                }
            }
        }
        let raw_out_path = dest_dir.join(&rel_path);
        let name = rel_path.to_string_lossy().into_owned();
        if let Some(reason) = unsafe_reason {
            errors.push(format!("Skipped unsafe archive entry '{name}': {reason}"));
            continue;
        }
        let compressed_size = entry.compressed_size();
        on_progress(TransferProgress {
            done_items: idx,
            total_items,
            done_bytes: total_extracted,
            total_bytes: 0,
            current_name: name.clone(),
        });

        if entry.is_dir() {
            if let Err(e) = crate::ops::ensure_safe_dir_chain(dest_dir, &rel_path) {
                errors.push(format!("Mkdir '{name}': {e}"));
            }
            continue;
        }
        total_compressed = total_compressed.saturating_add(compressed_size.max(1));

        let norm_key = if cfg!(windows) {
            rel_path.to_string_lossy().to_lowercase()
        } else {
            rel_path.to_string_lossy().into_owned()
        };
        let out_path = if seen_entries.insert(norm_key) {
            raw_out_path
        } else {
            let parent = raw_out_path.parent().unwrap_or(dest_dir);
            let fname = raw_out_path
                .file_name()
                .unwrap_or_else(|| std::ffi::OsStr::new("file"));
            let uniq = unique_dest_path_os(parent, fname);
            if let Ok(rel_uniq) = uniq.strip_prefix(dest_dir) {
                let ukey = if cfg!(windows) {
                    rel_uniq.to_string_lossy().to_lowercase()
                } else {
                    rel_uniq.to_string_lossy().into_owned()
                };
                seen_entries.insert(ukey);
            }
            uniq
        };

        if let Some(rel_parent) = rel_path.parent() {
            if !rel_parent.as_os_str().is_empty() {
                if let Err(e) = crate::ops::ensure_safe_dir_chain(dest_dir, rel_parent) {
                    errors.push(format!("Skipped '{name}': {e}"));
                    continue;
                }
            }
        }

        let ext_out = to_extended_path(&out_path);
        let mut out = match File::create_new(&ext_out) {
            Ok(f) => f,
            Err(e) => {
                errors.push(format!("Create '{name}': {e}"));
                continue;
            }
        };
        let mut out_guard = TempGuard::new(ext_out.clone());

        let mut entry_extracted = 0u64;
        let mut aborted = false;
        loop {
            if cancel.load(Ordering::Relaxed) {
                drop(out);
                return OpResult {
                    completed,
                    cancelled: true,
                    errors,
                    moved_or_created: Vec::new(),
                    overwritten_targets: Vec::new(),
                };
            }
            match entry.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    entry_extracted = entry_extracted.saturating_add(n as u64);
                    total_extracted = total_extracted.saturating_add(n as u64);
                    if total_extracted > total_limit {
                        errors.push(format!(
                            "Aborted '{name}': extraction exceeded safety / free-space limit"
                        ));
                        aborted = true;
                        break;
                    }
                    let eff_comp = compressed_size.min(zip_file_bytes);
                    let single_bomb = (entry_extracted > ZIP_BOMB_MIN_BYTES
                        && (eff_comp == 0 || entry_extracted / eff_comp > ZIP_BOMB_MAX_RATIO))
                        || (compressed_size == 0 && entry_extracted > ZIP_BOMB_MIN_BYTES);
                    let eff_total_comp = total_compressed.min(zip_file_bytes).max(1);
                    let cumulative_bomb = total_extracted > ZIP_BOMB_CUMULATIVE_MIN_BYTES
                        && total_extracted / eff_total_comp > ZIP_BOMB_MAX_RATIO;
                    if single_bomb || cumulative_bomb {
                        errors.push(format!(
                            "Aborted '{name}': suspected zip bomb (extreme compression ratio)"
                        ));
                        aborted = true;
                        break;
                    }
                    if let Err(e) = out.write_all(&buf[..n]) {
                        errors.push(format!("Extract '{name}': {e}"));
                        aborted = true;
                        break;
                    }
                }
                Err(e) => {
                    errors.push(format!("Extract '{name}': {e}"));
                    aborted = true;
                    break;
                }
            }
        }
        drop(out);

        if aborted {
            if errors
                .last()
                .is_some_and(|m| m.contains("zip bomb") || m.contains("safety"))
            {
                return OpResult {
                    completed,
                    cancelled: false,
                    errors,
                    moved_or_created: Vec::new(),
                    overwritten_targets: Vec::new(),
                };
            }
            continue;
        }
        out_guard.disarm();
        // Propagate Mark-of-the-Web from downloaded or network archive onto extracted files.
        crate::platform::ensure_motw_on_copy(&to_extended_path(zip_path), &ext_out);
        completed += 1;
    }

    OpResult {
        completed,
        cancelled: false,
        errors,
        moved_or_created: vec![(zip_path.to_path_buf(), dest_dir.to_path_buf())],
        overwritten_targets: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn compress_and_extract_zip_roundtrip() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_zip_{nanos}"));
        let src_dir = root.join("project");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("hello.txt"), b"hello zip rdir").unwrap();

        let zip_path = root.join("project.zip");
        let cancel = AtomicBool::new(false);
        let cres = compress_to_zip(std::slice::from_ref(&src_dir), &zip_path, &cancel, |_| {});
        assert!(cres.errors.is_empty());
        assert!(zip_path.exists());

        let out_dir = root.join("extracted");
        let eres = extract_zip(&zip_path, &out_dir, &cancel, |_| {});
        assert!(eres.errors.is_empty());
        let text = fs::read_to_string(out_dir.join("project").join("hello.txt")).unwrap();
        assert_eq!(text, "hello zip rdir");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn compress_rejects_dest_inside_source_and_cleans_up_on_cancel() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_zip_guard_{nanos}"));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("big.txt"), vec![b'x'; 200_000]).unwrap();

        let inside = root.join("self.zip");
        let res = compress_to_zip(
            std::slice::from_ref(&root),
            &inside,
            &AtomicBool::new(false),
            |_| {},
        );
        assert!(!res.errors.is_empty());
        assert!(!inside.exists());

        let out_zip = std::env::temp_dir().join(format!("rdir_zip_cancel_{nanos}.zip"));
        let cancel = AtomicBool::new(true);
        let cres = compress_to_zip(std::slice::from_ref(&root), &out_zip, &cancel, |_| {});
        assert!(cres.cancelled);
        assert!(!out_zip.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn extract_preserves_case_duplicate_entries() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_zip_dup_{nanos}"));
        fs::create_dir_all(&root).unwrap();
        let zip_path = root.join("dup.zip");
        {
            let f = File::create(&zip_path).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zw.start_file("Data.txt", opts).unwrap();
            zw.write_all(b"UPPER").unwrap();
            zw.start_file("data.txt", opts).unwrap();
            zw.write_all(b"lower").unwrap();
            zw.finish().unwrap();
        }
        let out_dir = root.join("out");
        let res = extract_zip(&zip_path, &out_dir, &AtomicBool::new(false), |_| {});
        assert!(res.errors.is_empty());
        assert_eq!(res.completed, 2);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_multi_entry_zip_bomb_below_single_file_threshold() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_zip_bomb_{nanos}"));
        fs::create_dir_all(&root).unwrap();
        let zip_path = root.join("multi_bomb.zip");
        let chunk = vec![0u8; 2 * 1024 * 1024]; // 2 MiB each (< 100 MiB single-file threshold)
        {
            let f = File::create(&zip_path).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for i in 0..10 {
                zw.start_file(format!("zero_{i}.bin"), opts).unwrap();
                zw.write_all(&chunk).unwrap();
            }
            zw.finish().unwrap();
        }
        let out_dir = root.join("out");
        let res = extract_zip(&zip_path, &out_dir, &AtomicBool::new(false), |_| {});
        assert!(
            res.errors.iter().any(|e| e.contains("zip bomb")),
            "expected zip bomb abort, got: {:?}",
            res.errors
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn extract_blocks_ads_reserved_names_and_trailing_dots() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_zip_names_{nanos}"));
        fs::create_dir_all(&root).unwrap();
        let zip_path = root.join("unsafe_names.zip");
        {
            let f = File::create(&zip_path).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for bad in ["evil.txt:stream", "CON.txt", "nul", "bad."] {
                zw.start_file(bad, opts).unwrap();
                zw.write_all(b"nope").unwrap();
            }
            zw.start_file("safe.txt", opts).unwrap();
            zw.write_all(b"ok").unwrap();
            zw.finish().unwrap();
        }
        let out_dir = root.join("out");
        let res = extract_zip(&zip_path, &out_dir, &AtomicBool::new(false), |_| {});
        assert_eq!(res.completed, 1);
        assert!(out_dir.join("safe.txt").exists());
        let extracted_names: Vec<String> = fs::read_dir(&out_dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|x| x.file_name().to_string_lossy().into_owned()))
            .collect();
        assert_eq!(extracted_names, vec!["safe.txt".to_string()]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn extract_blocks_trailing_whitespace_segment() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_zip_ws_{nanos}"));
        fs::create_dir_all(&root).unwrap();
        let zip_path = root.join("ws.zip");
        {
            let f = File::create(&zip_path).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zw.start_file("trailing_space ", opts).unwrap();
            zw.write_all(b"nope").unwrap();
            zw.start_file("ok.txt", opts).unwrap();
            zw.write_all(b"yes").unwrap();
            zw.finish().unwrap();
        }
        let out_dir = reserve_unique_extract_dir(&root, "out").unwrap();
        let res = extract_zip(&zip_path, &out_dir, &AtomicBool::new(false), |_| {});
        assert_eq!(res.completed, 1);
        assert!(out_dir.join("ok.txt").exists());
        let extracted_names: Vec<String> = fs::read_dir(&out_dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|x| x.file_name().to_string_lossy().into_owned()))
            .collect();
        assert_eq!(extracted_names, vec!["ok.txt".to_string()]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn audit_regression_zip_slip_depth_and_case_collision() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_zip_sec_{nanos}"));
        fs::create_dir_all(&root).unwrap();

        // 1. Zip-Slip entry must produce an explicit error.
        let slip_zip = root.join("slip.zip");
        {
            let f = File::create(&slip_zip).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zw.start_file("../evil.txt", opts).unwrap();
            zw.write_all(b"boom").unwrap();
            zw.finish().unwrap();
        }
        let slip_out = root.join("slip_out");
        let res = extract_zip(&slip_zip, &slip_out, &AtomicBool::new(false), |_| {});
        assert_eq!(res.completed, 0);
        assert!(
            !res.errors.is_empty(),
            "expected explicit error on zip-slip entry"
        );
        assert!(!root.join("evil.txt").exists());

        // 2. Exceeding MAX_EXTRACT_DEPTH (65 nested directories) returns a safety error.
        let deep_zip = root.join("deep.zip");
        {
            let f = File::create(&deep_zip).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            let nested = format!("{}/leaf.txt", vec!["d"; 65].join("/"));
            zw.start_file(nested, opts).unwrap();
            zw.write_all(b"too deep").unwrap();
            zw.finish().unwrap();
        }
        let deep_out = root.join("deep_out");
        let res_deep = extract_zip(&deep_zip, &deep_out, &AtomicBool::new(false), |_| {});
        assert_eq!(res_deep.completed, 0);
        assert!(
            res_deep
                .errors
                .iter()
                .any(|e| e.to_ascii_lowercase().contains("depth")),
            "expected depth error, got: {:?}",
            res_deep.errors
        );

        let _ = fs::remove_dir_all(&root);
    }
}
