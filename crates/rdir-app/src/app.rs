use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, unbounded, Receiver, Sender};
use eframe::egui;
use rdir_core::{
    apply_undo, clear_clipboard_files, create_dir, create_file, find_conflicts,
    get_clipboard_files, has_clipboard_files, is_drive_root_path, is_unc_path, open_terminal_in,
    quick_access_dirs, rename_item, set_clipboard_files, unique_dest_path, AppConfig,
    ConflictPolicy, DirCache, DirWatcher, DriveInfo, DriveKind, EntryKind, OsClipboardMode,
    PreviewData, QuickAccess, SortKey, SortOrder, UndoAction, UndoStack, ViewMode,
};

use crate::chrome;
use crate::sidebar;
use crate::state::{
    ActiveTask, ClipboardMode, ClosedTab, DialogKind, FileClipboard, InlineRenameState,
    NavTreeState, PaneId, PaneState, PendingConflictOp, PreviewState, ShellIconCache, TabLocation,
    TabState, ThumbnailCache, Toast, TypeAheadState,
};
use crate::theme::{apply_theme, install_system_fonts, Palette};
use crate::views;
use crate::worker::{
    spawn_compress_zip, spawn_copy, spawn_delete_permanent, spawn_extract_zip, spawn_folder_size,
    spawn_list_dir, spawn_list_drives, spawn_list_subdirs, spawn_move, spawn_open_item,
    spawn_open_with_dialog, spawn_preview, spawn_search, spawn_shell_icon, spawn_thumbnail,
    spawn_trash, IconLoadResult, ListDirRequest, WorkerEvent,
};

pub struct RDirApp {
    pub config: AppConfig,
    pub cache: DirCache,
    pub thumbnails: ThumbnailCache,
    pub shell_icons: ShellIconCache,
    pub nav_tree: NavTreeState,
    pub undo_stack: UndoStack,
    pub closed_tabs: Vec<ClosedTab>,
    pub type_ahead: Option<TypeAheadState>,
    pub os_clipboard_has_files: bool,
    pub dragging_tab: Option<usize>,
    last_clipboard_poll: Instant,
    last_size_save: Instant,
    pub left: PaneState,
    pub right: PaneState,
    pub active_pane: PaneId,
    pub quick_access: Vec<QuickAccess>,
    pub drives: Vec<DriveInfo>,
    pub clipboard: Option<FileClipboard>,
    pub dialog: Option<DialogKind>,
    pub dialog_focus_pending: bool,
    pub preview: PreviewState,
    pub command_palette_open: bool,
    pub command_palette_query: String,
    pub command_palette_selected: usize,
    pub command_palette_focus: bool,
    pub active_tasks: Vec<ActiveTask>,
    pub toast: Option<Toast>,
    pub dragging_paths: Option<Vec<PathBuf>>,
    pub recent_outbound_drag: Option<(Vec<PathBuf>, Instant)>,
    pub focus_path_bar: bool,
    pub focus_filter_bar: bool,
    pub next_tab_id: u64,
    pub next_task_id: u64,
    pub last_drives_refresh: Instant,
    pub pending_watch_refresh: Option<(PathBuf, Instant)>,
    pub pending_watch_first: Option<Instant>,
    pub allow_close_now: bool,

    pub worker_tx: Sender<WorkerEvent>,
    worker_rx: Receiver<WorkerEvent>,
    watch_rx: Receiver<PathBuf>,
    watcher: Option<DirWatcher>,
    initial_load_done: bool,
}

impl RDirApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_arg: Option<PathBuf>) -> Self {
        install_system_fonts(&cc.egui_ctx);
        let config = AppConfig::load();
        apply_theme(&cc.egui_ctx, config.dark_mode);
        cc.egui_ctx
            .send_viewport_cmd(egui::ViewportCommand::SetTheme(if config.dark_mode {
                egui::SystemTheme::Dark
            } else {
                egui::SystemTheme::Light
            }));

        let quick_access = quick_access_dirs();
        let mut startup_unc_dialog: Option<PathBuf> = None;
        let initial_loc = if let Some(arg) = initial_arg {
            if is_unc_path(&arg) {
                startup_unc_dialog = Some(arg);
                TabLocation::Home
            } else if arg.is_dir() {
                TabLocation::Dir(arg)
            } else {
                TabLocation::Home
            }
        } else {
            TabLocation::Home
        };

        let (worker_tx, worker_rx) = unbounded();
        let (watch_tx, watch_rx) = bounded(256);
        let watcher = DirWatcher::new(watch_tx).ok();

        let left_tab = TabState::new(1, initial_loc.clone(), config.sort_key, config.sort_order);
        let right_tab = TabState::new(2, initial_loc, config.sort_key, config.sort_order);

        let mut app = Self {
            config,
            cache: DirCache::new(32, 60_000),
            thumbnails: ThumbnailCache::new(128),
            shell_icons: ShellIconCache::new(256),
            nav_tree: NavTreeState::default(),
            undo_stack: UndoStack::default(),
            closed_tabs: Vec::new(),
            type_ahead: None,
            os_clipboard_has_files: has_clipboard_files(),
            dragging_tab: None,
            last_clipboard_poll: Instant::now(),
            last_size_save: Instant::now(),
            left: PaneState::new(left_tab),
            right: PaneState::new(right_tab),
            active_pane: PaneId::Left,
            quick_access,
            drives: Vec::new(),
            clipboard: None,
            dialog: None,
            dialog_focus_pending: false,
            preview: PreviewState::default(),
            command_palette_open: false,
            command_palette_query: String::new(),
            command_palette_selected: 0,
            command_palette_focus: false,
            active_tasks: Vec::new(),
            toast: None,
            dragging_paths: None,
            recent_outbound_drag: None,
            focus_path_bar: false,
            focus_filter_bar: false,
            next_tab_id: 3,
            next_task_id: 1,
            last_drives_refresh: Instant::now(),
            pending_watch_refresh: None,
            pending_watch_first: None,
            allow_close_now: false,
            worker_tx,
            worker_rx,
            watch_rx,
            watcher,
            initial_load_done: false,
        };

        if let Some(unc) = startup_unc_dialog {
            app.dialog = Some(DialogKind::ConfirmUncNavigation {
                pane: PaneId::Left,
                path: unc,
                new_tab: false,
            });
        }

        app.trigger_initial_loads(&cc.egui_ctx);
        app
    }

    fn trigger_initial_loads(&mut self, ctx: &egui::Context) {
        if self.initial_load_done {
            return;
        }
        self.initial_load_done = true;
        spawn_list_drives(self.worker_tx.clone(), ctx.clone());
        let left_loc = self.left.tab().location.clone();
        self.load_location(PaneId::Left, left_loc, false, false, false, ctx);
        if self.config.dual_pane {
            let right_loc = self.right.tab().location.clone();
            self.load_location(PaneId::Right, right_loc, false, false, false, ctx);
        }
        self.sync_window_title(ctx);
    }

    pub fn pane(&self, id: PaneId) -> &PaneState {
        match id {
            PaneId::Left => &self.left,
            PaneId::Right => &self.right,
        }
    }

    pub fn pane_mut(&mut self, id: PaneId) -> &mut PaneState {
        match id {
            PaneId::Left => &mut self.left,
            PaneId::Right => &mut self.right,
        }
    }

    pub fn active_dir(&self) -> Option<PathBuf> {
        self.pane(self.active_pane)
            .tab()
            .current_dir()
            .map(|p| p.to_path_buf())
    }

    pub fn notify(&mut self, message: impl Into<String>, is_error: bool) {
        self.toast = Some(Toast {
            message: message.into(),
            is_error,
            expires_at: Instant::now() + Duration::from_secs(if is_error { 5 } else { 3 }),
        });
    }

    fn sync_window_title(&self, ctx: &egui::Context) {
        let title = format!("{} - RDir", self.pane(self.active_pane).tab().title());
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
    }

    pub fn navigate_to(&mut self, pane: PaneId, target: PathBuf, ctx: &egui::Context) {
        self.navigate_to_location(pane, TabLocation::Dir(target), ctx);
    }

    fn is_fixed_local_dir(&self, dir: &Path) -> bool {
        if is_unc_path(dir) {
            return false;
        }
        let s = dir.to_string_lossy().to_ascii_uppercase();
        if let Some(d) = self.drives.iter().find(|drv| {
            let r = drv.root.to_string_lossy().to_ascii_uppercase();
            s.starts_with(&r)
        }) {
            return d.kind == DriveKind::Fixed;
        }
        true
    }

    pub fn navigate_to_location(&mut self, pane: PaneId, target: TabLocation, ctx: &egui::Context) {
        if let TabLocation::Dir(ref dir) = target {
            if is_unc_path(dir) {
                self.open_dialog(DialogKind::ConfirmUncNavigation {
                    pane,
                    path: dir.clone(),
                    new_tab: false,
                });
                return;
            }
            if !dir.is_dir() {
                self.notify(format!("Folder not found: {}", dir.display()), true);
                return;
            }
            if self.is_fixed_local_dir(dir) {
                self.config.last_dir = Some(dir.clone());
                self.config.save();
            }
        }
        self.active_pane = pane;
        self.load_location(pane, target, true, true, false, ctx);
        self.sync_window_title(ctx);
    }

    pub fn navigate_to_confirmed_unc(&mut self, pane: PaneId, dir: PathBuf, ctx: &egui::Context) {
        if !dir.is_dir() {
            self.notify(
                format!("Network folder not reachable: {}", dir.display()),
                true,
            );
            return;
        }
        self.active_pane = pane;
        self.load_location(pane, TabLocation::Dir(dir), true, true, false, ctx);
        self.sync_window_title(ctx);
    }

    pub fn load_location(
        &mut self,
        pane: PaneId,
        loc: TabLocation,
        record_hist: bool,
        use_cache: bool,
        preserve_selection: bool,
        ctx: &egui::Context,
    ) {
        let TabLocation::Dir(dir) = loc else {
            let tab = self.pane_mut(pane).tab_mut();
            tab.location = loc.clone();
            tab.path_input = loc.display_path();
            tab.edit_path_mode = false;
            tab.inline_rename = None;
            tab.marquee = None;
            tab.error = None;
            tab.loading = false;
            tab.last_load_ms = None;
            tab.entries.clear();
            tab.visible.clear();
            tab.selected.clear();
            tab.anchor_row = None;
            tab.focused_row = None;
            tab.cancel_search();
            tab.cancel_folder_sizes();
            tab.filter_text.clear();
            tab.search_hits.clear();
            if record_hist {
                tab.record_history(&loc);
            }
            if pane == self.active_pane {
                if let Some(watcher) = &mut self.watcher {
                    watcher.unwatch();
                }
            }
            return;
        };

        let show_hidden = self.config.show_hidden;
        let cached = if use_cache {
            self.cache.get(&dir)
        } else {
            None
        };

        let (tab_id, seq, sort_key, sort_order, cache_hit) = {
            let tab = self.pane_mut(pane).tab_mut();
            let new_loc = TabLocation::Dir(dir.clone());
            tab.location = new_loc.clone();
            tab.path_input = dir.to_string_lossy().into_owned();
            tab.edit_path_mode = false;
            tab.inline_rename = None;
            tab.marquee = None;
            tab.error = None;
            if record_hist {
                tab.record_history(&new_loc);
            }
            if !preserve_selection {
                tab.selected.clear();
                tab.anchor_row = None;
                tab.focused_row = None;
                tab.cancel_search();
                tab.cancel_folder_sizes();
                tab.filter_text.clear();
                tab.search_hits.clear();
                tab.folder_sizes.clear();
            }
            tab.request_seq += 1;
            let cache_hit = if let Some(entries) = cached {
                tab.entries = entries;
                tab.loading = false;
                tab.last_load_ms = Some(0.1);
                tab.resort();
                true
            } else {
                tab.loading = true;
                false
            };
            (
                tab.id,
                tab.request_seq,
                tab.sort_key,
                tab.sort_order,
                cache_hit,
            )
        };

        // Always re-attach watcher AND revalidate cache in background so Back/Forward
        // never leaves stale listings or a dead watcher.
        if pane == self.active_pane {
            if let Some(watcher) = &mut self.watcher {
                watcher.watch(&dir);
            }
        }

        let _ = cache_hit;
        spawn_list_dir(
            self.worker_tx.clone(),
            ctx.clone(),
            ListDirRequest {
                pane,
                tab_id,
                seq,
                path: dir,
                show_hidden,
                sort_key,
                sort_order,
                preserve_selection,
            },
        );
    }

    pub fn refresh_pane(&mut self, pane: PaneId, ctx: &egui::Context) {
        let loc = self.pane(pane).tab().location.clone();
        if let TabLocation::Dir(ref dir) = loc {
            self.cache.invalidate(dir);
        }
        self.thumbnails.clear();
        spawn_list_drives(self.worker_tx.clone(), ctx.clone());
        self.load_location(pane, loc, false, false, true, ctx);
    }

    pub fn refresh_dir_if_visible(&mut self, dir: &Path, ctx: &egui::Context) {
        self.cache.invalidate(dir);
        let left_match = self.left.tab().current_dir() == Some(dir);
        let right_match = self.config.dual_pane && self.right.tab().current_dir() == Some(dir);
        if left_match {
            self.load_location(
                PaneId::Left,
                TabLocation::Dir(dir.to_path_buf()),
                false,
                false,
                true,
                ctx,
            );
        }
        if right_match {
            self.load_location(
                PaneId::Right,
                TabLocation::Dir(dir.to_path_buf()),
                false,
                false,
                true,
                ctx,
            );
        }
    }

    pub fn go_back(&mut self, pane: PaneId, ctx: &egui::Context) {
        let target = {
            let tab = self.pane_mut(pane).tab_mut();
            if !tab.can_go_back() {
                return;
            }
            tab.history_idx -= 1;
            tab.history[tab.history_idx].clone()
        };
        self.load_location(pane, target, false, true, false, ctx);
        self.sync_window_title(ctx);
    }

    pub fn go_forward(&mut self, pane: PaneId, ctx: &egui::Context) {
        let target = {
            let tab = self.pane_mut(pane).tab_mut();
            if !tab.can_go_forward() {
                return;
            }
            tab.history_idx += 1;
            tab.history[tab.history_idx].clone()
        };
        self.load_location(pane, target, false, true, false, ctx);
        self.sync_window_title(ctx);
    }

    pub fn go_up(&mut self, pane: PaneId, ctx: &egui::Context) {
        let loc = self.pane(pane).tab().location.clone();
        match loc {
            TabLocation::Dir(dir) => {
                if let Some(parent) = dir.parent() {
                    self.navigate_to(pane, parent.to_path_buf(), ctx);
                } else {
                    self.navigate_to_location(pane, TabLocation::ThisPc, ctx);
                }
            }
            TabLocation::Home | TabLocation::ThisPc => {}
        }
    }

    pub fn new_tab(&mut self, pane: PaneId, ctx: &egui::Context) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let loc = TabLocation::Home;
        let tab = TabState::new(
            id,
            loc.clone(),
            self.config.sort_key,
            self.config.sort_order,
        );
        let p = self.pane_mut(pane);
        p.tabs.push(tab);
        p.active_tab = p.tabs.len() - 1;
        self.sync_window_title(ctx);
    }

    pub fn switch_tab(&mut self, pane: PaneId, idx: usize, ctx: &egui::Context) {
        let p = self.pane_mut(pane);
        if idx >= p.tabs.len() {
            return;
        }
        p.active_tab = idx;
        let loc = p.tab().location.clone();
        let needs_load = matches!(loc, TabLocation::Dir(_)) && p.tab().entries.is_empty();
        if needs_load {
            self.load_location(pane, loc, false, true, false, ctx);
        }
        self.sync_window_title(ctx);
    }

    pub fn close_tab(&mut self, pane: PaneId, idx: usize, ctx: &egui::Context) {
        let p = self.pane_mut(pane);
        if p.tabs.len() <= 1 || idx >= p.tabs.len() {
            return;
        }
        let mut removed = p.tabs.remove(idx);
        removed.cancel_search();
        removed.cancel_folder_sizes();
        if p.active_tab >= p.tabs.len() {
            p.active_tab = p.tabs.len() - 1;
        }
        self.closed_tabs.push(ClosedTab {
            pane,
            location: removed.location,
        });
        if self.closed_tabs.len() > 20 {
            self.closed_tabs.remove(0);
        }
        self.sync_window_title(ctx);
    }

    pub fn open_in_new_tab(&mut self, pane: PaneId, loc: TabLocation, ctx: &egui::Context) {
        if let TabLocation::Dir(ref dir) = loc {
            if is_unc_path(dir) {
                self.open_dialog(DialogKind::ConfirmUncNavigation {
                    pane,
                    path: dir.clone(),
                    new_tab: true,
                });
                return;
            }
        }
        self.open_in_new_tab_unchecked(pane, loc, ctx);
    }

    pub fn open_in_new_tab_confirmed_unc(
        &mut self,
        pane: PaneId,
        dir: PathBuf,
        ctx: &egui::Context,
    ) {
        if !dir.is_dir() {
            self.notify(
                format!("Network folder not reachable: {}", dir.display()),
                true,
            );
            return;
        }
        self.open_in_new_tab_unchecked(pane, TabLocation::Dir(dir), ctx);
    }

    fn open_in_new_tab_unchecked(&mut self, pane: PaneId, loc: TabLocation, ctx: &egui::Context) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let tab = TabState::new(
            id,
            loc.clone(),
            self.config.sort_key,
            self.config.sort_order,
        );
        let p = self.pane_mut(pane);
        p.tabs.push(tab);
        p.active_tab = p.tabs.len() - 1;
        if matches!(loc, TabLocation::Dir(_)) {
            self.load_location(pane, loc, false, true, false, ctx);
        }
        self.sync_window_title(ctx);
    }

    pub fn duplicate_tab(&mut self, pane: PaneId, idx: usize, ctx: &egui::Context) {
        let Some(loc) = self.pane(pane).tabs.get(idx).map(|t| t.location.clone()) else {
            return;
        };
        self.open_in_new_tab(pane, loc, ctx);
    }

    pub fn close_other_tabs(&mut self, pane: PaneId, keep_idx: usize, ctx: &egui::Context) {
        let removed_locs: Vec<_> = {
            let p = self.pane_mut(pane);
            if keep_idx >= p.tabs.len() || p.tabs.len() <= 1 {
                return;
            }
            let kept = p.tabs.remove(keep_idx);
            let mut locs = Vec::with_capacity(p.tabs.len());
            for mut t in p.tabs.drain(..) {
                t.cancel_search();
                t.cancel_folder_sizes();
                locs.push(t.location);
            }
            p.tabs.push(kept);
            p.active_tab = 0;
            locs
        };
        for location in removed_locs {
            self.closed_tabs.push(ClosedTab { pane, location });
        }
        self.sync_window_title(ctx);
    }

    pub fn reopen_closed_tab(&mut self, ctx: &egui::Context) {
        let Some(closed) = self.closed_tabs.pop() else {
            return;
        };
        let pane = if self.config.dual_pane {
            closed.pane
        } else {
            PaneId::Left
        };
        self.open_in_new_tab(pane, closed.location, ctx);
    }

    pub fn move_tab(&mut self, pane: PaneId, from: usize, to: usize) {
        let p = self.pane_mut(pane);
        if from >= p.tabs.len() || to >= p.tabs.len() || from == to {
            return;
        }
        let active_id = p.tab().id;
        let moved = p.tabs.remove(from);
        p.tabs.insert(to, moved);
        if let Some(pos) = p.tabs.iter().position(|t| t.id == active_id) {
            p.active_tab = pos;
        }
    }

    pub fn set_active_pane(&mut self, pane: PaneId, ctx: &egui::Context) {
        if self.active_pane == pane {
            return;
        }
        self.active_pane = pane;
        if let Some(dir) = self.pane(pane).tab().current_dir().map(|d| d.to_path_buf()) {
            if let Some(watcher) = &mut self.watcher {
                watcher.watch(&dir);
            }
        } else if let Some(watcher) = &mut self.watcher {
            watcher.unwatch();
        }
        self.sync_window_title(ctx);
    }

    pub fn active_drive_free_bytes(&self) -> Option<u64> {
        let dir = self.active_dir()?;
        let dir_s = dir.to_string_lossy().to_ascii_uppercase();
        self.drives
            .iter()
            .filter(|d| {
                let r = d.root.to_string_lossy().to_ascii_uppercase();
                dir_s.starts_with(&r)
            })
            .max_by_key(|d| d.root.as_os_str().len())
            .map(|d| d.free_bytes)
            .filter(|&b| b > 0)
    }

    pub fn can_paste(&self) -> bool {
        self.clipboard.is_some() || self.os_clipboard_has_files
    }

    pub fn cycle_tab(&mut self, pane: PaneId, ctx: &egui::Context) {
        let count = self.pane(pane).tabs.len();
        if count > 1 {
            let next = (self.pane(pane).active_tab + 1) % count;
            self.switch_tab(pane, next, ctx);
        }
    }

    pub fn toggle_tree_node(&mut self, dir: PathBuf, ctx: &egui::Context) {
        if self.nav_tree.expanded.contains(&dir) {
            self.nav_tree.expanded.remove(&dir);
            return;
        }
        self.nav_tree.expanded.insert(dir.clone());
        if !self.nav_tree.children.contains_key(&dir) && !self.nav_tree.loading.contains(&dir) {
            self.nav_tree.loading.insert(dir.clone());
            spawn_list_subdirs(
                self.worker_tx.clone(),
                ctx.clone(),
                dir,
                self.config.show_hidden,
            );
        }
    }

    pub fn request_thumbnail(&mut self, path: PathBuf, max_dim: u32, ctx: &egui::Context) {
        if self.thumbnails.in_flight.contains(&path) {
            return;
        }
        self.thumbnails.in_flight.insert(path.clone());
        spawn_thumbnail(self.worker_tx.clone(), ctx.clone(), path, max_dim);
    }

    pub fn request_shell_icon(
        &mut self,
        cache_key: String,
        path: PathBuf,
        large: bool,
        ctx: &egui::Context,
    ) {
        let key = (cache_key.clone(), large);
        if self.shell_icons.in_flight.contains(&key) || self.shell_icons.failed.contains(&key) {
            return;
        }
        self.shell_icons.in_flight.insert(key);
        spawn_shell_icon(self.worker_tx.clone(), ctx.clone(), cache_key, path, large);
    }

    pub fn set_view_mode(&mut self, mode: ViewMode) {
        self.config.view_mode = mode;
        self.config.save();
    }

    pub fn toggle_dual_pane(&mut self, ctx: &egui::Context) {
        self.config.dual_pane = !self.config.dual_pane;
        self.config.save();
        if self.config.dual_pane {
            let right_empty =
                self.right.tab().entries.is_empty() && self.right.tab().history.len() <= 1;
            let loc = if right_empty {
                let left_loc = self.left.tab().location.clone();
                self.right.tab_mut().location = left_loc.clone();
                self.right.tab_mut().history = vec![left_loc.clone()];
                self.right.tab_mut().history_idx = 0;
                left_loc
            } else {
                self.right.tab().location.clone()
            };
            if matches!(loc, TabLocation::Dir(_)) && self.right.tab().entries.is_empty() {
                self.load_location(PaneId::Right, loc, false, true, false, ctx);
            }
        } else {
            self.active_pane = PaneId::Left;
            self.sync_window_title(ctx);
        }
    }

    pub fn toggle_hidden(&mut self, ctx: &egui::Context) {
        self.config.show_hidden = !self.config.show_hidden;
        self.config.save();
        self.cache.clear();
        self.nav_tree.children.clear();
        self.nav_tree.loading.clear();
        self.refresh_pane(PaneId::Left, ctx);
        if self.config.dual_pane {
            self.refresh_pane(PaneId::Right, ctx);
        }
        self.notify(
            if self.config.show_hidden {
                "Hidden items shown"
            } else {
                "Hidden items hidden"
            },
            false,
        );
    }

    pub fn toggle_theme(&mut self, ctx: &egui::Context) {
        self.config.dark_mode = !self.config.dark_mode;
        self.config.save();
        apply_theme(ctx, self.config.dark_mode);
        ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(if self.config.dark_mode {
            egui::SystemTheme::Dark
        } else {
            egui::SystemTheme::Light
        }));
    }

    pub fn toggle_preview(&mut self, ctx: &egui::Context) {
        self.config.show_preview = !self.config.show_preview;
        self.config.save();
        if !self.config.show_preview {
            self.preview.texture = None;
            self.preview.data = PreviewData::None;
            self.preview.path = None;
        } else {
            self.sync_preview(ctx);
        }
    }

    pub fn toggle_bookmark(&mut self, dir: PathBuf) {
        if let Some(pos) = self.config.bookmarks.iter().position(|b| b == &dir) {
            self.config.bookmarks.remove(pos);
            self.notify("Unpinned from Quick access", false);
        } else {
            self.config.bookmarks.push(dir);
            self.notify("Pinned to Quick access", false);
        }
        self.config.save();
    }

    pub fn select_all(&mut self, pane: PaneId) {
        self.pane_mut(pane).tab_mut().select_all_active();
    }

    pub fn start_inline_rename(&mut self, pane: PaneId) {
        let maybe_entry = self.pane(pane).tab().primary_selected_entry().cloned();
        let Some(entry) = maybe_entry else {
            return;
        };
        self.pane_mut(pane).tab_mut().inline_rename = Some(InlineRenameState {
            path: entry.path,
            text: entry.name,
            is_dir: entry.kind == EntryKind::Dir,
            focus_requested: true,
        });
    }

    pub fn commit_inline_rename(&mut self, pane: PaneId, ctx: &egui::Context) {
        let Some(state) = self.pane_mut(pane).tab_mut().inline_rename.take() else {
            return;
        };
        let new_name = state.text.trim().to_string();
        if new_name.is_empty() {
            return;
        }
        if !state.is_dir {
            let old_ext = state
                .path
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            let new_ext = Path::new(&new_name)
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if old_ext != new_ext {
                self.open_dialog(DialogKind::ConfirmExtensionChange {
                    pane,
                    path: state.path,
                    new_name,
                    old_ext,
                    new_ext,
                });
                return;
            }
        }
        self.execute_rename_confirmed(pane, state.path, new_name, ctx);
    }

    pub fn execute_rename_confirmed(
        &mut self,
        pane: PaneId,
        old_path: PathBuf,
        new_name: String,
        ctx: &egui::Context,
    ) {
        match rename_item(&old_path, &new_name) {
            Ok(new_path) => {
                if new_path != old_path {
                    self.undo_stack.push(UndoAction::Rename {
                        from: old_path.clone(),
                        to: new_path.clone(),
                    });
                    // Keep active search results and selection synchronized after rename.
                    let tab = self.pane_mut(pane).tab_mut();
                    if tab.selected.remove(&old_path) {
                        tab.selected.insert(new_path.clone());
                    }
                    for hit in &mut tab.search_hits {
                        if hit.entry.path == old_path {
                            hit.entry.path = new_path.clone();
                            hit.entry.name = new_name.clone();
                            hit.entry.name_lower = new_name.to_ascii_lowercase();
                        }
                    }
                }
                self.notify(format!("Renamed to '{new_name}'"), false);
                if let Some(parent) = new_path.parent() {
                    self.refresh_dir_if_visible(parent, ctx);
                }
            }
            Err(e) => self.notify(format!("Rename failed: {e}"), true),
        }
    }

    pub fn cancel_inline_rename(&mut self, pane: PaneId) {
        self.pane_mut(pane).tab_mut().inline_rename = None;
    }

    pub fn open_properties_selected(&mut self, pane: PaneId) {
        let tab = self.pane(pane).tab();
        if let Some(entry) = tab.primary_selected_entry().cloned() {
            let dir_size = tab.folder_sizes.get(&entry.path).copied();
            self.open_dialog(DialogKind::Properties { entry, dir_size });
        }
    }

    pub fn open_file_async(&mut self, path: PathBuf, ctx: &egui::Context) {
        spawn_open_item(self.worker_tx.clone(), ctx.clone(), path);
    }

    pub fn open_with_async(&mut self, path: PathBuf, ctx: &egui::Context) {
        spawn_open_with_dialog(self.worker_tx.clone(), ctx.clone(), path);
    }

    pub fn open_selected(&mut self, pane: PaneId, ctx: &egui::Context) {
        let maybe_entry = self.pane(pane).tab().primary_selected_entry().cloned();
        let Some(entry) = maybe_entry else {
            return;
        };
        if entry.is_dir() {
            self.navigate_to(pane, entry.path, ctx);
        } else {
            self.open_file_async(entry.path, ctx);
        }
    }

    pub fn set_sort(&mut self, pane: PaneId, key: SortKey) {
        let (new_key, new_order) = {
            let tab = self.pane_mut(pane).tab_mut();
            if tab.sort_key == key {
                tab.sort_order = tab.sort_order.toggle();
            } else {
                tab.sort_key = key;
                tab.sort_order = SortOrder::Asc;
            }
            tab.resort();
            (tab.sort_key, tab.sort_order)
        };
        self.config.sort_key = new_key;
        self.config.sort_order = new_order;
        self.config.save();
    }

    pub fn set_sort_order(&mut self, pane: PaneId, order: SortOrder) {
        let (new_key, new_order) = {
            let tab = self.pane_mut(pane).tab_mut();
            tab.sort_order = order;
            tab.resort();
            (tab.sort_key, tab.sort_order)
        };
        self.config.sort_key = new_key;
        self.config.sort_order = new_order;
        self.config.save();
    }

    pub fn request_folder_size(&mut self, pane: PaneId, dir: PathBuf, ctx: &egui::Context) {
        let cancel = Arc::new(AtomicBool::new(false));
        let tab_id = {
            let tab = self.pane_mut(pane).tab_mut();
            if tab.calculating_sizes.contains(&dir) {
                return;
            }
            tab.calculating_sizes.insert(dir.clone());
            tab.folder_size_cancels
                .insert(dir.clone(), Arc::clone(&cancel));
            tab.id
        };
        spawn_folder_size(
            self.worker_tx.clone(),
            ctx.clone(),
            pane,
            tab_id,
            dir,
            cancel,
        );
    }

    pub fn copy_to_clipboard(&mut self, mode: ClipboardMode) {
        let paths = self.pane(self.active_pane).tab().selected_paths_ordered();
        self.copy_paths_to_clipboard(paths, mode);
    }

    pub fn copy_paths_to_clipboard(&mut self, paths: Vec<PathBuf>, mode: ClipboardMode) {
        if paths.is_empty() {
            return;
        }
        let os_mode = match mode {
            ClipboardMode::Copy => OsClipboardMode::Copy,
            ClipboardMode::Cut => OsClipboardMode::Cut,
        };
        if let Err(e) = set_clipboard_files(&paths, os_mode) {
            self.os_clipboard_has_files = false;
            self.notify(format!("Clipboard error: {e}"), true);
            return;
        }
        self.os_clipboard_has_files = true;
        let count = paths.len();
        self.clipboard = Some(FileClipboard { mode, paths });
        let verb = if mode == ClipboardMode::Copy {
            "Copied"
        } else {
            "Cut"
        };
        self.notify(format!("{verb} {count} item(s)"), false);
    }

    pub fn paste_clipboard(&mut self, dest_dir: PathBuf, ctx: &egui::Context) {
        // Prefer OS CF_HDROP clipboard so files copied from Windows Explorer paste straight here.
        let (mode, paths, from_internal) = if let Some(os) = get_clipboard_files() {
            let m = match os.mode {
                OsClipboardMode::Copy => ClipboardMode::Copy,
                OsClipboardMode::Cut => ClipboardMode::Cut,
            };
            (m, os.paths, false)
        } else if let Some(clip) = self.clipboard.clone() {
            (clip.mode, clip.paths, true)
        } else {
            return;
        };
        if paths.is_empty() {
            return;
        }

        let op = match mode {
            ClipboardMode::Copy => PendingConflictOp::Copy,
            ClipboardMode::Cut => PendingConflictOp::Move,
        };
        let from_os_cut = mode == ClipboardMode::Cut && !from_internal;
        if mode == ClipboardMode::Cut && from_internal {
            self.clipboard = None;
        }

        if paths.iter().any(|p| is_unc_path(p)) || is_unc_path(&dest_dir) {
            self.open_dialog(DialogKind::ConfirmUncTransfer {
                op,
                sources: paths,
                dest_dir,
                from_os_cut,
            });
            return;
        }

        self.continue_transfer_after_unc_confirm(op, paths, dest_dir, from_os_cut, ctx);
    }

    pub fn continue_transfer_after_unc_confirm(
        &mut self,
        op: PendingConflictOp,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        from_os_cut: bool,
        ctx: &egui::Context,
    ) {
        let conflicts = find_conflicts(&sources, &dest_dir);
        if !conflicts.is_empty() {
            self.open_dialog(DialogKind::ResolveConflict {
                op,
                sources,
                dest_dir,
                conflicts,
                from_os_cut,
            });
            return;
        }

        match op {
            PendingConflictOp::Copy => {
                self.execute_copy(sources, dest_dir, ConflictPolicy::AutoRename, ctx)
            }
            PendingConflictOp::Move => {
                self.execute_move_internal(
                    sources,
                    dest_dir,
                    ConflictPolicy::AutoRename,
                    from_os_cut,
                    ctx,
                );
            }
        }
    }

    pub fn execute_copy(
        &mut self,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        policy: ConflictPolicy,
        ctx: &egui::Context,
    ) {
        if sources.is_empty() {
            return;
        }
        let task_id = self.next_task_id;
        self.next_task_id += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        self.active_tasks.push(ActiveTask {
            id: task_id,
            label: format!("Copying {} item(s)", sources.len()),
            progress: None,
            cancel: Arc::clone(&cancel),
        });
        spawn_copy(
            self.worker_tx.clone(),
            ctx.clone(),
            task_id,
            sources,
            dest_dir,
            policy,
            cancel,
        );
    }

    pub fn execute_move(
        &mut self,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        policy: ConflictPolicy,
        ctx: &egui::Context,
    ) {
        self.execute_move_internal(sources, dest_dir, policy, false, ctx);
    }

    pub fn execute_move_internal(
        &mut self,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        policy: ConflictPolicy,
        from_os_cut: bool,
        ctx: &egui::Context,
    ) {
        if sources.is_empty() {
            return;
        }
        let task_id = self.next_task_id;
        self.next_task_id += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        self.active_tasks.push(ActiveTask {
            id: task_id,
            label: format!("Moving {} item(s)", sources.len()),
            progress: None,
            cancel: Arc::clone(&cancel),
        });
        spawn_move(
            self.worker_tx.clone(),
            ctx.clone(),
            task_id,
            sources,
            dest_dir,
            policy,
            cancel,
            from_os_cut,
        );
    }

    pub fn start_copy(&mut self, sources: Vec<PathBuf>, dest_dir: PathBuf, ctx: &egui::Context) {
        let conflicts = find_conflicts(&sources, &dest_dir);
        if !conflicts.is_empty() {
            self.open_dialog(DialogKind::ResolveConflict {
                op: PendingConflictOp::Copy,
                sources,
                dest_dir,
                conflicts,
                from_os_cut: false,
            });
            return;
        }
        self.execute_copy(sources, dest_dir, ConflictPolicy::AutoRename, ctx);
    }

    pub fn start_move(&mut self, sources: Vec<PathBuf>, dest_dir: PathBuf, ctx: &egui::Context) {
        let conflicts = find_conflicts(&sources, &dest_dir);
        if !conflicts.is_empty() {
            self.open_dialog(DialogKind::ResolveConflict {
                op: PendingConflictOp::Move,
                sources,
                dest_dir,
                conflicts,
                from_os_cut: false,
            });
            return;
        }
        self.execute_move(sources, dest_dir, ConflictPolicy::AutoRename, ctx);
    }

    pub fn start_compress_zip(
        &mut self,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        ctx: &egui::Context,
    ) {
        if sources.is_empty() {
            return;
        }
        let base_name = if sources.len() == 1 {
            let stem = sources[0]
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| String::from("Archive"));
            format!("{stem}.zip")
        } else {
            String::from("Archive.zip")
        };
        let dest_zip = unique_dest_path(&dest_dir, &base_name);
        let task_id = self.next_task_id;
        self.next_task_id += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        self.active_tasks.push(ActiveTask {
            id: task_id,
            label: format!(
                "Compressing {}",
                dest_zip
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
            progress: None,
            cancel: Arc::clone(&cancel),
        });
        spawn_compress_zip(
            self.worker_tx.clone(),
            ctx.clone(),
            task_id,
            sources,
            dest_zip,
            cancel,
        );
    }

    pub fn start_extract_zip(&mut self, zip_path: PathBuf, ctx: &egui::Context) {
        let Some(parent) = zip_path.parent().map(|p| p.to_path_buf()) else {
            return;
        };
        let stem = zip_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| String::from("Extracted"));
        let dest_dir = unique_dest_path(&parent, &stem);
        let task_id = self.next_task_id;
        self.next_task_id += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        self.active_tasks.push(ActiveTask {
            id: task_id,
            label: format!("Extracting {stem}.zip"),
            progress: None,
            cancel: Arc::clone(&cancel),
        });
        spawn_extract_zip(
            self.worker_tx.clone(),
            ctx.clone(),
            task_id,
            zip_path,
            dest_dir,
            cancel,
        );
    }

    pub fn undo(&mut self, ctx: &egui::Context) {
        let Some(action) = self.undo_stack.pop_undo() else {
            return;
        };
        match apply_undo(&action) {
            Ok(outcome) => {
                if let Some(rem) = outcome.retry_remaining {
                    self.undo_stack.push_undo_only(rem);
                }
                if let Some(inv) = outcome.inverse {
                    self.undo_stack.push_redo(inv);
                }
                for dir in outcome.affected_dirs {
                    self.refresh_dir_if_visible(&dir, ctx);
                }
                self.notify(outcome.message, outcome.is_warning);
            }
            Err(e) => self.notify(e, true),
        }
    }

    pub fn redo(&mut self, ctx: &egui::Context) {
        let Some(action) = self.undo_stack.pop_redo() else {
            return;
        };
        match apply_undo(&action) {
            Ok(outcome) => {
                if let Some(rem) = outcome.retry_remaining {
                    self.undo_stack.push_redo(rem);
                }
                if let Some(inv) = outcome.inverse {
                    self.undo_stack.push_undo_only(inv);
                }
                for dir in outcome.affected_dirs {
                    self.refresh_dir_if_visible(&dir, ctx);
                }
                self.notify(outcome.message, outcome.is_warning);
            }
            Err(e) => self.notify(e, true),
        }
    }

    pub fn request_trash_dialog(&mut self, paths: Vec<PathBuf>) {
        let valid: Vec<PathBuf> = paths
            .into_iter()
            .filter(|p| !is_drive_root_path(p))
            .collect();
        if valid.is_empty() {
            self.notify("Cannot delete a drive root", true);
            return;
        }
        self.open_dialog(DialogKind::ConfirmTrash { paths: valid });
    }

    pub fn request_permanent_delete_dialog(&mut self, paths: Vec<PathBuf>) {
        let valid: Vec<PathBuf> = paths
            .into_iter()
            .filter(|p| !is_drive_root_path(p))
            .collect();
        if valid.is_empty() {
            self.notify("Cannot delete a drive root", true);
            return;
        }
        self.open_dialog(DialogKind::ConfirmPermanentDelete { paths: valid });
    }

    pub fn start_trash(&mut self, paths: Vec<PathBuf>, ctx: &egui::Context) {
        if paths.is_empty() {
            return;
        }
        let task_id = self.next_task_id;
        self.next_task_id += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        self.active_tasks.push(ActiveTask {
            id: task_id,
            label: format!("Moving {} item(s) to Recycle Bin", paths.len()),
            progress: None,
            cancel: Arc::clone(&cancel),
        });
        spawn_trash(self.worker_tx.clone(), ctx.clone(), task_id, paths, cancel);
    }

    pub fn start_permanent_delete(&mut self, paths: Vec<PathBuf>, ctx: &egui::Context) {
        if paths.is_empty() {
            return;
        }
        let task_id = self.next_task_id;
        self.next_task_id += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        self.active_tasks.push(ActiveTask {
            id: task_id,
            label: format!("Deleting {} item(s) permanently", paths.len()),
            progress: None,
            cancel: Arc::clone(&cancel),
        });
        spawn_delete_permanent(self.worker_tx.clone(), ctx.clone(), task_id, paths, cancel);
    }

    pub fn open_dialog(&mut self, kind: DialogKind) {
        self.dialog = Some(kind);
        self.dialog_focus_pending = true;
    }

    pub fn run_new_folder(&mut self, parent: PathBuf, name: String, ctx: &egui::Context) {
        match create_dir(&parent, &name) {
            Ok(created) => {
                self.undo_stack.push(UndoAction::Created {
                    paths: vec![created],
                });
                self.notify(format!("Created folder '{name}'"), false);
                self.refresh_dir_if_visible(&parent, ctx);
            }
            Err(e) => self.notify(format!("Create folder failed: {e}"), true),
        }
    }

    pub fn run_new_file(&mut self, parent: PathBuf, name: String, ctx: &egui::Context) {
        match create_file(&parent, &name) {
            Ok(created) => {
                self.undo_stack.push(UndoAction::Created {
                    paths: vec![created],
                });
                self.notify(format!("Created file '{name}'"), false);
                self.refresh_dir_if_visible(&parent, ctx);
            }
            Err(e) => self.notify(format!("Create file failed: {e}"), true),
        }
    }

    pub fn search_roots_for_location(&self, loc: &TabLocation) -> (Vec<PathBuf>, String) {
        match loc {
            TabLocation::Dir(dir) => (vec![dir.clone()], loc.title()),
            TabLocation::ThisPc => {
                let drives = if self.drives.is_empty() {
                    rdir_core::list_drives()
                } else {
                    self.drives.clone()
                };
                // Exclude network shares and optical drives from automatic This PC recursive scans.
                let roots = drives
                    .into_iter()
                    .filter(|d| !matches!(d.kind, DriveKind::Network | DriveKind::Optical))
                    .map(|d| d.root)
                    .collect();
                (roots, String::from("This PC"))
            }
            TabLocation::Home => {
                let mut roots: Vec<PathBuf> =
                    self.quick_access.iter().map(|q| q.path.clone()).collect();
                roots.extend(self.config.bookmarks.iter().cloned());
                (roots, String::from("Home"))
            }
        }
    }

    pub fn clear_tab_search(&mut self, pane: PaneId) {
        let tab = self.pane_mut(pane).tab_mut();
        tab.cancel_search();
        tab.filter_text.clear();
        tab.search_hits.clear();
        tab.search_scope_label.clear();
        tab.selected.clear();
        tab.focused_row = None;
        tab.anchor_row = None;
        tab.rebuild_visible();
    }

    pub fn schedule_tab_search(&mut self, pane: PaneId, immediate: bool, ctx: &egui::Context) {
        let query = {
            let tab = self.pane_mut(pane).tab_mut();
            tab.cancel_search();
            tab.filter_text.trim().to_string()
        };
        if query.is_empty() {
            self.clear_tab_search(pane);
            return;
        }

        let scope_label = self
            .search_roots_for_location(&self.pane(pane).tab().location)
            .1;
        let needle = query.to_ascii_lowercase();
        {
            let tab = self.pane_mut(pane).tab_mut();
            tab.search_scope_label = scope_label;
            tab.selected.clear();
            tab.focused_row = None;
            tab.anchor_row = None;
            tab.search_hits.clear();
            if let TabLocation::Dir(_) = &tab.location {
                for entry in &tab.entries {
                    if entry.name_lower.contains(&needle) {
                        let parent_display = entry
                            .path
                            .parent()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        tab.search_hits.push(rdir_core::SearchHit {
                            entry: entry.clone(),
                            parent_display,
                            match_kind: rdir_core::SearchMatchKind::Name,
                        });
                    }
                }
                tab.search_seeded_local = !tab.search_hits.is_empty();
            } else {
                tab.search_seeded_local = false;
            }
            tab.rebuild_visible();
        }

        if immediate {
            self.start_tab_search(pane, ctx);
        } else {
            let tab = self.pane_mut(pane).tab_mut();
            tab.search_pending_at = Some(Instant::now() + Duration::from_millis(120));
            tab.search_searching = true;
            ctx.request_repaint_after(Duration::from_millis(130));
        }
    }

    pub fn start_tab_search(&mut self, pane: PaneId, ctx: &egui::Context) {
        let (loc, query) = {
            let tab = self.pane_mut(pane).tab_mut();
            tab.cancel_search();
            (tab.location.clone(), tab.filter_text.trim().to_string())
        };
        if query.is_empty() {
            self.clear_tab_search(pane);
            return;
        }
        let (roots, scope_label) = self.search_roots_for_location(&loc);
        let cancel = Arc::new(AtomicBool::new(false));
        let (tab_id, seq) = {
            let tab = self.pane_mut(pane).tab_mut();
            tab.search_scope_label = scope_label;
            tab.search_searching = true;
            tab.search_pending_at = None;
            tab.search_seq += 1;
            tab.search_cancel = Some(Arc::clone(&cancel));
            tab.search_seeded_local = !tab.search_hits.is_empty();
            (tab.id, tab.search_seq)
        };
        spawn_search(
            self.worker_tx.clone(),
            ctx.clone(),
            pane,
            tab_id,
            seq,
            roots,
            query,
            self.config.show_hidden,
            cancel,
        );
    }

    pub fn stop_tab_search(&mut self, pane: PaneId) {
        self.pane_mut(pane).tab_mut().cancel_search();
    }

    pub fn open_recursive_search(&mut self) {
        self.focus_filter_bar = true;
    }

    pub fn sync_preview(&mut self, ctx: &egui::Context) {
        if !self.config.show_preview {
            return;
        }
        let selected_path = self
            .pane(self.active_pane)
            .tab()
            .primary_selected_entry()
            .map(|e| e.path.clone());
        if selected_path == self.preview.path {
            return;
        }
        self.preview.path = selected_path.clone();
        self.preview.texture = None;
        self.preview.seq += 1;
        if let Some(path) = selected_path {
            self.preview.loading = true;
            spawn_preview(self.worker_tx.clone(), ctx.clone(), self.preview.seq, path);
        } else {
            self.preview.loading = false;
            self.preview.data = PreviewData::None;
        }
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.worker_rx.try_recv() {
            match ev {
                WorkerEvent::DirLoaded {
                    pane,
                    tab_id,
                    seq,
                    path,
                    entries,
                    elapsed_ms,
                    preserve_selection,
                } => {
                    let mut cached_ok = None;
                    if let Some(tab) = self.pane_mut(pane).tabs.iter_mut().find(|t| t.id == tab_id)
                    {
                        if tab.request_seq != seq {
                            continue;
                        }
                        tab.loading = false;
                        tab.last_load_ms = Some(elapsed_ms);
                        match entries {
                            Ok(list) => {
                                cached_ok = Some((path.clone(), list.clone()));
                                tab.error = None;
                                tab.entries = list;
                                if preserve_selection {
                                    let valid_paths: std::collections::HashSet<&Path> =
                                        tab.entries.iter().map(|e| e.path.as_path()).collect();
                                    tab.selected.retain(|p| valid_paths.contains(p.as_path()));
                                }
                                tab.rebuild_visible();
                            }
                            Err(err) => {
                                tab.entries.clear();
                                tab.visible.clear();
                                tab.error = Some(err);
                            }
                        }
                    }
                    if let Some((dir, list)) = cached_ok {
                        self.cache.insert(dir, list);
                    }
                }
                WorkerEvent::DrivesLoaded(drives) => {
                    self.drives = drives;
                    self.last_drives_refresh = Instant::now();
                }
                WorkerEvent::SubdirsLoaded { parent, subdirs } => {
                    self.nav_tree.loading.remove(&parent);
                    self.nav_tree.children.insert(parent, subdirs);
                }
                WorkerEvent::ThumbnailLoaded { path, result } => {
                    self.thumbnails.in_flight.remove(&path);
                    match result {
                        IconLoadResult::Loaded(t) => {
                            let img = egui::ColorImage::from_rgba_unmultiplied(
                                [t.width, t.height],
                                &t.rgba,
                            );
                            let tex = ctx.load_texture(
                                format!("thumb_{}", path.display()),
                                img,
                                egui::TextureOptions::LINEAR,
                            );
                            self.thumbnails.insert(path, tex);
                        }
                        IconLoadResult::Failed => {
                            self.thumbnails.mark_failed(path);
                        }
                        IconLoadResult::Busy => {}
                    }
                }
                WorkerEvent::ShellIconLoaded {
                    cache_key,
                    large,
                    result,
                } => match result {
                    IconLoadResult::Loaded(t) => {
                        let img =
                            egui::ColorImage::from_rgba_unmultiplied([t.width, t.height], &t.rgba);
                        let tex = ctx.load_texture(
                            format!("shicon_{}_{}", if large { "l" } else { "s" }, cache_key),
                            img,
                            egui::TextureOptions::LINEAR,
                        );
                        self.shell_icons.insert(cache_key, large, tex);
                    }
                    IconLoadResult::Failed => {
                        self.shell_icons.mark_failed(cache_key, large);
                    }
                    IconLoadResult::Busy => {
                        self.shell_icons.in_flight.remove(&(cache_key, large));
                    }
                },
                WorkerEvent::FolderSizeComputed {
                    pane,
                    tab_id,
                    path,
                    size,
                } => {
                    if let Some(tab) = self.pane_mut(pane).tabs.iter_mut().find(|t| t.id == tab_id)
                    {
                        tab.calculating_sizes.remove(&path);
                        tab.folder_size_cancels.remove(&path);
                        if let Some(s) = size {
                            tab.folder_sizes.insert(path.clone(), s);
                        }
                    }
                    if let Some(DialogKind::Properties { entry, dir_size }) = &mut self.dialog {
                        if entry.path == path {
                            *dir_size = size;
                        }
                    }
                }
                WorkerEvent::PreviewLoaded { seq, path, data } => {
                    if seq != self.preview.seq {
                        continue;
                    }
                    self.preview.loading = false;
                    if let PreviewData::Image {
                        width,
                        height,
                        ref rgba,
                        ..
                    } = data
                    {
                        let img = egui::ColorImage::from_rgba_unmultiplied([width, height], rgba);
                        let tex = ctx.load_texture(
                            "rdir_preview_image",
                            img,
                            egui::TextureOptions::LINEAR,
                        );
                        self.preview.texture = Some((path, tex));
                    } else {
                        self.preview.texture = None;
                    }
                    self.preview.data = data;
                }
                WorkerEvent::SearchBatch {
                    pane,
                    tab_id,
                    seq,
                    hits,
                } => {
                    if let Some(tab) = self.pane_mut(pane).tabs.iter_mut().find(|t| t.id == tab_id)
                    {
                        if seq == tab.search_seq {
                            if tab.search_seeded_local {
                                tab.search_hits.clear();
                                tab.search_seeded_local = false;
                            }
                            tab.search_hits.extend(hits);
                        }
                    }
                }
                WorkerEvent::SearchFinished {
                    pane,
                    tab_id,
                    seq,
                    cancelled,
                } => {
                    if let Some(tab) = self.pane_mut(pane).tabs.iter_mut().find(|t| t.id == tab_id)
                    {
                        if seq == tab.search_seq {
                            tab.search_searching = false;
                            tab.search_cancel = None;
                            if !cancelled && tab.search_seeded_local {
                                tab.search_hits.clear();
                                tab.search_seeded_local = false;
                            }
                        }
                    }
                }
                WorkerEvent::OpProgress { task_id, progress } => {
                    if let Some(task) = self.active_tasks.iter_mut().find(|t| t.id == task_id) {
                        task.progress = Some(progress);
                    }
                }
                WorkerEvent::OpFinished {
                    task_id,
                    label,
                    result,
                    refresh_dirs,
                    undo_action,
                    clear_os_clipboard,
                } => {
                    self.active_tasks.retain(|t| t.id != task_id);
                    if clear_os_clipboard {
                        let _ = clear_clipboard_files();
                        self.os_clipboard_has_files = false;
                    }
                    if let Some(act) = undo_action {
                        self.undo_stack.push(act);
                    }
                    for dir in &refresh_dirs {
                        self.refresh_dir_if_visible(dir, ctx);
                    }
                    spawn_list_drives(self.worker_tx.clone(), ctx.clone());
                    if result.cancelled {
                        self.notify(format!("{label} cancelled"), false);
                    } else if result.errors.len() > 1 {
                        self.open_dialog(DialogKind::OpErrorReport {
                            label,
                            errors: result.errors,
                        });
                    } else if let Some(first_err) = result.errors.into_iter().next() {
                        self.notify(first_err, true);
                    } else {
                        self.notify(format!("{label} done"), false);
                    }
                }
                WorkerEvent::OpenError { message } => {
                    self.notify(message, true);
                }
            }
        }

        while let Ok(changed_dir) = self.watch_rx.try_recv() {
            let now = Instant::now();
            let first = *self.pending_watch_first.get_or_insert(now);
            let max_due = first + Duration::from_millis(1_000);
            let next_due = (now + Duration::from_millis(260)).min(max_due);
            self.pending_watch_refresh = Some((changed_dir, next_due));
        }
        if let Some((dir, when)) = self.pending_watch_refresh.clone() {
            if Instant::now() >= when {
                self.pending_watch_refresh = None;
                self.pending_watch_first = None;
                self.refresh_dir_if_visible(&dir, ctx);
            } else {
                ctx.request_repaint_after(Duration::from_millis(80));
            }
        }

        let now = Instant::now();
        for pane in [PaneId::Left, PaneId::Right] {
            if let Some(when) = self.pane(pane).tab().search_pending_at {
                if now >= when {
                    self.start_tab_search(pane, ctx);
                } else {
                    ctx.request_repaint_after(Duration::from_millis(35));
                }
            }
        }

        if let Some(toast) = &self.toast {
            if Instant::now() >= toast.expires_at {
                self.toast = None;
            }
        }

        if self.last_clipboard_poll.elapsed() >= Duration::from_millis(350) {
            self.last_clipboard_poll = Instant::now();
            self.os_clipboard_has_files = has_clipboard_files();
        }

        if self.last_drives_refresh.elapsed() >= Duration::from_secs(60) {
            self.last_drives_refresh = Instant::now();
            spawn_list_drives(self.worker_tx.clone(), ctx.clone());
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        // Ignore OS drops while a modal dialog/palette is open so we never overwrite a confirmation.
        if self.dialog.is_some() || self.command_palette_open {
            return;
        }
        let target_pane = if self.config.dual_pane {
            let pos = ctx.input(|i| i.pointer.hover_pos());
            let vp = ctx.viewport_rect();
            let sidebar_w = self.config.sidebar_width.clamp(170.0, 360.0);
            let ratio = self.config.dual_split_ratio.clamp(0.25, 0.75);
            let split_x = sidebar_w + (vp.width() - sidebar_w) * ratio;
            if pos.is_some_and(|p| p.x >= split_x) {
                PaneId::Right
            } else {
                PaneId::Left
            }
        } else {
            self.active_pane
        };
        let target_tab = self.pane(target_pane).tab();
        if target_tab.is_search_active() {
            return;
        }
        let Some(dest) = target_tab.current_dir().map(|d| d.to_path_buf()) else {
            return;
        };
        let sources: Vec<PathBuf> = dropped
            .into_iter()
            .map(|f| f.path().to_path_buf())
            .filter(|p| !p.as_os_str().is_empty())
            .collect();
        if let Some((recent_srcs, when)) = self.recent_outbound_drag.clone() {
            if when.elapsed() > Duration::from_millis(600) {
                self.recent_outbound_drag = None;
            } else if sources == recent_srcs
                && sources.iter().all(|s| s.parent() == Some(dest.as_path()))
            {
                self.recent_outbound_drag = None;
                return;
            }
        }
        if !sources.is_empty() {
            if sources.iter().any(|p| is_unc_path(p)) || is_unc_path(&dest) {
                self.open_dialog(DialogKind::ConfirmUncTransfer {
                    op: PendingConflictOp::Copy,
                    sources,
                    dest_dir: dest,
                    from_os_cut: false,
                });
            } else {
                self.start_copy(sources, dest, ctx);
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input();

        let (
            ctrl_l,
            ctrl_f,
            ctrl_shift_f,
            ctrl_k,
            ctrl_t,
            ctrl_w,
            ctrl_tab,
            ctrl_h,
            ctrl_d,
            ctrl_shift_n,
            ctrl_a,
            ctrl_c,
            ctrl_x,
            ctrl_v,
            alt_p,
            alt_enter,
            alt_left,
            alt_right,
            f2,
            f3,
            f5,
            enter,
            backspace,
            delete,
            shift_delete,
            esc,
            up,
            down,
            home,
            end,
            page_up,
            page_down,
        ) = ctx.input(|i| {
            let m = i.modifiers;
            let ctrl = m.command || m.ctrl;
            (
                ctrl && i.key_pressed(egui::Key::L),
                ctrl && !m.shift && i.key_pressed(egui::Key::F),
                ctrl && m.shift && i.key_pressed(egui::Key::F),
                ctrl && i.key_pressed(egui::Key::K),
                ctrl && i.key_pressed(egui::Key::T),
                ctrl && i.key_pressed(egui::Key::W),
                ctrl && i.key_pressed(egui::Key::Tab),
                ctrl && i.key_pressed(egui::Key::H),
                ctrl && i.key_pressed(egui::Key::D),
                ctrl && m.shift && i.key_pressed(egui::Key::N),
                ctrl && i.key_pressed(egui::Key::A),
                ctrl && i.key_pressed(egui::Key::C),
                ctrl && i.key_pressed(egui::Key::X),
                ctrl && i.key_pressed(egui::Key::V),
                m.alt && i.key_pressed(egui::Key::P),
                m.alt && i.key_pressed(egui::Key::Enter),
                m.alt && i.key_pressed(egui::Key::ArrowLeft),
                m.alt && i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::F2),
                i.key_pressed(egui::Key::F3),
                i.key_pressed(egui::Key::F5),
                !m.alt && i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Backspace),
                !m.shift && i.key_pressed(egui::Key::Delete),
                m.shift && i.key_pressed(egui::Key::Delete),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Home),
                i.key_pressed(egui::Key::End),
                i.key_pressed(egui::Key::PageUp),
                i.key_pressed(egui::Key::PageDown),
            )
        });

        let pane = self.active_pane;

        // Hardware mouse side buttons (Back / Forward)
        let (mouse_back, mouse_fwd) = ctx.input(|i| {
            (
                i.pointer.button_clicked(egui::PointerButton::Extra1),
                i.pointer.button_clicked(egui::PointerButton::Extra2),
            )
        });
        if mouse_back {
            self.go_back(pane, ctx);
            return;
        }
        if mouse_fwd {
            self.go_forward(pane, ctx);
            return;
        }

        // Ctrl+Shift+T (reopen closed tab) & Ctrl+1..9 (jump to tab)
        let (ctrl_shift_t, tab_num, ctrl_z, ctrl_y, space, shift_held, ctrl_held, typed_text) = ctx
            .input(|i| {
                let m = i.modifiers;
                let ctrl = m.command || m.ctrl;
                let mut num = None;
                if ctrl && !m.shift && !m.alt {
                    let keys = [
                        egui::Key::Num1,
                        egui::Key::Num2,
                        egui::Key::Num3,
                        egui::Key::Num4,
                        egui::Key::Num5,
                        egui::Key::Num6,
                        egui::Key::Num7,
                        egui::Key::Num8,
                        egui::Key::Num9,
                    ];
                    for (idx, k) in keys.iter().enumerate() {
                        if i.key_pressed(*k) {
                            num = Some(idx);
                            break;
                        }
                    }
                }
                let mut text = String::new();
                if !ctrl && !m.alt {
                    for ev in &i.events {
                        if let egui::Event::Text(t) = ev {
                            text.push_str(t);
                        }
                    }
                }
                (
                    ctrl && m.shift && i.key_pressed(egui::Key::T),
                    num,
                    ctrl && !m.shift && i.key_pressed(egui::Key::Z),
                    (ctrl && i.key_pressed(egui::Key::Y))
                        || (ctrl && m.shift && i.key_pressed(egui::Key::Z)),
                    i.key_pressed(egui::Key::Space),
                    m.shift,
                    ctrl,
                    text,
                )
            });

        if esc {
            if self.dialog.is_some() {
                self.dialog = None;
                return;
            }
            if self.command_palette_open {
                self.command_palette_open = false;
                return;
            }
            let tab = self.pane_mut(pane).tab_mut();
            if tab.inline_rename.is_some() {
                tab.inline_rename = None;
                return;
            }
            if tab.edit_path_mode {
                tab.edit_path_mode = false;
                return;
            }
            if !tab.filter_text.is_empty() {
                self.clear_tab_search(pane);
                return;
            }
        }

        // Block ALL background shortcuts while a modal dialog or command palette is open!
        if self.dialog.is_some() || self.command_palette_open {
            return;
        }

        if ctrl_k {
            self.command_palette_open = !self.command_palette_open;
            self.command_palette_query.clear();
            self.command_palette_selected = 0;
            self.command_palette_focus = self.command_palette_open;
            return;
        }
        if ctrl_l {
            let loc = self.pane(pane).tab().location.clone();
            let tab = self.pane_mut(pane).tab_mut();
            tab.edit_path_mode = true;
            tab.path_input = loc.display_path();
            self.focus_path_bar = true;
            return;
        }
        if ctrl_shift_f {
            self.open_recursive_search();
            return;
        }
        if ctrl_f {
            self.focus_filter_bar = true;
            return;
        }
        if f3 {
            self.toggle_dual_pane(ctx);
            return;
        }
        if f5 {
            self.refresh_pane(pane, ctx);
            return;
        }
        if alt_p {
            self.toggle_preview(ctx);
            return;
        }
        if alt_left {
            self.go_back(pane, ctx);
            return;
        }
        if alt_right {
            self.go_forward(pane, ctx);
            return;
        }
        if ctrl_shift_t {
            self.reopen_closed_tab(ctx);
            return;
        }
        if let Some(num) = tab_num {
            let count = self.pane(pane).tabs.len();
            let target = if num == 8 {
                count.saturating_sub(1)
            } else {
                num
            };
            if target < count {
                self.switch_tab(pane, target, ctx);
            }
            return;
        }
        if ctrl_t {
            self.new_tab(pane, ctx);
            return;
        }
        if ctrl_w {
            let idx = self.pane(pane).active_tab;
            self.close_tab(pane, idx, ctx);
            return;
        }
        if ctrl_tab {
            self.cycle_tab(pane, ctx);
            return;
        }
        if ctrl_h {
            self.toggle_hidden(ctx);
            return;
        }
        if ctrl_d {
            if let Some(dir) = self.active_dir() {
                self.toggle_bookmark(dir);
            }
            return;
        }
        if ctrl_shift_n {
            if let Some(parent) = self.active_dir() {
                self.open_dialog(DialogKind::NewFolder {
                    parent,
                    name: String::from("New Folder"),
                });
            }
            return;
        }

        if typing {
            return;
        }

        if ctrl_z {
            self.undo(ctx);
            return;
        }
        if ctrl_y {
            self.redo(ctx);
            return;
        }
        if alt_enter {
            self.open_properties_selected(pane);
            return;
        }
        if f2 {
            self.start_inline_rename(pane);
            return;
        }
        if ctrl_a {
            self.select_all(pane);
            return;
        }
        if ctrl_c {
            self.copy_to_clipboard(ClipboardMode::Copy);
            return;
        }
        if ctrl_x {
            self.copy_to_clipboard(ClipboardMode::Cut);
            return;
        }
        if ctrl_v {
            if let Some(dest) = self.active_dir() {
                self.paste_clipboard(dest, ctx);
            }
            return;
        }
        if shift_delete {
            let paths = self.pane(pane).tab().selected_paths_ordered();
            if !paths.is_empty() {
                self.request_permanent_delete_dialog(paths);
            }
            return;
        }
        if delete {
            let paths = self.pane(pane).tab().selected_paths_ordered();
            if !paths.is_empty() {
                self.request_trash_dialog(paths);
            }
            return;
        }
        if enter {
            self.open_selected(pane, ctx);
            return;
        }
        if backspace {
            self.go_up(pane, ctx);
            return;
        }

        if space && !typing {
            let tab = self.pane_mut(pane).tab_mut();
            if let Some(row) = tab.focused_row {
                if let Some(path) = tab.active_entry_at(row).map(|e| e.path.clone()) {
                    if !tab.selected.remove(&path) {
                        tab.selected.insert(path);
                    }
                    tab.anchor_row = Some(row);
                }
            }
            return;
        }

        let delta: Option<isize> = if up {
            Some(-1)
        } else if down {
            Some(1)
        } else if page_up {
            Some(-12)
        } else if page_down {
            Some(12)
        } else {
            None
        };

        if let Some(step) = delta {
            let tab = self.pane_mut(pane).tab_mut();
            let count = tab.active_item_count();
            if count > 0 {
                let next = match tab.focused_row {
                    Some(cur) => (cur as isize + step).clamp(0, (count - 1) as isize) as usize,
                    None => 0,
                };
                tab.focused_row = Some(next);
                tab.scroll_to_row = Some(next);
                if shift_held {
                    let anchor = tab.anchor_row.unwrap_or(next);
                    let lo = anchor.min(next);
                    let hi = anchor.max(next);
                    tab.selected.clear();
                    for r in lo..=hi {
                        if let Some(path) = tab.active_entry_at(r).map(|e| e.path.clone()) {
                            tab.selected.insert(path);
                        }
                    }
                    tab.anchor_row = Some(anchor);
                } else if ctrl_held {
                    // Move focus ring without clearing existing multi-selection.
                } else {
                    tab.anchor_row = Some(next);
                    tab.selected.clear();
                    if let Some(path) = tab.active_entry_at(next).map(|e| e.path.clone()) {
                        tab.selected.insert(path);
                    }
                }
            }
        } else if home || end {
            let tab = self.pane_mut(pane).tab_mut();
            let count = tab.active_item_count();
            if count > 0 {
                let next = if home { 0 } else { count - 1 };
                tab.focused_row = Some(next);
                tab.scroll_to_row = Some(next);
                if shift_held {
                    let anchor = tab.anchor_row.unwrap_or(next);
                    let lo = anchor.min(next);
                    let hi = anchor.max(next);
                    tab.selected.clear();
                    for r in lo..=hi {
                        if let Some(path) = tab.active_entry_at(r).map(|e| e.path.clone()) {
                            tab.selected.insert(path);
                        }
                    }
                    tab.anchor_row = Some(anchor);
                } else {
                    tab.anchor_row = Some(next);
                    tab.selected.clear();
                    if let Some(path) = tab.active_entry_at(next).map(|e| e.path.clone()) {
                        tab.selected.insert(path);
                    }
                }
            }
        } else if !typed_text.is_empty() {
            // Type-ahead quick jump (like Windows File Explorer)
            let cleaned: String = typed_text
                .chars()
                .filter(|c| !c.is_control())
                .flat_map(|c| c.to_lowercase())
                .collect();
            if !cleaned.is_empty() {
                let now = Instant::now();
                let buf = match &mut self.type_ahead {
                    Some(ta) if now.duration_since(ta.last_typed) < Duration::from_millis(750) => {
                        ta.buffer.push_str(&cleaned);
                        ta.last_typed = now;
                        ta.buffer.clone()
                    }
                    _ => {
                        self.type_ahead = Some(TypeAheadState {
                            buffer: cleaned.clone(),
                            last_typed: now,
                        });
                        cleaned
                    }
                };
                let tab = self.pane_mut(pane).tab_mut();
                let count = tab.active_item_count();
                if count > 0 {
                    let start = if buf.chars().count() == 1 {
                        tab.focused_row.map(|r| (r + 1) % count).unwrap_or(0)
                    } else {
                        0
                    };
                    let mut found = None;
                    for offset in 0..count {
                        let row = (start + offset) % count;
                        if let Some(entry) = tab.active_entry_at(row) {
                            if entry.name_lower.starts_with(&buf) {
                                found = Some((row, entry.path.clone()));
                                break;
                            }
                        }
                    }
                    if let Some((row, path)) = found {
                        tab.focused_row = Some(row);
                        tab.anchor_row = Some(row);
                        tab.scroll_to_row = Some(row);
                        tab.selected.clear();
                        tab.selected.insert(path);
                    }
                }
            }
        }
    }

    pub fn open_terminal_active(&mut self) {
        if let Some(dir) = self.active_dir() {
            if let Err(e) = open_terminal_in(&dir) {
                self.notify(format!("Cannot open terminal: {e}"), true);
            }
        }
    }

    pub fn palette_actions(&self) -> Vec<(&'static str, &'static str, &'static str)> {
        vec![
            ("go_home", "Go to Home", ""),
            ("go_this_pc", "Go to This PC", ""),
            ("new_folder", "New Folder", "Ctrl+Shift+N"),
            ("new_file", "New Text Document", ""),
            ("view_details", "View: Details", ""),
            ("view_compact", "View: Compact", ""),
            ("view_medium", "View: Medium Icons", ""),
            ("view_large", "View: Large Icons", ""),
            ("view_xlarge", "View: Extra Large Icons", ""),
            (
                "search",
                "Recursive Search in Current Folder",
                "Ctrl+Shift+F",
            ),
            ("filter", "Focus Search / Filter Box", "Ctrl+F"),
            ("undo", "Undo Last Action", "Ctrl+Z"),
            ("redo", "Redo Last Action", "Ctrl+Y"),
            ("compress_zip", "Compress Selected to ZIP", ""),
            ("reopen_tab", "Reopen Closed Tab", "Ctrl+Shift+T"),
            ("dual_pane", "Toggle Dual-Pane Split", "F3"),
            ("preview", "Toggle Preview Pane", "Alt+P"),
            ("hidden", "Toggle Hidden Items", "Ctrl+H"),
            ("theme", "Toggle Dark / Light Theme", ""),
            ("bookmark", "Pin / Unpin Current Folder", "Ctrl+D"),
            ("terminal", "Open Terminal Here", ""),
            ("new_tab", "Open New Tab", "Ctrl+T"),
            ("refresh", "Refresh Active Folder", "F5"),
            ("calc_size", "Calculate Selected Folder Size", ""),
            ("about", "About RDir", ""),
        ]
    }

    pub fn run_palette_action(&mut self, action_id: &str, ctx: &egui::Context) {
        self.command_palette_open = false;
        match action_id {
            "go_home" => self.navigate_to_location(self.active_pane, TabLocation::Home, ctx),
            "go_this_pc" => self.navigate_to_location(self.active_pane, TabLocation::ThisPc, ctx),
            "new_folder" => {
                if let Some(parent) = self.active_dir() {
                    self.open_dialog(DialogKind::NewFolder {
                        parent,
                        name: String::from("New Folder"),
                    });
                }
            }
            "new_file" => {
                if let Some(parent) = self.active_dir() {
                    self.open_dialog(DialogKind::NewFile {
                        parent,
                        name: String::from("New Text Document.txt"),
                    });
                }
            }
            "view_details" => self.set_view_mode(ViewMode::Details),
            "view_compact" => self.set_view_mode(ViewMode::Compact),
            "view_medium" => self.set_view_mode(ViewMode::MediumIcons),
            "view_large" => self.set_view_mode(ViewMode::LargeIcons),
            "view_xlarge" => self.set_view_mode(ViewMode::ExtraLargeIcons),
            "search" => self.open_recursive_search(),
            "filter" => self.focus_filter_bar = true,
            "undo" => self.undo(ctx),
            "redo" => self.redo(ctx),
            "compress_zip" => {
                let sources = self.pane(self.active_pane).tab().selected_paths_ordered();
                if let Some(dest) = self.active_dir() {
                    self.start_compress_zip(sources, dest, ctx);
                }
            }
            "reopen_tab" => self.reopen_closed_tab(ctx),
            "dual_pane" => self.toggle_dual_pane(ctx),
            "preview" => self.toggle_preview(ctx),
            "hidden" => self.toggle_hidden(ctx),
            "theme" => self.toggle_theme(ctx),
            "bookmark" => {
                if let Some(dir) = self.active_dir() {
                    self.toggle_bookmark(dir);
                }
            }
            "terminal" => self.open_terminal_active(),
            "new_tab" => self.new_tab(self.active_pane, ctx),
            "refresh" => self.refresh_pane(self.active_pane, ctx),
            "calc_size" => {
                if let Some(entry) = self
                    .pane(self.active_pane)
                    .tab()
                    .primary_selected_entry()
                    .cloned()
                {
                    if entry.kind == EntryKind::Dir {
                        self.request_folder_size(self.active_pane, entry.path, ctx);
                    }
                }
            }
            "about" => self.open_dialog(DialogKind::About),
            _ => {}
        }
    }
}

impl eframe::App for RDirApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));

        // Guard window close while mutating file operations are running.
        if ctx.input(|i| i.viewport().close_requested()) {
            if !self.active_tasks.is_empty() && !self.allow_close_now {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.open_dialog(DialogKind::ConfirmCloseWithTasks);
            } else {
                for pane in [&mut self.left, &mut self.right] {
                    for tab in &mut pane.tabs {
                        tab.cancel_search();
                        tab.cancel_folder_sizes();
                    }
                }
                if let Some(watcher) = &mut self.watcher {
                    watcher.unwatch();
                }
            }
        }

        chrome::handle_window_resize_edges(&ctx, is_maximized);
        self.drain_events(&ctx);
        self.handle_dropped_files(&ctx);
        self.handle_shortcuts(&ctx);
        self.sync_preview(&ctx);

        let palette = Palette::for_mode(self.config.dark_mode);

        // Zone 1: Integrated Windows 11 Title + Tab Bar (38px)
        egui::Panel::top("rdir_title_tab_bar")
            .exact_size(38.0)
            .frame(egui::Frame::new().fill(palette.bg_titlebar))
            .show(ui, |ui| {
                chrome::render_title_tab_bar(self, ui, &ctx, &palette);
            });

        // Zone 2: Navigation Buttons + Address Bar Pill + Search Box (44px)
        egui::Panel::top("rdir_nav_bar")
            .exact_size(44.0)
            .frame(
                egui::Frame::new()
                    .fill(palette.bg_nav_bar)
                    .inner_margin(egui::Margin::symmetric(10, 6)),
            )
            .show(ui, |ui| {
                chrome::render_nav_address_bar(self, ui, &ctx, &palette);
            });

        // Zone 3: Windows 11 Command Bar (42px)
        egui::Panel::top("rdir_command_bar")
            .exact_size(42.0)
            .frame(
                egui::Frame::new()
                    .fill(palette.bg_command_bar)
                    .inner_margin(egui::Margin::symmetric(10, 5))
                    .stroke(egui::Stroke::new(1.0, palette.border_subtle)),
            )
            .show(ui, |ui| {
                chrome::render_command_bar(self, ui, &ctx, &palette);
            });

        // Zone 7: Slim Windows 11 Status Bar (26px)
        egui::Panel::bottom("rdir_status_bar")
            .exact_size(26.0)
            .frame(
                egui::Frame::new()
                    .fill(palette.bg_status_bar)
                    .inner_margin(egui::Margin::symmetric(12, 3))
                    .stroke(egui::Stroke::new(1.0, palette.border_subtle)),
            )
            .show(ui, |ui| {
                chrome::render_status_bar(self, ui, &palette);
            });

        // Zone 4: Windows 11 Left Navigation Tree
        egui::Panel::left("rdir_sidebar")
            .resizable(true)
            .default_size(self.config.sidebar_width)
            .size_range(170.0..=360.0)
            .frame(
                egui::Frame::new()
                    .fill(palette.bg_sidebar)
                    .inner_margin(egui::Margin::symmetric(6, 8))
                    .stroke(egui::Stroke::new(1.0, palette.border_subtle)),
            )
            .show(ui, |ui| {
                sidebar::render_sidebar(self, ui, &ctx, &palette);
            });

        // Zone 6: Optional Right Preview Pane (Alt+P)
        if self.config.show_preview {
            egui::Panel::right("rdir_preview_pane")
                .resizable(true)
                .default_size(310.0)
                .size_range(220.0..=520.0)
                .frame(
                    egui::Frame::new()
                        .fill(palette.bg_sidebar)
                        .inner_margin(egui::Margin::same(12))
                        .stroke(egui::Stroke::new(1.0, palette.border_subtle)),
                )
                .show(ui, |ui| {
                    views::render_preview_pane(self, ui, &ctx, &palette);
                });
        }

        // Zone 5: Central File Surface (Home / This PC / Details / Icon Grid / Dual-Pane)
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(palette.bg_content))
            .show(ui, |ui| {
                views::render_panes(self, ui, &ctx, &palette);
            });

        // Overlays
        views::render_command_palette(self, &ctx, &palette);
        views::render_dialogs(self, &ctx, &palette);
        views::render_progress_toast(self, &ctx, &palette);

        // Crisp 1px outer frame border for the borderless window when unmaximized
        if !is_maximized {
            let rect = ctx.viewport_rect();
            ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("w11_outer_border"),
            ))
            .rect_stroke(
                rect,
                egui::CornerRadius::ZERO,
                egui::Stroke::new(1.0, palette.border),
                egui::StrokeKind::Inside,
            );
        }

        // Hand off to native OLE drag-and-drop when dragging outside RDir windows.
        if self.dragging_paths.is_some() {
            ctx.request_repaint_after(Duration::from_millis(32));
            if rdir_core::is_primary_mouse_down() && rdir_core::is_cursor_outside_own_windows() {
                if let Some(paths) = self.dragging_paths.take() {
                    match rdir_core::start_external_file_drag(&paths) {
                        Ok(outcome) => {
                            self.recent_outbound_drag = Some((paths.clone(), Instant::now()));
                            if matches!(
                                outcome,
                                rdir_core::ExternalDragOutcome::DroppedMove
                                    | rdir_core::ExternalDragOutcome::DroppedOther
                            ) {
                                let mut parents: Vec<PathBuf> = paths
                                    .iter()
                                    .filter_map(|p| p.parent().map(|pp| pp.to_path_buf()))
                                    .collect();
                                parents.sort();
                                parents.dedup();
                                for parent in parents {
                                    self.refresh_dir_if_visible(&parent, &ctx);
                                }
                            }
                        }
                        Err(e) => {
                            self.notify(format!("Drag and drop failed: {e}"), true);
                        }
                    }
                    ctx.request_repaint();
                }
            }
        }

        if let Some((_, when)) = &self.recent_outbound_drag {
            if when.elapsed() > Duration::from_millis(600) {
                self.recent_outbound_drag = None;
            }
        }

        if self.dragging_paths.is_some() && !ctx.input(|i| i.pointer.any_down()) {
            self.dragging_paths = None;
        }

        // Persist window size gently when unmaximized and settled.
        if !is_maximized && self.last_size_save.elapsed() >= Duration::from_secs(2) {
            let sz = ctx.viewport_rect().size();
            if sz.x >= 780.0
                && sz.y >= 440.0
                && ((sz.x - self.config.window_width).abs() > 2.0
                    || (sz.y - self.config.window_height).abs() > 2.0)
            {
                self.config.window_width = sz.x;
                self.config.window_height = sz.y;
                self.config.save();
                self.last_size_save = Instant::now();
            }
        }
    }
}
