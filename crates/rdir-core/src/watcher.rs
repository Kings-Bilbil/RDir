use std::path::{Path, PathBuf};

use crossbeam_channel::Sender;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

/// Non-recursive filesystem watcher monitoring only the active directory.
/// Keeping watches non-recursive ensures near-zero OS handle and CPU overhead.
pub struct DirWatcher {
    watcher: RecommendedWatcher,
    current_dir: Option<PathBuf>,
}

impl DirWatcher {
    pub fn new(tx: Sender<PathBuf>) -> notify::Result<Self> {
        let watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            if let Ok(event) = res {
                if let Some(first) = event.paths.first() {
                    let dir = if first.is_dir() {
                        first.to_path_buf()
                    } else {
                        first.parent().unwrap_or(first).to_path_buf()
                    };
                    let _ = tx.try_send(dir);
                }
            }
        })?;
        Ok(Self {
            watcher,
            current_dir: None,
        })
    }

    pub fn watch(&mut self, dir: &Path) {
        if self.current_dir.as_deref() == Some(dir) {
            return;
        }
        if let Some(old) = self.current_dir.take() {
            let _ = self.watcher.unwatch(&old);
        }
        if self.watcher.watch(dir, RecursiveMode::NonRecursive).is_ok() {
            self.current_dir = Some(dir.to_path_buf());
        }
    }

    /// Releases the active directory watch handle (e.g. when returning to Home / This PC)
    /// so removable USB drives can be safely ejected in Windows.
    pub fn unwatch(&mut self) {
        if let Some(old) = self.current_dir.take() {
            let _ = self.watcher.unwatch(&old);
        }
    }
}
