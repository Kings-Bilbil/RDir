use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

use rdir_core::{
    sort_entries, FileEntry, PreviewData, SearchHit, SortKey, SortOrder, TransferProgress,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneId {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardMode {
    Copy,
    Cut,
}

#[derive(Debug, Clone)]
pub struct FileClipboard {
    pub mode: ClipboardMode,
    pub paths: Vec<PathBuf>,
}

/// Logical destination displayed inside a tab (mirrors Windows 11 Home / This PC / folder).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TabLocation {
    Home,
    ThisPc,
    Dir(PathBuf),
}

impl TabLocation {
    pub fn as_dir(&self) -> Option<&Path> {
        match self {
            Self::Dir(p) => Some(p.as_path()),
            Self::Home | Self::ThisPc => None,
        }
    }

    pub fn title(&self) -> String {
        match self {
            Self::Home => String::from("Home"),
            Self::ThisPc => String::from("This PC"),
            Self::Dir(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    let raw = p.to_string_lossy();
                    let trimmed = raw.trim_end_matches('\\');
                    if trimmed.len() == 2 && trimmed.ends_with(':') {
                        format!("Local Disk ({trimmed})")
                    } else {
                        raw.into_owned()
                    }
                }),
        }
    }

    pub fn display_path(&self) -> String {
        match self {
            Self::Home => String::from("Home"),
            Self::ThisPc => String::from("This PC"),
            Self::Dir(p) => p.to_string_lossy().into_owned(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct InlineRenameState {
    pub path: PathBuf,
    pub text: String,
    pub is_dir: bool,
    pub focus_requested: bool,
}

#[derive(Debug, Clone)]
pub struct TypeAheadState {
    pub buffer: String,
    pub last_typed: Instant,
}

#[derive(Debug, Clone)]
pub struct ClosedTab {
    pub pane: PaneId,
    pub location: TabLocation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingConflictOp {
    Copy,
    Move,
}

#[derive(Debug, Clone, Copy)]
pub struct MarqueeState {
    pub origin: egui::Pos2,
    pub current: egui::Pos2,
    pub additive: bool,
}

#[derive(Debug, Clone)]
pub struct TabState {
    pub id: u64,
    pub location: TabLocation,
    pub history: Vec<TabLocation>,
    pub history_idx: usize,
    pub entries: Vec<FileEntry>,
    /// Indices into `entries` matching the active in-memory filter.
    pub visible: Vec<usize>,
    pub filter_text: String,
    pub sort_key: SortKey,
    pub sort_order: SortOrder,
    pub selected: HashSet<PathBuf>,
    pub anchor_row: Option<usize>,
    pub focused_row: Option<usize>,
    pub scroll_to_row: Option<usize>,
    pub loading: bool,
    pub last_load_ms: Option<f32>,
    pub error: Option<String>,
    pub edit_path_mode: bool,
    pub path_input: String,
    pub inline_rename: Option<InlineRenameState>,
    pub marquee: Option<MarqueeState>,
    pub folder_sizes: HashMap<PathBuf, u64>,
    pub calculating_sizes: HashSet<PathBuf>,
    pub folder_size_cancels: HashMap<PathBuf, Arc<AtomicBool>>,
    pub request_seq: u64,
    pub search_hits: Vec<SearchHit>,
    pub search_searching: bool,
    pub search_seq: u64,
    pub search_cancel: Option<Arc<AtomicBool>>,
    pub search_pending_at: Option<Instant>,
    pub search_scope_label: String,
    pub search_seeded_local: bool,
}

impl TabState {
    pub fn new(id: u64, location: TabLocation, sort_key: SortKey, sort_order: SortOrder) -> Self {
        let path_input = location.display_path();
        let loading = matches!(location, TabLocation::Dir(_));
        Self {
            id,
            location: location.clone(),
            history: vec![location],
            history_idx: 0,
            entries: Vec::new(),
            visible: Vec::new(),
            filter_text: String::new(),
            sort_key,
            sort_order,
            selected: HashSet::new(),
            anchor_row: None,
            focused_row: None,
            scroll_to_row: None,
            loading,
            last_load_ms: None,
            error: None,
            edit_path_mode: false,
            path_input,
            inline_rename: None,
            marquee: None,
            folder_sizes: HashMap::new(),
            calculating_sizes: HashSet::new(),
            folder_size_cancels: HashMap::new(),
            request_seq: 0,
            search_hits: Vec::new(),
            search_searching: false,
            search_seq: 0,
            search_cancel: None,
            search_pending_at: None,
            search_scope_label: String::new(),
            search_seeded_local: false,
        }
    }

    pub fn is_search_active(&self) -> bool {
        !self.filter_text.trim().is_empty()
    }

    pub fn cancel_search(&mut self) {
        if let Some(cancel) = self.search_cancel.take() {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.search_searching = false;
        self.search_pending_at = None;
        self.search_seeded_local = false;
    }

    pub fn cancel_folder_sizes(&mut self) {
        for (_, cancel) in self.folder_size_cancels.drain() {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.calculating_sizes.clear();
    }

    pub fn current_dir(&self) -> Option<&Path> {
        self.location.as_dir()
    }

    pub fn title(&self) -> String {
        self.location.title()
    }

    pub fn can_go_back(&self) -> bool {
        self.history_idx > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_idx + 1 < self.history.len()
    }

    pub fn can_go_up(&self) -> bool {
        match &self.location {
            TabLocation::Dir(_) => true,
            TabLocation::Home | TabLocation::ThisPc => false,
        }
    }

    pub fn record_history(&mut self, loc: &TabLocation) {
        if self.history.get(self.history_idx) == Some(loc) {
            return;
        }
        self.history.truncate(self.history_idx + 1);
        self.history.push(loc.clone());
        self.history_idx = self.history.len() - 1;
    }

    pub fn rebuild_visible(&mut self) {
        let needle = self.filter_text.trim().to_ascii_lowercase();
        self.visible.clear();
        if needle.is_empty() {
            self.visible.extend(0..self.entries.len());
        } else {
            for (idx, entry) in self.entries.iter().enumerate() {
                if entry.name_lower.contains(&needle) {
                    self.visible.push(idx);
                }
            }
        }
        if let Some(row) = self.focused_row {
            if self.visible.is_empty() {
                self.focused_row = None;
            } else if row >= self.visible.len() {
                self.focused_row = Some(self.visible.len() - 1);
            }
        }
    }

    pub fn resort(&mut self) {
        sort_entries(&mut self.entries, self.sort_key, self.sort_order, true);
        self.rebuild_visible();
    }

    pub fn select_all_active(&mut self) {
        self.selected.clear();
        if self.is_search_active() {
            for hit in &self.search_hits {
                self.selected.insert(hit.entry.path.clone());
            }
        } else {
            for &idx in &self.visible {
                if let Some(e) = self.entries.get(idx) {
                    self.selected.insert(e.path.clone());
                }
            }
        }
    }

    pub fn active_item_count(&self) -> usize {
        if self.is_search_active() {
            self.search_hits.len()
        } else {
            self.visible.len()
        }
    }

    pub fn active_entry_at(&self, row: usize) -> Option<&FileEntry> {
        if self.is_search_active() {
            self.search_hits.get(row).map(|h| &h.entry)
        } else {
            self.visible.get(row).and_then(|&i| self.entries.get(i))
        }
    }

    pub fn selected_paths_ordered(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if self.is_search_active() {
            for hit in &self.search_hits {
                if self.selected.contains(&hit.entry.path) {
                    out.push(hit.entry.path.clone());
                }
            }
            if out.is_empty() {
                if let Some(row) = self.focused_row {
                    if let Some(hit) = self.search_hits.get(row) {
                        out.push(hit.entry.path.clone());
                    }
                }
            }
            return out;
        }
        for &idx in &self.visible {
            if let Some(entry) = self.entries.get(idx) {
                if self.selected.contains(&entry.path) {
                    out.push(entry.path.clone());
                }
            }
        }
        if out.is_empty() {
            if let Some(row) = self.focused_row {
                if let Some(entry) = self.visible.get(row).and_then(|&i| self.entries.get(i)) {
                    out.push(entry.path.clone());
                }
            }
        }
        out
    }

    pub fn primary_selected_entry(&self) -> Option<&FileEntry> {
        if self.is_search_active() {
            if let Some(row) = self.focused_row {
                if let Some(hit) = self.search_hits.get(row) {
                    return Some(&hit.entry);
                }
            }
            return self
                .search_hits
                .iter()
                .map(|h| &h.entry)
                .find(|e| self.selected.contains(&e.path));
        }
        if let Some(row) = self.focused_row {
            if let Some(entry) = self.visible.get(row).and_then(|&i| self.entries.get(i)) {
                return Some(entry);
            }
        }
        self.visible
            .iter()
            .filter_map(|&i| self.entries.get(i))
            .find(|e| self.selected.contains(&e.path))
    }

    pub fn selected_file_bytes(&self) -> u64 {
        if self.is_search_active() {
            return self
                .search_hits
                .iter()
                .map(|h| &h.entry)
                .filter(|e| self.selected.contains(&e.path))
                .filter_map(|e| e.size)
                .sum();
        }
        self.visible
            .iter()
            .filter_map(|&i| self.entries.get(i))
            .filter(|e| self.selected.contains(&e.path))
            .filter_map(|e| e.size)
            .sum()
    }
}

pub struct PaneState {
    pub tabs: Vec<TabState>,
    pub active_tab: usize,
}

impl PaneState {
    pub fn new(initial: TabState) -> Self {
        Self {
            tabs: vec![initial],
            active_tab: 0,
        }
    }

    pub fn tab(&self) -> &TabState {
        &self.tabs[self.active_tab.min(self.tabs.len() - 1)]
    }

    pub fn tab_mut(&mut self) -> &mut TabState {
        let idx = self.active_tab.min(self.tabs.len() - 1);
        &mut self.tabs[idx]
    }
}

/// Lazy expandable folder-tree state for the Windows 11 left navigation pane.
pub struct NavTreeState {
    pub expanded: HashSet<PathBuf>,
    pub children: HashMap<PathBuf, Vec<(String, PathBuf)>>,
    pub loading: HashSet<PathBuf>,
    pub quick_access_open: bool,
    pub this_pc_open: bool,
}

impl Default for NavTreeState {
    fn default() -> Self {
        Self {
            expanded: HashSet::new(),
            children: HashMap::new(),
            loading: HashSet::new(),
            quick_access_open: true,
            this_pc_open: true,
        }
    }
}

/// Bounded LRU texture cache for lazy image thumbnails in icon grid views.
pub struct ThumbnailCache {
    max_items: usize,
    order: VecDeque<PathBuf>,
    textures: HashMap<PathBuf, egui::TextureHandle>,
    pub in_flight: HashSet<PathBuf>,
    pub failed: HashSet<PathBuf>,
}

impl ThumbnailCache {
    pub fn new(max_items: usize) -> Self {
        Self {
            max_items: max_items.max(16),
            order: VecDeque::with_capacity(max_items),
            textures: HashMap::with_capacity(max_items),
            in_flight: HashSet::new(),
            failed: HashSet::new(),
        }
    }

    pub fn get(&mut self, path: &Path) -> Option<&egui::TextureHandle> {
        if !self.textures.contains_key(path) {
            return None;
        }
        if self.order.back().map(|p| p.as_path()) != Some(path) {
            self.order.retain(|p| p.as_path() != path);
            self.order.push_back(path.to_path_buf());
        }
        self.textures.get(path)
    }

    pub fn insert(&mut self, path: PathBuf, tex: egui::TextureHandle) {
        self.in_flight.remove(&path);
        if self.textures.contains_key(&path) {
            self.order.retain(|p| p != &path);
        }
        while self.textures.len() >= self.max_items {
            if let Some(oldest) = self.order.pop_front() {
                self.textures.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(path.clone());
        self.textures.insert(path, tex);
    }

    pub fn mark_failed(&mut self, path: PathBuf) {
        self.in_flight.remove(&path);
        if self.failed.len() >= 1_024 {
            self.failed.clear();
        }
        self.failed.insert(path);
    }

    pub fn clear(&mut self) {
        self.textures.clear();
        self.order.clear();
        self.in_flight.clear();
        self.failed.clear();
    }
}

/// Returns the cache key for native OS shell icons, or `None` for directories
/// (which keep the Fluent amber folder icon).
pub fn shell_icon_cache_key(entry: &FileEntry) -> Option<String> {
    if entry.is_dir() {
        return None;
    }
    if matches!(
        entry.ext.as_str(),
        "lnk" | "exe" | "ico" | "url" | "cur" | "ani"
    ) {
        Some(entry.path.to_string_lossy().into_owned())
    } else if !entry.ext.is_empty() {
        Some(format!("ext:{}", entry.ext))
    } else {
        Some(String::from("ext:_none"))
    }
}

/// Bounded LRU texture cache for native Windows Shell icons (`.lnk`, `.exe`, file types).
pub struct ShellIconCache {
    max_items: usize,
    order: VecDeque<(String, bool)>,
    textures: HashMap<(String, bool), egui::TextureHandle>,
    pub in_flight: HashSet<(String, bool)>,
    pub failed: HashSet<(String, bool)>,
}

impl ShellIconCache {
    pub fn new(max_items: usize) -> Self {
        Self {
            max_items: max_items.max(32),
            order: VecDeque::with_capacity(max_items),
            textures: HashMap::with_capacity(max_items),
            in_flight: HashSet::new(),
            failed: HashSet::new(),
        }
    }

    pub fn get(&mut self, cache_key: &str, large: bool) -> Option<&egui::TextureHandle> {
        let key = (cache_key.to_owned(), large);
        if !self.textures.contains_key(&key) {
            return None;
        }
        if self.order.back() != Some(&key) {
            self.order.retain(|k| k != &key);
            self.order.push_back(key.clone());
        }
        self.textures.get(&key)
    }

    pub fn insert(&mut self, cache_key: String, large: bool, tex: egui::TextureHandle) {
        let key = (cache_key, large);
        self.in_flight.remove(&key);
        if self.textures.contains_key(&key) {
            self.order.retain(|k| k != &key);
        }
        while self.textures.len() >= self.max_items {
            if let Some(oldest) = self.order.pop_front() {
                self.textures.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(key.clone());
        self.textures.insert(key, tex);
    }

    pub fn mark_failed(&mut self, cache_key: String, large: bool) {
        let key = (cache_key, large);
        self.in_flight.remove(&key);
        if self.failed.len() >= 1_024 {
            self.failed.clear();
        }
        self.failed.insert(key);
    }

    #[allow(dead_code)]
    pub fn clear(&mut self) {
        self.textures.clear();
        self.order.clear();
        self.in_flight.clear();
        self.failed.clear();
    }
}

#[derive(Debug, Clone)]
pub enum DialogKind {
    NewFolder {
        parent: PathBuf,
        name: String,
    },
    NewFile {
        parent: PathBuf,
        name: String,
    },
    ConfirmTrash {
        paths: Vec<PathBuf>,
    },
    ConfirmPermanentDelete {
        paths: Vec<PathBuf>,
    },
    ConfirmCloseWithTasks,
    OpErrorReport {
        label: String,
        errors: Vec<String>,
    },
    ConfirmUncNavigation {
        pane: PaneId,
        path: PathBuf,
        new_tab: bool,
    },
    ConfirmUncTransfer {
        op: PendingConflictOp,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        from_os_cut: bool,
    },
    ConfirmExtensionChange {
        pane: PaneId,
        path: PathBuf,
        new_name: String,
        old_ext: String,
        new_ext: String,
    },
    ResolveConflict {
        op: PendingConflictOp,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        conflicts: Vec<String>,
        from_os_cut: bool,
    },
    Properties {
        entry: FileEntry,
        dir_size: Option<u64>,
    },
    About,
}

pub struct ActiveTask {
    pub id: u64,
    pub label: String,
    pub progress: Option<TransferProgress>,
    pub cancel: Arc<AtomicBool>,
}

pub struct PreviewState {
    pub path: Option<PathBuf>,
    pub loading: bool,
    pub data: PreviewData,
    pub texture: Option<(PathBuf, egui::TextureHandle)>,
    pub seq: u64,
}

impl Default for PreviewState {
    fn default() -> Self {
        Self {
            path: None,
            loading: false,
            data: PreviewData::None,
            texture: None,
            seq: 0,
        }
    }
}

pub struct Toast {
    pub message: String,
    pub is_error: bool,
    pub expires_at: Instant,
}
