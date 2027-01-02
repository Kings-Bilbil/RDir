use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use crate::ops::{move_items, same_path_ci, to_extended_path, ConflictPolicy};

const MAX_UNDO_ITEMS: usize = 50;

#[derive(Debug, Clone)]
pub enum UndoAction {
    Rename { from: PathBuf, to: PathBuf },
    Move { pairs: Vec<(PathBuf, PathBuf)> },
    Created { paths: Vec<PathBuf> },
    Trashed { paths: Vec<PathBuf> },
}

impl UndoAction {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Rename { .. } => "Rename",
            Self::Move { .. } => "Move",
            Self::Created { .. } => "Create / Copy",
            Self::Trashed { .. } => "Delete",
        }
    }
}

#[derive(Debug, Clone)]
pub struct UndoOutcome {
    pub inverse: Option<UndoAction>,
    pub retry_remaining: Option<UndoAction>,
    pub affected_dirs: Vec<PathBuf>,
    pub message: String,
    pub is_warning: bool,
}

#[derive(Default)]
pub struct UndoStack {
    undo: VecDeque<UndoAction>,
    redo: Vec<UndoAction>,
}

impl UndoStack {
    pub fn push(&mut self, action: UndoAction) {
        self.redo.clear();
        self.push_undo_only(action);
    }

    pub fn push_undo_only(&mut self, action: UndoAction) {
        if self.undo.len() >= MAX_UNDO_ITEMS {
            self.undo.pop_front();
        }
        self.undo.push_back(action);
    }

    pub fn push_redo(&mut self, action: UndoAction) {
        if self.redo.len() >= MAX_UNDO_ITEMS {
            self.redo.remove(0);
        }
        self.redo.push(action);
    }

    pub fn pop_undo(&mut self) -> Option<UndoAction> {
        self.undo.pop_back()
    }

    pub fn pop_redo(&mut self) -> Option<UndoAction> {
        self.redo.pop()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo_label(&self) -> Option<&'static str> {
        self.undo.back().map(UndoAction::label)
    }

    pub fn redo_label(&self) -> Option<&'static str> {
        self.redo.last().map(UndoAction::label)
    }
}

/// Safely applies an undo/redo action without overwriting newly created files.
/// Returns partial-progress details when only a subset of moved items succeeds.
pub fn apply_undo(action: &UndoAction) -> Result<UndoOutcome, String> {
    apply_undo_mode(action, false)
}

/// Same as [`apply_undo`] with accurate `"Undid"` / `"Redid"` wording.
pub fn apply_undo_mode(action: &UndoAction, is_redo: bool) -> Result<UndoOutcome, String> {
    let verb = if is_redo { "Redid" } else { "Undid" };
    let mut dirs = Vec::new();
    let mut record_dir = |p: &PathBuf| {
        if let Some(parent) = p.parent() {
            let pb = parent.to_path_buf();
            if !dirs.contains(&pb) {
                dirs.push(pb);
            }
        }
    };

    match action {
        UndoAction::Rename { from, to } => {
            let ext_from = to_extended_path(from);
            let ext_to = to_extended_path(to);
            if fs::symlink_metadata(&ext_to).is_err() {
                return Err(String::from("Cannot undo rename: item no longer exists"));
            }
            if fs::symlink_metadata(&ext_from).is_ok() && !same_path_ci(from, to) {
                return Err(String::from(
                    "Cannot undo rename: an item already exists at the original name",
                ));
            }
            fs::rename(&ext_to, &ext_from).map_err(|e| format!("Undo rename failed: {e}"))?;
            record_dir(from);
            record_dir(to);
            let name = from
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            Ok(UndoOutcome {
                inverse: Some(UndoAction::Rename {
                    from: to.clone(),
                    to: from.clone(),
                }),
                retry_remaining: None,
                affected_dirs: dirs,
                message: format!("{verb} rename -> '{name}'"),
                is_warning: false,
            })
        }
        UndoAction::Move { pairs } => {
            let mut inverse = Vec::new();
            let mut remaining = Vec::new();
            let mut last_err = None;

            for (orig, dst) in pairs {
                let ext_orig = to_extended_path(orig);
                let ext_dst = to_extended_path(dst);
                if fs::symlink_metadata(&ext_dst).is_err() {
                    continue;
                }
                if fs::symlink_metadata(&ext_orig).is_ok() && !same_path_ci(orig, dst) {
                    last_err = Some(format!(
                        "Original location already contains '{}'",
                        orig.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    ));
                    remaining.push((orig.clone(), dst.clone()));
                    continue;
                }
                if fs::rename(&ext_dst, &ext_orig).is_ok() {
                    record_dir(orig);
                    record_dir(dst);
                    inverse.push((dst.clone(), orig.clone()));
                } else if let Some(orig_parent) = orig.parent() {
                    let mv = move_items(
                        std::slice::from_ref(dst),
                        orig_parent,
                        ConflictPolicy::AutoRename,
                        &AtomicBool::new(false),
                        |_| {},
                    );
                    if mv.completed > 0 && mv.errors.is_empty() {
                        // Cross-volume move preserves `dst`'s filename; restore original name if
                        // the initial move had auto-renamed it (e.g. `report (2).txt` -> `report.txt`).
                        let landed = mv
                            .moved_or_created
                            .first()
                            .map(|(_, p)| p.clone())
                            .unwrap_or_else(|| {
                                orig_parent.join(dst.file_name().unwrap_or_default())
                            });
                        let final_path = if !same_path_ci(&landed, orig)
                            && fs::symlink_metadata(&ext_orig).is_err()
                            && fs::rename(to_extended_path(&landed), &ext_orig).is_ok()
                        {
                            orig.clone()
                        } else {
                            landed
                        };
                        record_dir(orig);
                        record_dir(dst);
                        inverse.push((dst.clone(), final_path));
                    } else {
                        last_err = mv
                            .errors
                            .into_iter()
                            .next()
                            .or_else(|| Some(String::from("Move back failed")));
                        remaining.push((orig.clone(), dst.clone()));
                    }
                } else {
                    remaining.push((orig.clone(), dst.clone()));
                }
            }

            if inverse.is_empty() {
                return Err(last_err.unwrap_or_else(|| String::from("Nothing left to move back")));
            }
            let count = inverse.len();
            let rem_count = remaining.len();
            let (msg, is_warning) = if rem_count > 0 {
                (
                    format!("Moved back {count} item(s); {rem_count} could not be restored"),
                    true,
                )
            } else {
                (format!("{verb} move ({count} item(s))"), false)
            };
            Ok(UndoOutcome {
                inverse: Some(UndoAction::Move { pairs: inverse }),
                retry_remaining: if remaining.is_empty() {
                    None
                } else {
                    Some(UndoAction::Move { pairs: remaining })
                },
                affected_dirs: dirs,
                message: msg,
                is_warning,
            })
        }
        UndoAction::Created { paths } => {
            let mut existing = Vec::new();
            for p in paths {
                if let Some(parent) = p.parent() {
                    if crate::ops::ensure_no_symlink_components(parent).is_err() {
                        continue;
                    }
                }
                if fs::symlink_metadata(to_extended_path(p)).is_ok() {
                    existing.push(p.clone());
                }
            }
            if existing.is_empty() {
                return Err(String::from("Created items no longer exist"));
            }
            let norm_existing: Vec<PathBuf> = existing
                .iter()
                .map(|p| crate::platform::normalize_shell_path(p))
                .collect();
            trash::delete_all(&norm_existing).map_err(|e| format!("Undo create failed: {e}"))?;
            for p in &existing {
                record_dir(p);
            }
            let count = existing.len();
            Ok(UndoOutcome {
                inverse: Some(UndoAction::Trashed { paths: existing }),
                retry_remaining: None,
                affected_dirs: dirs,
                message: format!("Moved {count} item(s) to Recycle Bin"),
                is_warning: false,
            })
        }
        UndoAction::Trashed { paths } => {
            #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
            {
                let items =
                    trash::os_limited::list().map_err(|e| format!("Recycle Bin error: {e}"))?;
                let mut to_restore = Vec::new();
                let mut seen_keys = std::collections::HashSet::new();
                let mut skipped_existing = 0usize;

                for target in paths {
                    if !seen_keys.insert(crate::ops::path_key(target)) {
                        continue;
                    }
                    if let Some(parent) = target.parent() {
                        if crate::ops::ensure_no_symlink_components(parent).is_err() {
                            skipped_existing += 1;
                            continue;
                        }
                    }
                    if fs::symlink_metadata(to_extended_path(target)).is_ok() {
                        skipped_existing += 1;
                        continue;
                    }
                    // Pick the most recently deleted matching item (case-insensitive on Windows).
                    if let Some(item) = items
                        .iter()
                        .filter(|it| same_path_ci(&it.original_path(), target))
                        .max_by_key(|it| it.time_deleted)
                        .cloned()
                    {
                        to_restore.push(item);
                    }
                }
                if to_restore.is_empty() {
                    return if skipped_existing > 0 {
                        Err(String::from(
                            "Cannot restore: item(s) already exist at their original location",
                        ))
                    } else {
                        Err(String::from("Items not found in Recycle Bin"))
                    };
                }
                let restored_paths: Vec<PathBuf> =
                    to_restore.iter().map(|it| it.original_path()).collect();
                trash::os_limited::restore_all(to_restore)
                    .map_err(|e| format!("Restore failed: {e}"))?;
                for p in &restored_paths {
                    record_dir(p);
                }
                let count = restored_paths.len();
                let (msg, is_warning) = if skipped_existing > 0 {
                    (
                        format!(
                            "Restored {count} item(s); skipped {skipped_existing} existing item(s)"
                        ),
                        true,
                    )
                } else {
                    (format!("Restored {count} item(s) from Recycle Bin"), false)
                };
                Ok(UndoOutcome {
                    inverse: Some(UndoAction::Created {
                        paths: restored_paths,
                    }),
                    retry_remaining: None,
                    affected_dirs: dirs,
                    message: msg,
                    is_warning,
                })
            }
            #[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
            {
                let _ = paths;
                Err(String::from("Restore from Trash is unsupported on this OS"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn undo_redo_rename_and_move_roundtrip() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_undo_{nanos}"));
        let sub = root.join("sub");
        fs::create_dir_all(&sub).unwrap();

        let a = root.join("a.txt");
        let b = root.join("b.txt");
        fs::write(&a, b"undo test").unwrap();
        fs::rename(&a, &b).unwrap();

        let mut stack = UndoStack::default();
        stack.push(UndoAction::Rename {
            from: a.clone(),
            to: b.clone(),
        });
        assert!(stack.can_undo());

        let act = stack.pop_undo().unwrap();
        let out = apply_undo(&act).unwrap();
        assert!(a.exists() && !b.exists());
        stack.push_redo(out.inverse.unwrap());

        let redo_act = stack.pop_redo().unwrap();
        let _ = apply_undo(&redo_act).unwrap();
        assert!(b.exists() && !a.exists());

        let moved = sub.join("b.txt");
        fs::rename(&b, &moved).unwrap();
        let out_mv = apply_undo(&UndoAction::Move {
            pairs: vec![(b.clone(), moved.clone())],
        })
        .unwrap();
        assert!(b.exists() && !moved.exists());
        let _ = apply_undo(&out_mv.inverse.unwrap()).unwrap();
        assert!(moved.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn undo_refuses_to_overwrite_new_file_at_original_location() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_undo_safe_{nanos}"));
        fs::create_dir_all(&root).unwrap();

        let orig = root.join("report.txt");
        let renamed = root.join("report_old.txt");
        fs::write(&renamed, b"old version").unwrap();
        fs::write(&orig, b"brand new version").unwrap();

        // Undo Rename must fail instead of overwriting `report.txt`.
        let err = apply_undo(&UndoAction::Rename {
            from: orig.clone(),
            to: renamed.clone(),
        })
        .unwrap_err();
        assert!(err.contains("already exists"));
        assert_eq!(fs::read(&orig).unwrap(), b"brand new version");
        assert_eq!(fs::read(&renamed).unwrap(), b"old version");

        // Partial Move Undo keeps conflicting item in retry_remaining.
        let sub = root.join("sub");
        fs::create_dir_all(&sub).unwrap();
        let ok_orig = root.join("ok.txt");
        let ok_moved = sub.join("ok.txt");
        fs::write(&ok_moved, b"movable").unwrap();

        let partial = apply_undo(&UndoAction::Move {
            pairs: vec![(orig.clone(), renamed.clone()), (ok_orig.clone(), ok_moved)],
        })
        .unwrap();
        assert!(ok_orig.exists());
        assert!(partial.is_warning);
        assert!(partial.retry_remaining.is_some());
        assert_eq!(fs::read(&orig).unwrap(), b"brand new version");

        let _ = fs::remove_dir_all(&root);
    }
}
