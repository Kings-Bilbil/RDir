use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

use rdir_core::{
    sort_entries, EntryKind, FileEntry, PreviewData, SearchHit, SortKey, SortOrder,
    TransferProgress,
};

use crate::d2d::D2dBitmap;
use crate::geom::Pt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaneId {
    Left,
    Right,
}

impl PaneId {
    pub fn idx(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
        }
    }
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
    pub is_dir: bool,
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
    pub origin: Pt,
    pub origin_scroll_y: f32,
    pub current: Pt,
    pub additive: bool,
}

#[derive(Debug, Clone)]
pub struct TabState {
    pub id: u64,
    pub location: TabLocation,
    pub history: Vec<TabLocation>,
    pub history_idx: usize,
    pub entries: Vec<FileEntry>,
    pub visible: Vec<usize>,
    pub filter_text: String,
    pub sort_key: SortKey,
    pub sort_order: SortOrder,
    pub selected: HashSet<PathBuf>,
    pub anchor_row: Option<usize>,
    pub focused_row: Option<usize>,
    pub scroll_to_row: Option<usize>,
    pub scroll_y: f32,
    pub loading: bool,
    pub last_load_ms: Option<f32>,
    pub error: Option<String>,
    pub edit_path_mode: bool,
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
    pub dir_is_removable_or_net: bool,
}

impl TabState {
    pub fn new(id: u64, location: TabLocation, sort_key: SortKey, sort_order: SortOrder) -> Self {
        let loading = matches!(location, TabLocation::Dir(_));
        let dir_is_removable_or_net =
            matches!(&location, TabLocation::Dir(d) if rdir_core::is_network_drive_path(d));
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
            scroll_y: 0.0,
            loading,
            last_load_ms: None,
            error: None,
            edit_path_mode: false,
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
            dir_is_removable_or_net,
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
        const MAX_HISTORY: usize = 100;
        if self.history.len() > MAX_HISTORY {
            let excess = self.history.len() - MAX_HISTORY;
            self.history.drain(0..excess);
        }
        self.history_idx = self.history.len() - 1;
    }

    pub fn rebuild_visible(&mut self) {
        let needle = self.filter_text.trim().to_lowercase();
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
        if let Some(anchor) = self.anchor_row {
            if self.visible.is_empty() {
                self.anchor_row = None;
            } else if anchor >= self.visible.len() {
                self.anchor_row = Some(self.visible.len() - 1);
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
            return out;
        }
        for &idx in &self.visible {
            if let Some(entry) = self.entries.get(idx) {
                if self.selected.contains(&entry.path) {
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
                    if self.selected.contains(&hit.entry.path) {
                        return Some(&hit.entry);
                    }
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
                if self.selected.contains(&entry.path) {
                    return Some(entry);
                }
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
                .fold(0u64, u64::saturating_add);
        }
        self.visible
            .iter()
            .filter_map(|&i| self.entries.get(i))
            .filter(|e| self.selected.contains(&e.path))
            .filter_map(|e| e.size)
            .fold(0u64, u64::saturating_add)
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

pub struct NavTreeState {
    pub expanded: HashSet<PathBuf>,
    pub children: HashMap<PathBuf, Vec<(String, PathBuf)>>,
    pub loading: HashSet<PathBuf>,
    pub this_pc_open: bool,
}

impl Default for NavTreeState {
    fn default() -> Self {
        Self {
            expanded: HashSet::new(),
            children: HashMap::new(),
            loading: HashSet::new(),
            this_pc_open: true,
        }
    }
}

/// Bounded LRU bitmap cache for lazy image/video thumbnails in icon grid views.
pub struct ThumbnailCache {
    max_items: usize,
    order: VecDeque<PathBuf>,
    bitmaps: HashMap<PathBuf, D2dBitmap>,
    pub in_flight: HashSet<PathBuf>,
    pub failed: HashSet<PathBuf>,
}

impl ThumbnailCache {
    pub fn new(max_items: usize) -> Self {
        Self {
            max_items: max_items.max(16),
            order: VecDeque::with_capacity(max_items),
            bitmaps: HashMap::with_capacity(max_items),
            in_flight: HashSet::new(),
            failed: HashSet::new(),
        }
    }

    pub fn get(&mut self, path: &Path) -> Option<&D2dBitmap> {
        if !self.bitmaps.contains_key(path) {
            return None;
        }
        if self.order.back().map(|p| p.as_path()) != Some(path) {
            self.order.retain(|p| p.as_path() != path);
            self.order.push_back(path.to_path_buf());
        }
        self.bitmaps.get(path)
    }

    pub fn insert(&mut self, path: PathBuf, bmp: D2dBitmap) {
        self.in_flight.remove(&path);
        if self.bitmaps.contains_key(&path) {
            self.order.retain(|p| p != &path);
        }
        while self.bitmaps.len() >= self.max_items {
            if let Some(oldest) = self.order.pop_front() {
                self.bitmaps.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(path.clone());
        self.bitmaps.insert(path, bmp);
    }

    pub fn mark_failed(&mut self, path: PathBuf) {
        self.in_flight.remove(&path);
        if self.failed.len() >= 1_024 {
            self.failed.clear();
        }
        self.failed.insert(path);
    }

    pub fn clear(&mut self) {
        self.bitmaps.clear();
        self.order.clear();
        self.in_flight.clear();
        self.failed.clear();
    }
}

pub fn shell_icon_cache_key(entry: &FileEntry, dir_is_net: bool) -> Option<String> {
    if entry.is_dir() {
        return if entry.kind == EntryKind::Dir && !dir_is_net && entry.readonly {
            Some(format!("dir:{}", entry.path.to_string_lossy()))
        } else {
            None
        };
    }
    if entry.kind != EntryKind::Symlink
        && !dir_is_net
        && rdir_core::is_per_file_icon_ext(&entry.ext)
    {
        Some(entry.path.to_string_lossy().into_owned())
    } else if !entry.ext.is_empty() {
        Some(format!("ext:{}", entry.ext))
    } else {
        Some(String::from("ext:_none"))
    }
}

/// Bounded LRU bitmap cache for native Windows Shell icons (`.lnk`, `.exe`, file types).
pub struct ShellIconCache {
    max_items: usize,
    order: VecDeque<(String, bool)>,
    bitmaps: HashMap<(String, bool), D2dBitmap>,
    pub in_flight: HashSet<(String, bool)>,
    pub failed: HashSet<(String, bool)>,
}

impl ShellIconCache {
    pub fn new(max_items: usize) -> Self {
        Self {
            max_items: max_items.max(32),
            order: VecDeque::with_capacity(max_items),
            bitmaps: HashMap::with_capacity(max_items),
            in_flight: HashSet::new(),
            failed: HashSet::new(),
        }
    }

    pub fn get(&mut self, cache_key: &str, large: bool) -> Option<&D2dBitmap> {
        let key = (cache_key.to_owned(), large);
        if !self.bitmaps.contains_key(&key) {
            return None;
        }
        if self.order.back() != Some(&key) {
            self.order.retain(|k| k != &key);
            self.order.push_back(key.clone());
        }
        self.bitmaps.get(&key)
    }

    pub fn insert(&mut self, cache_key: String, large: bool, bmp: D2dBitmap) {
        let key = (cache_key, large);
        self.in_flight.remove(&key);
        if self.bitmaps.contains_key(&key) {
            self.order.retain(|k| k != &key);
        }
        while self.bitmaps.len() >= self.max_items {
            if let Some(oldest) = self.order.pop_front() {
                self.bitmaps.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(key.clone());
        self.bitmaps.insert(key, bmp);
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
        self.bitmaps.clear();
        self.order.clear();
        self.in_flight.clear();
        self.failed.clear();
    }
}

#[derive(Debug, Clone)]
pub enum DialogKind {
    NewFolder {
        parent: PathBuf,
    },
    NewFile {
        parent: PathBuf,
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
    ConfirmUncArchive {
        is_extract: bool,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
    },
    ConfirmRemoteShortcut {
        path: PathBuf,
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
    pub bitmap: Option<(PathBuf, D2dBitmap)>,
    pub seq: u64,
    pub text_measure_cache: Option<(f32, f32)>,
}

impl Default for PreviewState {
    fn default() -> Self {
        Self {
            path: None,
            loading: false,
            data: PreviewData::None,
            bitmap: None,
            seq: 0,
            text_measure_cache: None,
        }
    }
}

pub struct Toast {
    pub message: String,
    pub is_error: bool,
    pub expires_at: Instant,
}
