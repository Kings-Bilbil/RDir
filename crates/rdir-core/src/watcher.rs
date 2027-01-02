use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crossbeam_channel::Sender;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

/// Non-recursive filesystem watcher monitoring only the active directory (or both
/// panes in Dual-Pane mode). Keeping watches non-recursive ensures near-zero OS overhead.
pub struct DirWatcher {
    watcher: RecommendedWatcher,
    watched: Arc<Mutex<Vec<PathBuf>>>,
}

impl DirWatcher {
    pub fn new(tx: Sender<PathBuf>) -> notify::Result<Self> {
        Self::new_with_wakeup(tx, Arc::new(|| {}))
    }

    pub fn new_with_wakeup(
        tx: Sender<PathBuf>,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> notify::Result<Self> {
        let watched: Arc<Mutex<Vec<PathBuf>>> = Arc::new(Mutex::new(Vec::new()));
        let watched_cb = Arc::clone(&watched);
        let watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            if let Ok(event) = res {
                let active = watched_cb.lock().map(|v| v.clone()).unwrap_or_default();
                let mut sent: Vec<PathBuf> = Vec::new();
                for path in &event.paths {
                    let matched = active.iter().find(|w| {
                        crate::ops::same_path_ci(path, w)
                            || path
                                .parent()
                                .is_some_and(|p| crate::ops::same_path_ci(p, w))
                    });
                    let dir = matched
                        .cloned()
                        .unwrap_or_else(|| path.parent().unwrap_or(path).to_path_buf());
                    if !sent.iter().any(|s| crate::ops::same_path_ci(s, &dir)) {
                        sent.push(dir.clone());
                        let _ = tx.try_send(dir);
                    }
                }
                if !sent.is_empty() {
                    on_change();
                }
            }
        })?;
        Ok(Self { watcher, watched })
    }

    pub fn watch(&mut self, dir: &Path) {
        self.watch_dirs(&[dir.to_path_buf()]);
    }

    pub fn watch_dirs(&mut self, dirs: &[PathBuf]) {
        let mut unique: Vec<PathBuf> = Vec::with_capacity(dirs.len());
        for d in dirs {
            if !unique.iter().any(|u| crate::ops::same_path_ci(u, d)) {
                unique.push(d.clone());
            }
        }
        // Snapshot current watched dirs without holding the mutex across notify OS calls
        // to eliminate AB-BA deadlocks with the notify event callback thread.
        let current = self.watched.lock().map(|v| v.clone()).unwrap_or_default();
        let to_unwatch: Vec<PathBuf> = current
            .iter()
            .filter(|old| !unique.iter().any(|u| crate::ops::same_path_ci(u, old)))
            .cloned()
            .collect();
        for old in to_unwatch {
            let _ = self.watcher.unwatch(&old);
        }
        let mut next = Vec::with_capacity(unique.len());
        for dir in unique {
            let already = current
                .iter()
                .any(|old| crate::ops::same_path_ci(old, &dir));
            if already
                || self
                    .watcher
                    .watch(&dir, RecursiveMode::NonRecursive)
                    .is_ok()
            {
                next.push(dir);
            }
        }
        if let Ok(mut guard) = self.watched.lock() {
            *guard = next;
        }
    }

    /// Releases all active directory watch handles (e.g. when returning to Home / This PC)
    /// so removable USB drives can be safely ejected in Windows.
    pub fn unwatch(&mut self) {
        self.watch_dirs(&[]);
    }
}
