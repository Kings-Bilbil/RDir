use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// On-demand iterative directory size calculator.
/// Skips symlinks/reparse points to avoid infinite loops on Windows junctions
/// and checks the cancellation token continuously.
pub fn calculate_dir_size(root: &Path, cancel: &AtomicBool) -> Option<u64> {
    let Ok(root_meta) = fs::symlink_metadata(crate::ops::to_extended_path(root)) else {
        return Some(0);
    };
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Some(0);
    }
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let Ok(rd) = fs::read_dir(crate::ops::to_extended_path(&dir)) else {
            continue;
        };
        for item in rd {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let Ok(entry) = item else {
                continue;
            };
            let Ok(meta) = fs::symlink_metadata(crate::ops::to_extended_path(&entry.path())) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(entry.path());
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }

    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn sums_nested_file_sizes_and_cancels() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_size_{nanos}"));
        let sub = root.join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(root.join("a.bin"), vec![1u8; 100]).unwrap();
        fs::write(sub.join("b.bin"), vec![2u8; 250]).unwrap();

        let size = calculate_dir_size(&root, &AtomicBool::new(false));
        assert_eq!(size, Some(350));

        let cancelled = calculate_dir_size(&root, &AtomicBool::new(true));
        assert_eq!(cancelled, None);

        let _ = fs::remove_dir_all(&root);
    }
}
