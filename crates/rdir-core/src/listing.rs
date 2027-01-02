use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::entry::{
    classify_extension, format_timestamp, sort_entries, system_time_to_secs, EntryKind, FileEntry,
    SortKey, SortOrder,
};

#[cfg(windows)]
fn is_hidden_entry(name: &str, meta: Option<&fs::Metadata>) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
    if let Some(m) = meta {
        let attrs = m.file_attributes();
        if (attrs & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM)) != 0 {
            return true;
        }
    }
    name.starts_with('.') && name.len() > 1
}

#[cfg(not(windows))]
fn is_hidden_entry(name: &str, _meta: Option<&fs::Metadata>) -> bool {
    name.starts_with('.')
}

/// Fast directory enumeration designed to stay responsive even on large folders.
/// Recursive folder sizes are intentionally NOT computed here (see `sizes.rs`).
pub fn list_directory(
    dir: &Path,
    show_hidden: bool,
    sort_key: SortKey,
    sort_order: SortOrder,
) -> io::Result<Vec<FileEntry>> {
    let rd = fs::read_dir(crate::ops::to_extended_path(dir))?;
    let mut entries = Vec::with_capacity(64);

    for item in rd {
        let Ok(raw) = item else {
            continue;
        };
        // Preserve caller's clean `dir` prefix so `\\?\` never leaks into UI/breadcrumbs/clipboard.
        let path = dir.join(raw.file_name());
        let name = raw.file_name().to_string_lossy().into_owned();

        let file_type = raw.file_type().ok();
        let meta = raw.metadata().ok();

        let is_hidden = is_hidden_entry(&name, meta.as_ref());
        if is_hidden && !show_hidden {
            continue;
        }

        let kind = match file_type {
            Some(ft) if ft.is_dir() => EntryKind::Dir,
            Some(ft) if ft.is_symlink() => EntryKind::Symlink,
            Some(ft) if ft.is_file() => EntryKind::File,
            _ => match meta.as_ref() {
                Some(m) if m.is_dir() => EntryKind::Dir,
                Some(m) if m.is_symlink() => EntryKind::Symlink,
                _ => EntryKind::File,
            },
        };

        let size = if kind == EntryKind::Dir {
            None
        } else {
            meta.as_ref().map(|m| m.len())
        };

        let modified_secs = system_time_to_secs(meta.as_ref().and_then(|m| m.modified().ok()));
        let modified_label = format_timestamp(modified_secs);
        let readonly = meta
            .as_ref()
            .map(|m| m.permissions().readonly())
            .unwrap_or(false);

        let ext = if kind == EntryKind::Dir {
            String::new()
        } else {
            path.extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default()
        };

        let category = classify_extension(kind, &ext);
        let name_lower = name.to_lowercase();

        entries.push(FileEntry {
            name,
            name_lower,
            path,
            kind,
            size,
            modified_secs,
            modified_label,
            ext,
            is_hidden,
            readonly,
            category,
        });
    }

    sort_entries(&mut entries, sort_key, sort_order, true);
    Ok(entries)
}

/// Fast immediate subdirectory enumeration for the sidebar navigation tree.
/// Capped at 500 directories so expanding huge folders never stalls.
pub fn list_subdirectories(dir: &Path, show_hidden: bool) -> io::Result<Vec<(String, PathBuf)>> {
    const MAX_SUBDIRS: usize = 500;
    let rd = fs::read_dir(crate::ops::to_extended_path(dir))?;
    let mut dirs = Vec::new();

    for item in rd {
        let Ok(raw) = item else {
            continue;
        };
        let Ok(ft) = raw.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let name = raw.file_name().to_string_lossy().into_owned();
        let meta = raw.metadata().ok();
        if is_hidden_entry(&name, meta.as_ref()) && !show_hidden {
            continue;
        }
        dirs.push((name, dir.join(raw.file_name())));
        if dirs.len() >= MAX_SUBDIRS {
            break;
        }
    }

    dirs.sort_unstable_by_key(|a| a.0.to_lowercase());
    Ok(dirs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn lists_and_sorts_directory_entries() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_list_{nanos}"));
        fs::create_dir_all(root.join("z_folder")).unwrap();
        fs::write(root.join("b.txt"), b"bb").unwrap();
        fs::write(root.join("a.txt"), b"a").unwrap();
        fs::write(root.join(".dotfile"), b"hidden").unwrap();

        let visible = list_directory(&root, false, SortKey::Name, SortOrder::Asc).unwrap();
        assert_eq!(visible.len(), 3);
        assert_eq!(visible[0].name, "z_folder");
        assert_eq!(visible[1].name, "a.txt");
        assert_eq!(visible[2].name, "b.txt");

        let all = list_directory(&root, true, SortKey::Name, SortOrder::Asc).unwrap();
        assert_eq!(all.len(), 4);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn lists_only_subdirectories_sorted() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_subdirs_{nanos}"));
        fs::create_dir_all(root.join("beta")).unwrap();
        fs::create_dir_all(root.join("Alpha")).unwrap();
        fs::create_dir_all(root.join(".hidden_dir")).unwrap();
        fs::write(root.join("file.txt"), b"x").unwrap();

        let visible = list_subdirectories(&root, false).unwrap();
        let names: Vec<&str> = visible.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["Alpha", "beta"]);

        let all = list_subdirectories(&root, true).unwrap();
        let all_names: Vec<&str> = all.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(all_names, vec![".hidden_dir", "Alpha", "beta"]);

        let _ = fs::remove_dir_all(&root);
    }
}
