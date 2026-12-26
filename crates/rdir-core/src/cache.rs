use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use crate::entry::FileEntry;

/// Bounded LRU directory cache so Back/Forward navigation feels instantaneous
/// without allowing memory usage to grow unbounded across huge directories.
pub struct DirCache {
    max_dirs: usize,
    max_total_entries: usize,
    total_entries: usize,
    order: VecDeque<PathBuf>,
    map: HashMap<PathBuf, Vec<FileEntry>>,
}

impl DirCache {
    pub fn new(max_dirs: usize, max_total_entries: usize) -> Self {
        Self {
            max_dirs: max_dirs.max(1),
            max_total_entries: max_total_entries.max(100),
            total_entries: 0,
            order: VecDeque::with_capacity(max_dirs),
            map: HashMap::with_capacity(max_dirs),
        }
    }

    pub fn get(&mut self, path: &Path) -> Option<Vec<FileEntry>> {
        let entries = self.map.get(path)?.clone();
        self.touch(path);
        Some(entries)
    }

    pub fn insert(&mut self, path: PathBuf, entries: Vec<FileEntry>) {
        // Skip caching absurdly massive single directories so RAM stays lean.
        if entries.len() > self.max_total_entries {
            self.invalidate(&path);
            return;
        }
        if let Some(old) = self.map.remove(&path) {
            self.total_entries = self.total_entries.saturating_sub(old.len());
            self.order.retain(|p| p != &path);
        }
        while self.map.len() >= self.max_dirs
            || self.total_entries + entries.len() > self.max_total_entries
        {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(removed) = self.map.remove(&oldest) {
                self.total_entries = self.total_entries.saturating_sub(removed.len());
            }
        }
        self.total_entries += entries.len();
        self.order.push_back(path.clone());
        self.map.insert(path, entries);
    }

    pub fn invalidate(&mut self, path: &Path) {
        if let Some(old) = self.map.remove(path) {
            self.total_entries = self.total_entries.saturating_sub(old.len());
            self.order.retain(|p| p != path);
        }
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
        self.total_entries = 0;
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    fn touch(&mut self, path: &Path) {
        if self.order.back().map(|p| p.as_path()) == Some(path) {
            return;
        }
        self.order.retain(|p| p.as_path() != path);
        self.order.push_back(path.to_path_buf());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::{EntryKind, FileCategory};

    fn dummy(n: usize) -> Vec<FileEntry> {
        (0..n)
            .map(|i| FileEntry {
                name: format!("f{i}"),
                name_lower: format!("f{i}"),
                path: PathBuf::from(format!("f{i}")),
                kind: EntryKind::File,
                size: Some(i as u64),
                modified_secs: 0,
                modified_label: String::new(),
                ext: String::new(),
                is_hidden: false,
                readonly: false,
                category: FileCategory::Other,
            })
            .collect()
    }

    #[test]
    fn evicts_oldest_directory_when_full() {
        let mut cache = DirCache::new(2, 100);
        cache.insert(PathBuf::from("a"), dummy(5));
        cache.insert(PathBuf::from("b"), dummy(5));
        let _ = cache.get(Path::new("a"));
        cache.insert(PathBuf::from("c"), dummy(5));

        assert!(cache.get(Path::new("a")).is_some());
        assert!(cache.get(Path::new("b")).is_none());
        assert!(cache.get(Path::new("c")).is_some());
    }
}
