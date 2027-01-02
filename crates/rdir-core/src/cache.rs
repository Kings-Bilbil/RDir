use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use crate::entry::FileEntry;
use crate::ops::path_key;

/// Bounded LRU directory cache so Back/Forward navigation feels instantaneous
/// without allowing memory usage to grow unbounded across huge directories.
pub struct DirCache {
    max_dirs: usize,
    max_total_entries: usize,
    total_entries: usize,
    order: VecDeque<String>,
    map: HashMap<String, Vec<FileEntry>>,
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
        let key = path_key(path);
        let entries = self.map.get(&key)?.clone();
        self.touch(&key);
        Some(entries)
    }

    pub fn insert(&mut self, path: PathBuf, entries: Vec<FileEntry>) {
        // Skip caching absurdly massive single directories so RAM stays lean.
        if entries.len() > self.max_total_entries {
            self.invalidate(&path);
            return;
        }
        let key = path_key(&path);
        if let Some(old) = self.map.remove(&key) {
            self.total_entries = self.total_entries.saturating_sub(old.len());
            self.order.retain(|p| p != &key);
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
        self.order.push_back(key.clone());
        self.map.insert(key, entries);
    }

    pub fn invalidate(&mut self, path: &Path) {
        let key = path_key(path);
        if let Some(old) = self.map.remove(&key) {
            self.total_entries = self.total_entries.saturating_sub(old.len());
            self.order.retain(|p| p != &key);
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

    fn touch(&mut self, key: &str) {
        if self.order.back().map(String::as_str) == Some(key) {
            return;
        }
        self.order.retain(|p| p != key);
        self.order.push_back(key.to_string());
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

    #[cfg(windows)]
    #[test]
    fn cache_is_case_insensitive_on_windows() {
        let mut cache = DirCache::new(4, 100);
        cache.insert(PathBuf::from(r"C:\Users\Demo"), dummy(3));
        assert!(cache.get(Path::new(r"c:\users\demo")).is_some());
        cache.invalidate(Path::new(r"C:\USERS\DEMO"));
        assert!(cache.get(Path::new(r"C:\Users\Demo")).is_none());
    }
}
