use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, unbounded, Receiver, Sender};
use rdir_core::{
    apply_undo, clear_clipboard_files, create_dir, create_file, find_conflicts,
    get_clipboard_files, has_clipboard_files, is_drive_root_path, is_unc_path, open_terminal_in,
    quick_access_dirs, rename_item, set_clipboard_files, set_clipboard_text, trim_working_set,
    unique_dest_path, AppConfig, ConflictPolicy, DirCache, DirWatcher, DriveInfo, DriveKind,
    EntryKind, OsClipboardMode, PreviewData, QuickAccess, SortKey, SortOrder, UndoAction,
    UndoStack, ViewMode,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SetWindowTextW, ShowWindow, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, WM_CLOSE,
};

use crate::d2d::D2dRenderer;
use crate::geom::{CursorKind, Modifiers, Pt, Rect, TextAlign, TextStyle};
use crate::menu::{MenuAction, MenuItem, PopupMenuState};
use crate::state::{
    ActiveTask, ClipboardMode, ClosedTab, DialogKind, FileClipboard, InlineRenameState,
    MarqueeState, NavTreeState, PaneId, PaneState, PendingConflictOp, PreviewState, ShellIconCache,
    TabLocation, TabState, ThumbnailCache, Toast, TypeAheadState,
};
use crate::text_input::{TextInputId, TextInputState, TextKeyOutcome};
use crate::theme::Palette;
use crate::ui_chrome::{
    self, build_more_menu, build_new_menu, build_sort_menu, build_tab_menu, build_view_menu,
    CMDBAR_H, NAVBAR_H, STATUSBAR_H, TITLEBAR_H, TOP_CHROME_H,
};
use crate::ui_sidebar;
use crate::ui_views::{
    build_background_context_menu, build_entry_context_menu, render_command_palette,
    render_dialogs, render_drag_ghost, render_panes, render_preview_pane, render_progress_toast,
};
use crate::win32::apply_dwm_dark_mode;
use crate::worker::{
    spawn_compress_zip, spawn_copy, spawn_delete_permanent, spawn_extract_zip, spawn_folder_size,
    spawn_list_dir, spawn_list_drives, spawn_list_subdirs, spawn_move, spawn_open_item,
    spawn_open_with_dialog, spawn_preview, spawn_search, spawn_shell_icon, spawn_thumbnail,
    spawn_trash, IconLoadResult, ListDirRequest, UiWakeup, WorkerEvent,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollTarget {
    Sidebar,
    Preview,
    Pane(PaneId),
}

#[derive(Debug, Clone)]
pub enum HitTarget {
    // Titlebar & tabs
    WinMinimize,
    WinMaximize,
    WinClose,
    Tab(usize),
    TabClose(usize),
    NewTab,
    // Nav & search
    NavBack,
    NavForward,
    NavUp,
    NavRefresh,
    AddressEditStart,
    Breadcrumb(TabLocation),
    BookmarkToggle(PathBuf),
    SearchClear,
    SearchRun,
    SearchStop(PaneId),
    // Command bar
    CmdNewMenu(Pt),
    CmdCut,
    CmdCopy,
    CmdPaste,
    CmdRename,
    CmdCopyPath,
    CmdTrash,
    CmdSortMenu(Pt),
    CmdViewMenu(Pt),
    CmdMoreMenu(Pt),
    CmdTheme,
    CmdDual,
    CmdPreview,
    CmdPalette,
    // Status bar
    QuickView(ViewMode),
    // Sidebar
    SidebarNav(TabLocation),
    SidebarRemoveBookmark(PathBuf),
    SidebarToggleThisPc,
    SidebarToggleDir(PathBuf),
    SidebarSplitter,
    // Panes & entries
    ActivatePane(PaneId),
    PaneUp(PaneId),
    PaneSync(PaneId),
    DualSplitter,
    PreviewSplitter,
    ColSort(PaneId, SortKey),
    ColSplitter(usize),
    CardNav(PaneId, TabLocation),
    EntryRow(PaneId, usize),
    PaneBackground(PaneId),
    Scrollbar(ScrollTarget, Rect, f32, f32),
    // Inputs
    TextInput(TextInputId, Rect),
    // Preview
    CalcFolderSize(PaneId, PathBuf),
    // Palette
    PaletteRun(&'static str),
    PaletteClose,
    // Dialogs
    ModalBackdrop,
    DialogClose,
    DialogConfirmCreate {
        parent: PathBuf,
        is_dir: bool,
    },
    DialogConfirmTrash(Vec<PathBuf>),
    DialogConfirmPermDelete(Vec<PathBuf>),
    DialogConfirmForceClose,
    DialogConfirmUncNav {
        pane: PaneId,
        path: PathBuf,
        new_tab: bool,
    },
    DialogConfirmUncTransfer {
        op: PendingConflictOp,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        from_os_cut: bool,
    },
    DialogConfirmExtChange {
        pane: PaneId,
        path: PathBuf,
        new_name: String,
    },
    DialogConflict {
        op: PendingConflictOp,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        policy: ConflictPolicy,
        from_os_cut: bool,
    },
    // Progress
    CancelTask(u64),
}

pub struct HitRegion {
    pub rect: Rect,
    pub target: HitTarget,
    pub tooltip: Option<String>,
}

#[derive(Debug, Clone)]
pub enum ActiveDrag {
    None,
    SidebarSplitter,
    DualSplitter,
    PreviewSplitter,
    ColSplitter(usize, f32, f32), // col_idx, start_x, start_w
    Scrollbar {
        target: ScrollTarget,
        track: Rect,
        thumb_h: f32,
        content_h: f32,
        grab_offset: f32,
    },
    TabReorder(usize),
    Marquee(PaneId),
    PendingItemDrag {
        paths: Vec<PathBuf>,
        origin: Pt,
    },
    ItemDrag(Vec<PathBuf>),
    TextInputDrag(TextInputId, Rect),
}

#[derive(Default)]
pub struct FrameLayout {
    pub win_w: f32,
    pub win_h: f32,
    pub titlebar_drag_rect: Rect,
    pub sidebar_rect: Rect,
    pub preview_rect: Rect,
    pub dual_splitter_rect: Rect,
    pub pane_rects: [Rect; 2],
    pub list_rects: [Rect; 2],
    pub list_content_heights: [f32; 2],
    pub sidebar_content_h: f32,
    pub preview_content_h: f32,
    pub row_hit_rects: [Vec<(usize, Rect)>; 2],
    pub tab_bar_left: f32,
    pub tab_width: f32,
    pub tab_count: usize,
    pub focused_input_rect: Option<Rect>,
    pub preview_width: f32,
}

pub struct RDirApp {
    pub hwnd: isize,
    pub wakeup: UiWakeup,
    pub config: AppConfig,
    pub cache: DirCache,
    pub thumbnails: ThumbnailCache,
    pub shell_icons: ShellIconCache,
    pub nav_tree: NavTreeState,
    pub undo_stack: UndoStack,
    pub closed_tabs: Vec<ClosedTab>,
    pub type_ahead: Option<TypeAheadState>,
    pub os_clipboard_has_files: bool,
    last_clipboard_poll: Instant,
    last_size_save: Instant,
    pub left: PaneState,
    pub right: PaneState,
    pub active_pane: PaneId,
    pub quick_access: Vec<QuickAccess>,
    pub drives: Vec<DriveInfo>,
    pub clipboard: Option<FileClipboard>,
    pub dialog: Option<DialogKind>,
    pub preview: PreviewState,
    pub command_palette_open: bool,
    pub command_palette_selected: usize,
    pub palette_scroll_y: f32,
    pub active_tasks: Vec<ActiveTask>,
    pub toast: Option<Toast>,
    pub recent_outbound_drag: Option<(Vec<PathBuf>, Instant)>,
    pub next_tab_id: u64,
    pub next_task_id: u64,
    pub last_drives_refresh: Instant,
    pub pending_watch_refresh: Option<(PathBuf, Instant)>,
    pub pending_watch_first: Option<Instant>,
    pub allow_close_now: bool,

    // Native UI state
    pub layout: FrameLayout,
    pub hits: Vec<HitRegion>,
    pub popup_menu: Option<PopupMenuState>,
    pub focused_input: TextInputId,
    pub address_input: TextInputState,
    pub search_input: TextInputState,
    pub rename_input: TextInputState,
    pub palette_input: TextInputState,
    pub dialog_input: TextInputState,
    pub sidebar_scroll_y: f32,
    pub preview_scroll_y: f32,
    pub mouse_pos: Pt,
    pub mouse_in_window: bool,
    pub mouse_left_down: bool,
    pub active_drag: ActiveDrag,
    pub mods: Modifiers,
    pub is_maximized: bool,
    pub is_minimized: bool,
    pub cursor: CursorKind,
    tooltip_candidate: Option<(String, Pt, Instant)>,
    last_click: Option<(Instant, Pt, usize, PaneId)>,

    pub worker_tx: Sender<WorkerEvent>,
    worker_rx: Receiver<WorkerEvent>,
    watch_rx: Receiver<PathBuf>,
    watcher: Option<DirWatcher>,
    pending_bitmaps: Vec<PendingBitmap>,
}

enum PendingBitmap {
    Thumb {
        path: PathBuf,
        width: usize,
        height: usize,
        rgba: Vec<u8>,
    },
    ShellIcon {
        cache_key: String,
        large: bool,
        width: usize,
        height: usize,
        rgba: Vec<u8>,
    },
    Preview {
        seq: u64,
        path: PathBuf,
        width: usize,
        height: usize,
        rgba: Vec<u8>,
    },
}

impl RDirApp {
    pub fn new(hwnd: isize, initial_arg: Option<PathBuf>) -> Self {
        let wakeup = UiWakeup::new(hwnd);
        let config = AppConfig::load();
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
            hwnd,
            wakeup,
            config,
            cache: DirCache::new(32, 60_000),
            thumbnails: ThumbnailCache::new(64),
            shell_icons: ShellIconCache::new(128),
            nav_tree: NavTreeState::default(),
            undo_stack: UndoStack::default(),
            closed_tabs: Vec::new(),
            type_ahead: None,
            os_clipboard_has_files: has_clipboard_files(),
            last_clipboard_poll: Instant::now(),
            last_size_save: Instant::now(),
            left: PaneState::new(left_tab),
            right: PaneState::new(right_tab),
            active_pane: PaneId::Left,
            quick_access,
            drives: Vec::new(),
            clipboard: None,
            dialog: None,
            preview: PreviewState::default(),
            command_palette_open: false,
            command_palette_selected: 0,
            palette_scroll_y: 0.0,
            active_tasks: Vec::new(),
            toast: None,
            recent_outbound_drag: None,
            next_tab_id: 3,
            next_task_id: 1,
            last_drives_refresh: Instant::now(),
            pending_watch_refresh: None,
            pending_watch_first: None,
            allow_close_now: false,
            layout: FrameLayout {
                preview_width: 310.0,
                ..Default::default()
            },
            hits: Vec::with_capacity(256),
            popup_menu: None,
            focused_input: TextInputId::None,
            address_input: TextInputState::default(),
            search_input: TextInputState::default(),
            rename_input: TextInputState::default(),
            palette_input: TextInputState::default(),
            dialog_input: TextInputState::default(),
            sidebar_scroll_y: 0.0,
            preview_scroll_y: 0.0,
            mouse_pos: Pt::ZERO,
            mouse_in_window: false,
            mouse_left_down: false,
            active_drag: ActiveDrag::None,
            mods: Modifiers::default(),
            is_maximized: false,
            is_minimized: false,
            cursor: CursorKind::Default,
            tooltip_candidate: None,
            last_click: None,
            worker_tx,
            worker_rx,
            watch_rx,
            watcher,
            pending_bitmaps: Vec::new(),
        };

        if let Some(unc) = startup_unc_dialog {
            app.dialog = Some(DialogKind::ConfirmUncNavigation {
                pane: PaneId::Left,
                path: unc,
                new_tab: false,
            });
        }

        spawn_list_drives(app.worker_tx.clone(), app.wakeup.clone());
        let left_loc = app.left.tab().location.clone();
        app.load_location(PaneId::Left, left_loc, false, false, false);
        if app.config.dual_pane {
            let right_loc = app.right.tab().location.clone();
            app.load_location(PaneId::Right, right_loc, false, false, false);
        }
        app.sync_window_title();
        app
    }

    pub fn invalidate(&self) {
        if self.hwnd != 0 {
            unsafe {
                let _ = InvalidateRect(Some(HWND(self.hwnd as *mut _)), None, false);
            }
        }
    }

    pub fn needs_animation_timer(&self) -> bool {
        self.focused_input != TextInputId::None
            || self.toast.is_some()
            || !self.active_tasks.is_empty()
            || self.pending_watch_refresh.is_some()
            || self.pane(PaneId::Left).tab().search_pending_at.is_some()
            || self.pane(PaneId::Right).tab().search_pending_at.is_some()
            || matches!(self.active_drag, ActiveDrag::ItemDrag(_))
            || self.tooltip_candidate.is_some()
    }

    pub fn is_hovered(&self, rect: Rect) -> bool {
        if self.popup_menu.is_some() || self.dialog.is_some() {
            return false;
        }
        self.mouse_in_window && rect.contains(self.mouse_pos)
    }

    pub fn push_hit(&mut self, rect: Rect, target: HitTarget, tooltip: Option<&str>) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        self.hits.push(HitRegion {
            rect,
            target,
            tooltip: tooltip.map(|s| s.to_string()),
        });
    }

    fn hit_test_top(&self, pt: Pt) -> Option<&HitRegion> {
        self.hits.iter().rev().find(|h| h.rect.contains(pt))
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
        self.invalidate();
    }

    pub fn sync_window_title(&self) {
        let title = format!("{} - RDir", self.pane(self.active_pane).tab().title());
        let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let _ = SetWindowTextW(
                HWND(self.hwnd as *mut _),
                windows::core::PCWSTR(wide.as_ptr()),
            );
        }
    }

    fn sync_search_input_from_active_tab(&mut self) {
        let txt = self.pane(self.active_pane).tab().filter_text.clone();
        if self.search_input.text != txt {
            self.search_input.set_text(txt);
        }
    }

    pub fn on_minimize(&mut self) {
        self.is_minimized = true;
        self.thumbnails.clear();
        trim_working_set();
    }

    pub fn on_restore_or_size(&mut self, is_maximized: bool, is_minimized: bool) {
        self.is_maximized = is_maximized;
        self.is_minimized = is_minimized;
        if !is_maximized
            && !is_minimized
            && self.last_size_save.elapsed() >= Duration::from_secs(2)
            && self.layout.win_w >= 780.0
            && self.layout.win_h >= 440.0
        {
            self.config.window_width = self.layout.win_w;
            self.config.window_height = self.layout.win_h;
            self.config.save();
            self.last_size_save = Instant::now();
        }
    }

    pub fn on_close_requested(&mut self) -> bool {
        if !self.active_tasks.is_empty() && !self.allow_close_now {
            self.open_dialog(DialogKind::ConfirmCloseWithTasks);
            self.invalidate();
            return false;
        }
        if !self.is_maximized
            && !self.is_minimized
            && self.layout.win_w >= 780.0
            && self.layout.win_h >= 440.0
        {
            self.config.window_width = self.layout.win_w;
            self.config.window_height = self.layout.win_h;
            self.config.save();
        }
        for pane in [&mut self.left, &mut self.right] {
            for tab in &mut pane.tabs {
                tab.cancel_search();
                tab.cancel_folder_sizes();
            }
        }
        if let Some(watcher) = &mut self.watcher {
            watcher.unwatch();
        }
        true
    }

    pub fn render(&mut self, d2d: &mut D2dRenderer, win_w: f32, win_h: f32) {
        self.layout.win_w = win_w;
        self.layout.win_h = win_h;
        self.layout.focused_input_rect = None;
        self.hits.clear();

        // Flush decoded bitmaps from worker threads into Direct2D on the UI thread.
        for pb in self.pending_bitmaps.drain(..) {
            match pb {
                PendingBitmap::Thumb {
                    path,
                    width,
                    height,
                    rgba,
                } => {
                    if let Some(bmp) = d2d.upload_rgba_bitmap(width, height, &rgba) {
                        self.thumbnails.insert(path, bmp);
                    } else {
                        self.thumbnails.mark_failed(path);
                    }
                }
                PendingBitmap::ShellIcon {
                    cache_key,
                    large,
                    width,
                    height,
                    rgba,
                } => {
                    if let Some(bmp) = d2d.upload_rgba_bitmap(width, height, &rgba) {
                        self.shell_icons.insert(cache_key, large, bmp);
                    } else {
                        self.shell_icons.mark_failed(cache_key, large);
                    }
                }
                PendingBitmap::Preview {
                    seq,
                    path,
                    width,
                    height,
                    rgba,
                } => {
                    if seq == self.preview.seq {
                        self.preview.bitmap = d2d
                            .upload_rgba_bitmap(width, height, &rgba)
                            .map(|b| (path, b));
                    }
                }
            }
        }

        let p = Palette::for_mode(self.config.dark_mode);
        let title_r = Rect::from_min_size(0.0, 0.0, win_w, TITLEBAR_H);
        let nav_r = Rect::from_min_size(0.0, TITLEBAR_H, win_w, NAVBAR_H);
        let cmd_r = Rect::from_min_size(0.0, TITLEBAR_H + NAVBAR_H, win_w, CMDBAR_H);
        let status_r = Rect::from_min_size(
            0.0,
            (win_h - STATUSBAR_H).max(TOP_CHROME_H),
            win_w,
            STATUSBAR_H,
        );

        let body_t = TOP_CHROME_H;
        let body_b = status_r.t;
        let body_h = (body_b - body_t).max(0.0);

        let sidebar_w = self
            .config
            .sidebar_width
            .clamp(170.0, 360.0)
            .min((win_w * 0.45).max(170.0));
        let sidebar_r = Rect::from_min_size(0.0, body_t, sidebar_w, body_h);
        let sb_split_r = Rect::from_min_size(sidebar_w - 2.0, body_t, 5.0, body_h);

        let preview_w = if self.config.show_preview {
            self.layout
                .preview_width
                .clamp(220.0, 520.0)
                .min((win_w * 0.42).max(220.0))
        } else {
            0.0
        };
        let preview_r = Rect::from_min_size(
            (win_w - preview_w).max(sidebar_w + 180.0),
            body_t,
            preview_w,
            body_h,
        );
        let center_r = Rect::from_min_max(
            sidebar_r.r,
            body_t,
            if self.config.show_preview {
                preview_r.l
            } else {
                win_w
            },
            body_b,
        );

        ui_chrome::render_title_tab_bar(self, d2d, title_r, &p);
        ui_chrome::render_nav_address_bar(self, d2d, nav_r, &p);
        ui_chrome::render_command_bar(self, d2d, cmd_r, &p);
        ui_chrome::render_status_bar(self, d2d, status_r, &p);

        ui_sidebar::render_sidebar(self, d2d, sidebar_r, &p);
        self.push_hit(sb_split_r, HitTarget::SidebarSplitter, None);

        render_panes(self, d2d, center_r, &p);

        if self.config.show_preview && preview_r.width() > 80.0 {
            let pv_split_r = Rect::from_min_size(preview_r.l - 2.0, body_t, 5.0, body_h);
            render_preview_pane(self, d2d, preview_r, &p);
            self.push_hit(pv_split_r, HitTarget::PreviewSplitter, None);
        } else {
            self.layout.preview_rect = Rect::ZERO;
        }

        render_drag_ghost(self, d2d, &p);
        render_command_palette(self, d2d, win_w, win_h, &p);
        render_dialogs(self, d2d, win_w, win_h, &p);
        render_progress_toast(self, d2d, win_w, win_h, &p);

        if let Some(menu) = &self.popup_menu {
            menu.render(d2d, win_w, win_h, &p);
        }

        // Hover tooltip after 450ms
        if self.popup_menu.is_none() && self.dialog.is_none() {
            if let Some((ref tip, pt, since)) = self.tooltip_candidate {
                if since.elapsed() >= Duration::from_millis(450) {
                    let tw =
                        (d2d.measure_single_line_width(tip, TextStyle::Small) + 14.0).min(340.0);
                    let th = 22.0;
                    let tx = pt.x.min((win_w - tw - 6.0).max(6.0));
                    let ty = (pt.y + 18.0).min((win_h - th - 6.0).max(6.0));
                    let tr = Rect::from_min_size(tx, ty, tw, th);
                    d2d.fill_rounded_rect(tr, 4.0, p.bg_menu);
                    d2d.stroke_rounded_rect(tr, 4.0, p.border, 1.0);
                    d2d.draw_text(
                        tr.shrink2(6.0, 0.0),
                        tip,
                        TextStyle::Small,
                        TextAlign::Center,
                        p.text_primary,
                    );
                }
            }
        }

        // Crisp 1px outer frame border when unmaximized
        if !self.is_maximized {
            d2d.stroke_rect(Rect::from_min_size(0.0, 0.0, win_w, win_h), p.border, 1.0);
        }
    }

    pub fn drain_events(&mut self) {
        self.wakeup.clear_pending();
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
                                    let valid_paths: HashSet<&Path> =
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
                            self.pending_bitmaps.push(PendingBitmap::Thumb {
                                path,
                                width: t.width,
                                height: t.height,
                                rgba: t.rgba,
                            });
                        }
                        IconLoadResult::Failed => self.thumbnails.mark_failed(path),
                        IconLoadResult::Busy => {}
                    }
                }
                WorkerEvent::ShellIconLoaded {
                    cache_key,
                    large,
                    result,
                } => match result {
                    IconLoadResult::Loaded(t) => {
                        self.pending_bitmaps.push(PendingBitmap::ShellIcon {
                            cache_key,
                            large,
                            width: t.width,
                            height: t.height,
                            rgba: t.rgba,
                        });
                    }
                    IconLoadResult::Failed => self.shell_icons.mark_failed(cache_key, large),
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
                        self.pending_bitmaps.push(PendingBitmap::Preview {
                            seq,
                            path,
                            width,
                            height,
                            rgba: rgba.clone(),
                        });
                    } else {
                        self.preview.bitmap = None;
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
                        self.refresh_dir_if_visible(dir);
                    }
                    spawn_list_drives(self.worker_tx.clone(), self.wakeup.clone());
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
                WorkerEvent::OpenError { message } => self.notify(message, true),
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
                self.refresh_dir_if_visible(&dir);
            }
        }

        let now = Instant::now();
        for pane in [PaneId::Left, PaneId::Right] {
            if let Some(when) = self.pane(pane).tab().search_pending_at {
                if now >= when {
                    self.start_tab_search(pane);
                }
            }
        }

        if let Some(toast) = &self.toast {
            if now >= toast.expires_at {
                self.toast = None;
            }
        }

        if let Some((_, when)) = &self.recent_outbound_drag {
            if when.elapsed() > Duration::from_millis(600) {
                self.recent_outbound_drag = None;
            }
        }

        if self.config.show_preview {
            self.sync_preview();
        }
    }

    pub fn on_periodic_timer(&mut self) {
        if self.is_minimized {
            return;
        }
        let mut dirty = false;
        if self.last_clipboard_poll.elapsed() >= Duration::from_millis(450) {
            self.last_clipboard_poll = Instant::now();
            let has = has_clipboard_files();
            if has != self.os_clipboard_has_files {
                self.os_clipboard_has_files = has;
                dirty = true;
            }
        }
        if self.last_drives_refresh.elapsed() >= Duration::from_secs(60) {
            self.last_drives_refresh = Instant::now();
            spawn_list_drives(self.worker_tx.clone(), self.wakeup.clone());
        }
        if dirty {
            self.invalidate();
        }
    }

    pub fn on_animation_timer(&mut self) {
        self.drain_events();
        // Hand off to native OLE outbound drag-and-drop when dragging outside RDir window.
        if let ActiveDrag::ItemDrag(paths) = self.active_drag.clone() {
            if rdir_core::is_primary_mouse_down() && rdir_core::is_cursor_outside_own_windows() {
                self.active_drag = ActiveDrag::None;
                self.mouse_left_down = false;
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
                                self.refresh_dir_if_visible(&parent);
                            }
                        }
                    }
                    Err(e) => self.notify(format!("Drag and drop failed: {e}"), true),
                }
            }
        }
        self.invalidate();
    }

    pub fn handle_dropped_files(&mut self, sources: Vec<PathBuf>, drop_pos: Pt) {
        if sources.is_empty() || self.dialog.is_some() || self.command_palette_open {
            return;
        }
        let target_pane = if self.config.dual_pane && self.layout.pane_rects[1].contains(drop_pos) {
            PaneId::Right
        } else {
            PaneId::Left
        };
        let target_tab = self.pane(target_pane).tab();
        if target_tab.is_search_active() {
            return;
        }
        let Some(dest) = target_tab.current_dir().map(|d| d.to_path_buf()) else {
            return;
        };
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
        if sources.iter().any(|p| is_unc_path(p)) || is_unc_path(&dest) {
            self.open_dialog(DialogKind::ConfirmUncTransfer {
                op: PendingConflictOp::Copy,
                sources,
                dest_dir: dest,
                from_os_cut: false,
            });
        } else {
            self.start_copy(sources, dest);
        }
        self.invalidate();
    }

    // --- Navigation & business operations ---

    pub fn navigate_to(&mut self, pane: PaneId, target: PathBuf) {
        self.navigate_to_location(pane, TabLocation::Dir(target));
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

    pub fn navigate_to_location(&mut self, pane: PaneId, target: TabLocation) {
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
        if !self.config.dual_pane {
            self.thumbnails.clear();
        }
        self.load_location(pane, target, true, true, false);
        self.sync_window_title();
        self.sync_search_input_from_active_tab();
        self.invalidate();
    }

    pub fn navigate_to_confirmed_unc(&mut self, pane: PaneId, dir: PathBuf) {
        if !dir.is_dir() {
            self.notify(
                format!("Network folder not reachable: {}", dir.display()),
                true,
            );
            return;
        }
        self.active_pane = pane;
        self.load_location(pane, TabLocation::Dir(dir), true, true, false);
        self.sync_window_title();
        self.invalidate();
    }

    pub fn load_location(
        &mut self,
        pane: PaneId,
        loc: TabLocation,
        record_hist: bool,
        use_cache: bool,
        preserve_selection: bool,
    ) {
        let TabLocation::Dir(dir) = loc else {
            let tab = self.pane_mut(pane).tab_mut();
            tab.location = loc.clone();
            tab.edit_path_mode = false;
            tab.inline_rename = None;
            tab.marquee = None;
            tab.error = None;
            tab.loading = false;
            tab.last_load_ms = None;
            tab.scroll_y = 0.0;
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
        let (tab_id, seq, sort_key, sort_order) = {
            let tab = self.pane_mut(pane).tab_mut();
            let new_loc = TabLocation::Dir(dir.clone());
            tab.location = new_loc.clone();
            tab.edit_path_mode = false;
            tab.inline_rename = None;
            tab.marquee = None;
            tab.error = None;
            if record_hist {
                tab.record_history(&new_loc);
            }
            if !preserve_selection {
                tab.scroll_y = 0.0;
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
            if let Some(entries) = cached {
                tab.entries = entries;
                tab.loading = false;
                tab.last_load_ms = Some(0.1);
                tab.resort();
            } else {
                tab.loading = true;
            }
            (tab.id, tab.request_seq, tab.sort_key, tab.sort_order)
        };

        if pane == self.active_pane {
            if let Some(watcher) = &mut self.watcher {
                watcher.watch(&dir);
            }
        }
        spawn_list_dir(
            self.worker_tx.clone(),
            self.wakeup.clone(),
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

    pub fn refresh_pane(&mut self, pane: PaneId) {
        let loc = self.pane(pane).tab().location.clone();
        if let TabLocation::Dir(ref dir) = loc {
            self.cache.invalidate(dir);
        }
        self.thumbnails.clear();
        spawn_list_drives(self.worker_tx.clone(), self.wakeup.clone());
        self.load_location(pane, loc, false, false, true);
        self.invalidate();
    }

    pub fn refresh_dir_if_visible(&mut self, dir: &Path) {
        self.cache.invalidate(dir);
        if self.left.tab().current_dir() == Some(dir) {
            self.load_location(
                PaneId::Left,
                TabLocation::Dir(dir.to_path_buf()),
                false,
                false,
                true,
            );
        }
        if self.config.dual_pane && self.right.tab().current_dir() == Some(dir) {
            self.load_location(
                PaneId::Right,
                TabLocation::Dir(dir.to_path_buf()),
                false,
                false,
                true,
            );
        }
    }

    pub fn go_back(&mut self, pane: PaneId) {
        let target = {
            let tab = self.pane_mut(pane).tab_mut();
            if !tab.can_go_back() {
                return;
            }
            tab.history_idx -= 1;
            tab.history[tab.history_idx].clone()
        };
        self.load_location(pane, target, false, true, false);
        self.sync_window_title();
        self.sync_search_input_from_active_tab();
        self.invalidate();
    }

    pub fn go_forward(&mut self, pane: PaneId) {
        let target = {
            let tab = self.pane_mut(pane).tab_mut();
            if !tab.can_go_forward() {
                return;
            }
            tab.history_idx += 1;
            tab.history[tab.history_idx].clone()
        };
        self.load_location(pane, target, false, true, false);
        self.sync_window_title();
        self.sync_search_input_from_active_tab();
        self.invalidate();
    }

    pub fn go_up(&mut self, pane: PaneId) {
        if let TabLocation::Dir(dir) = self.pane(pane).tab().location.clone() {
            if let Some(parent) = dir.parent() {
                self.navigate_to(pane, parent.to_path_buf());
            } else {
                self.navigate_to_location(pane, TabLocation::ThisPc);
            }
        }
    }

    pub fn new_tab(&mut self, pane: PaneId) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let tab = TabState::new(
            id,
            TabLocation::Home,
            self.config.sort_key,
            self.config.sort_order,
        );
        let p = self.pane_mut(pane);
        p.tabs.push(tab);
        p.active_tab = p.tabs.len() - 1;
        self.sync_window_title();
        self.sync_search_input_from_active_tab();
        self.invalidate();
    }

    pub fn switch_tab(&mut self, pane: PaneId, idx: usize) {
        let p = self.pane_mut(pane);
        if idx >= p.tabs.len() {
            return;
        }
        p.active_tab = idx;
        let loc = p.tab().location.clone();
        if matches!(loc, TabLocation::Dir(_)) && p.tab().entries.is_empty() {
            self.load_location(pane, loc, false, true, false);
        }
        self.sync_window_title();
        self.sync_search_input_from_active_tab();
        self.invalidate();
    }

    pub fn close_tab(&mut self, pane: PaneId, idx: usize) {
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
        self.sync_window_title();
        self.sync_search_input_from_active_tab();
        self.invalidate();
    }

    pub fn open_in_new_tab(&mut self, pane: PaneId, loc: TabLocation) {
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
        self.open_in_new_tab_unchecked(pane, loc);
    }

    pub fn open_in_new_tab_confirmed_unc(&mut self, pane: PaneId, dir: PathBuf) {
        if !dir.is_dir() {
            self.notify(
                format!("Network folder not reachable: {}", dir.display()),
                true,
            );
            return;
        }
        self.open_in_new_tab_unchecked(pane, TabLocation::Dir(dir));
    }

    fn open_in_new_tab_unchecked(&mut self, pane: PaneId, loc: TabLocation) {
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
            self.load_location(pane, loc, false, true, false);
        }
        self.sync_window_title();
        self.invalidate();
    }

    pub fn duplicate_tab(&mut self, pane: PaneId, idx: usize) {
        if let Some(loc) = self.pane(pane).tabs.get(idx).map(|t| t.location.clone()) {
            self.open_in_new_tab(pane, loc);
        }
    }

    pub fn close_other_tabs(&mut self, pane: PaneId, keep_idx: usize) {
        let removed: Vec<_> = {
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
        for location in removed {
            self.closed_tabs.push(ClosedTab { pane, location });
        }
        self.sync_window_title();
        self.invalidate();
    }

    pub fn reopen_closed_tab(&mut self) {
        let Some(closed) = self.closed_tabs.pop() else {
            return;
        };
        let pane = if self.config.dual_pane {
            closed.pane
        } else {
            PaneId::Left
        };
        self.open_in_new_tab(pane, closed.location);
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
        self.invalidate();
    }

    pub fn set_active_pane(&mut self, pane: PaneId) {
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
        self.sync_window_title();
        self.sync_search_input_from_active_tab();
        self.invalidate();
    }

    pub fn active_drive_free_bytes(&self) -> Option<u64> {
        let dir = self.active_dir()?;
        let dir_s = dir.to_string_lossy().to_ascii_uppercase();
        self.drives
            .iter()
            .filter(|d| dir_s.starts_with(&d.root.to_string_lossy().to_ascii_uppercase()))
            .max_by_key(|d| d.root.as_os_str().len())
            .map(|d| d.free_bytes)
            .filter(|&b| b > 0)
    }

    pub fn can_paste(&self) -> bool {
        self.clipboard.is_some() || self.os_clipboard_has_files
    }

    pub fn cycle_tab(&mut self, pane: PaneId) {
        let count = self.pane(pane).tabs.len();
        if count > 1 {
            let next = (self.pane(pane).active_tab + 1) % count;
            self.switch_tab(pane, next);
        }
    }

    pub fn toggle_tree_node(&mut self, dir: PathBuf) {
        if self.nav_tree.expanded.contains(&dir) {
            self.nav_tree.expanded.remove(&dir);
            self.invalidate();
            return;
        }
        self.nav_tree.expanded.insert(dir.clone());
        if !self.nav_tree.children.contains_key(&dir) && !self.nav_tree.loading.contains(&dir) {
            self.nav_tree.loading.insert(dir.clone());
            spawn_list_subdirs(
                self.worker_tx.clone(),
                self.wakeup.clone(),
                dir,
                self.config.show_hidden,
            );
        }
        self.invalidate();
    }

    pub fn request_thumbnail(&mut self, path: PathBuf, max_dim: u32) {
        if self.thumbnails.in_flight.contains(&path) {
            return;
        }
        self.thumbnails.in_flight.insert(path.clone());
        spawn_thumbnail(self.worker_tx.clone(), self.wakeup.clone(), path, max_dim);
    }

    pub fn request_shell_icon(&mut self, cache_key: String, path: PathBuf, large: bool) {
        let key = (cache_key.clone(), large);
        if self.shell_icons.in_flight.contains(&key) || self.shell_icons.failed.contains(&key) {
            return;
        }
        self.shell_icons.in_flight.insert(key);
        spawn_shell_icon(
            self.worker_tx.clone(),
            self.wakeup.clone(),
            cache_key,
            path,
            large,
        );
    }

    pub fn set_view_mode(&mut self, mode: ViewMode) {
        self.config.view_mode = mode;
        self.config.save();
        self.invalidate();
    }

    pub fn toggle_dual_pane(&mut self) {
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
                self.load_location(PaneId::Right, loc, false, true, false);
            }
        } else {
            self.active_pane = PaneId::Left;
            self.sync_window_title();
        }
        self.invalidate();
    }

    pub fn toggle_hidden(&mut self) {
        self.config.show_hidden = !self.config.show_hidden;
        self.config.save();
        self.cache.clear();
        self.nav_tree.children.clear();
        self.nav_tree.loading.clear();
        self.refresh_pane(PaneId::Left);
        if self.config.dual_pane {
            self.refresh_pane(PaneId::Right);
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

    pub fn toggle_theme(&mut self) {
        self.config.dark_mode = !self.config.dark_mode;
        self.config.save();
        apply_dwm_dark_mode(self.hwnd, self.config.dark_mode);
        self.invalidate();
    }

    pub fn toggle_preview(&mut self) {
        self.config.show_preview = !self.config.show_preview;
        self.config.save();
        if !self.config.show_preview {
            self.preview.bitmap = None;
            self.preview.data = PreviewData::None;
            self.preview.path = None;
        } else {
            self.sync_preview();
        }
        self.invalidate();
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
        self.invalidate();
    }

    pub fn select_all(&mut self, pane: PaneId) {
        self.pane_mut(pane).tab_mut().select_all_active();
        self.invalidate();
    }

    pub fn start_inline_rename(&mut self, pane: PaneId) {
        let Some(entry) = self.pane(pane).tab().primary_selected_entry().cloned() else {
            return;
        };
        let is_dir = entry.kind == EntryKind::Dir;
        self.rename_input.set_text(entry.name);
        self.rename_input.select_stem(is_dir);
        self.pane_mut(pane).tab_mut().inline_rename = Some(InlineRenameState {
            path: entry.path,
            is_dir,
        });
        self.focused_input = TextInputId::InlineRename;
        self.invalidate();
    }

    pub fn commit_inline_rename(&mut self, pane: PaneId) {
        let Some(state) = self.pane_mut(pane).tab_mut().inline_rename.take() else {
            return;
        };
        if self.focused_input == TextInputId::InlineRename {
            self.focused_input = TextInputId::None;
        }
        let new_name = self.rename_input.text.trim().to_string();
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
        self.execute_rename_confirmed(pane, state.path, new_name);
    }

    pub fn execute_rename_confirmed(&mut self, pane: PaneId, old_path: PathBuf, new_name: String) {
        match rename_item(&old_path, &new_name) {
            Ok(new_path) => {
                if new_path != old_path {
                    self.undo_stack.push(UndoAction::Rename {
                        from: old_path.clone(),
                        to: new_path.clone(),
                    });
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
                    self.refresh_dir_if_visible(parent);
                }
            }
            Err(e) => self.notify(format!("Rename failed: {e}"), true),
        }
    }

    pub fn cancel_inline_rename(&mut self, pane: PaneId) {
        self.pane_mut(pane).tab_mut().inline_rename = None;
        if self.focused_input == TextInputId::InlineRename {
            self.focused_input = TextInputId::None;
        }
        self.invalidate();
    }

    pub fn open_properties_selected(&mut self, pane: PaneId) {
        let tab = self.pane(pane).tab();
        if let Some(entry) = tab.primary_selected_entry().cloned() {
            let dir_size = tab.folder_sizes.get(&entry.path).copied();
            self.open_dialog(DialogKind::Properties { entry, dir_size });
        }
    }

    pub fn open_selected(&mut self, pane: PaneId) {
        let Some(entry) = self.pane(pane).tab().primary_selected_entry().cloned() else {
            return;
        };
        if entry.is_dir() {
            self.navigate_to(pane, entry.path);
        } else {
            spawn_open_item(self.worker_tx.clone(), self.wakeup.clone(), entry.path);
        }
    }

    pub fn set_sort(&mut self, pane: PaneId, key: SortKey) {
        let (nk, no) = {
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
        self.config.sort_key = nk;
        self.config.sort_order = no;
        self.config.save();
        self.invalidate();
    }

    pub fn set_sort_order(&mut self, pane: PaneId, order: SortOrder) {
        let (nk, no) = {
            let tab = self.pane_mut(pane).tab_mut();
            tab.sort_order = order;
            tab.resort();
            (tab.sort_key, tab.sort_order)
        };
        self.config.sort_key = nk;
        self.config.sort_order = no;
        self.config.save();
        self.invalidate();
    }

    pub fn request_folder_size(&mut self, pane: PaneId, dir: PathBuf) {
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
            self.wakeup.clone(),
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
        self.notify(
            format!(
                "{} {count} item(s)",
                if mode == ClipboardMode::Copy {
                    "Copied"
                } else {
                    "Cut"
                }
            ),
            false,
        );
    }

    pub fn paste_clipboard(&mut self, dest_dir: PathBuf) {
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
        self.continue_transfer_after_unc_confirm(op, paths, dest_dir, from_os_cut);
    }

    pub fn continue_transfer_after_unc_confirm(
        &mut self,
        op: PendingConflictOp,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        from_os_cut: bool,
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
                self.execute_copy(sources, dest_dir, ConflictPolicy::AutoRename)
            }
            PendingConflictOp::Move => self.execute_move_internal(
                sources,
                dest_dir,
                ConflictPolicy::AutoRename,
                from_os_cut,
            ),
        }
    }

    pub fn execute_copy(
        &mut self,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        policy: ConflictPolicy,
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
            self.wakeup.clone(),
            task_id,
            sources,
            dest_dir,
            policy,
            cancel,
        );
        self.invalidate();
    }

    pub fn execute_move_internal(
        &mut self,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        policy: ConflictPolicy,
        from_os_cut: bool,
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
            self.wakeup.clone(),
            task_id,
            sources,
            dest_dir,
            policy,
            cancel,
            from_os_cut,
        );
        self.invalidate();
    }

    pub fn start_copy(&mut self, sources: Vec<PathBuf>, dest_dir: PathBuf) {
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
        self.execute_copy(sources, dest_dir, ConflictPolicy::AutoRename);
    }

    pub fn start_move(&mut self, sources: Vec<PathBuf>, dest_dir: PathBuf) {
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
        self.execute_move_internal(sources, dest_dir, ConflictPolicy::AutoRename, false);
    }

    pub fn start_compress_zip(&mut self, sources: Vec<PathBuf>, dest_dir: PathBuf) {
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
            self.wakeup.clone(),
            task_id,
            sources,
            dest_zip,
            cancel,
        );
        self.invalidate();
    }

    pub fn start_extract_zip(&mut self, zip_path: PathBuf) {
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
            self.wakeup.clone(),
            task_id,
            zip_path,
            dest_dir,
            cancel,
        );
        self.invalidate();
    }

    pub fn undo(&mut self) {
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
                    self.refresh_dir_if_visible(&dir);
                }
                self.notify(outcome.message, outcome.is_warning);
            }
            Err(e) => self.notify(e, true),
        }
    }

    pub fn redo(&mut self) {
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
                    self.refresh_dir_if_visible(&dir);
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

    pub fn start_trash(&mut self, paths: Vec<PathBuf>) {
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
        spawn_trash(
            self.worker_tx.clone(),
            self.wakeup.clone(),
            task_id,
            paths,
            cancel,
        );
        self.invalidate();
    }

    pub fn start_permanent_delete(&mut self, paths: Vec<PathBuf>) {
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
        spawn_delete_permanent(
            self.worker_tx.clone(),
            self.wakeup.clone(),
            task_id,
            paths,
            cancel,
        );
        self.invalidate();
    }

    pub fn open_dialog(&mut self, kind: DialogKind) {
        self.popup_menu = None;
        match &kind {
            DialogKind::NewFolder { .. } => {
                self.dialog_input.set_text(String::from("New Folder"));
                self.dialog_input.select_all();
                self.focused_input = TextInputId::DialogInput;
            }
            DialogKind::NewFile { .. } => {
                self.dialog_input
                    .set_text(String::from("New Text Document.txt"));
                self.dialog_input.select_stem(false);
                self.focused_input = TextInputId::DialogInput;
            }
            _ => {
                self.focused_input = TextInputId::None;
            }
        }
        self.dialog = Some(kind);
        self.invalidate();
    }

    pub fn run_new_folder(&mut self, parent: PathBuf, name: String) {
        match create_dir(&parent, &name) {
            Ok(created) => {
                self.undo_stack.push(UndoAction::Created {
                    paths: vec![created],
                });
                self.notify(format!("Created folder '{name}'"), false);
                self.refresh_dir_if_visible(&parent);
            }
            Err(e) => self.notify(format!("Create folder failed: {e}"), true),
        }
    }

    pub fn run_new_file(&mut self, parent: PathBuf, name: String) {
        match create_file(&parent, &name) {
            Ok(created) => {
                self.undo_stack.push(UndoAction::Created {
                    paths: vec![created],
                });
                self.notify(format!("Created file '{name}'"), false);
                self.refresh_dir_if_visible(&parent);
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
        tab.scroll_y = 0.0;
        tab.rebuild_visible();
        if pane == self.active_pane {
            self.search_input.set_text(String::new());
        }
        self.invalidate();
    }

    pub fn schedule_tab_search(&mut self, pane: PaneId, immediate: bool) {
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
            tab.scroll_y = 0.0;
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
            self.start_tab_search(pane);
        } else {
            let tab = self.pane_mut(pane).tab_mut();
            tab.search_pending_at = Some(Instant::now() + Duration::from_millis(120));
            tab.search_searching = true;
        }
        self.invalidate();
    }

    pub fn start_tab_search(&mut self, pane: PaneId) {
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
            self.wakeup.clone(),
            pane,
            tab_id,
            seq,
            roots,
            query,
            self.config.show_hidden,
            cancel,
        );
    }

    pub fn sync_preview(&mut self) {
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
        self.preview.bitmap = None;
        self.preview_scroll_y = 0.0;
        self.preview.seq += 1;
        if let Some(path) = selected_path {
            self.preview.loading = true;
            spawn_preview(
                self.worker_tx.clone(),
                self.wakeup.clone(),
                self.preview.seq,
                path,
            );
        } else {
            self.preview.loading = false;
            self.preview.data = PreviewData::None;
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

    pub fn filtered_palette_actions(&self) -> Vec<(&'static str, &'static str, &'static str)> {
        let q = self.palette_input.text.trim().to_ascii_lowercase();
        self.palette_actions()
            .into_iter()
            .filter(|(_, label, _)| q.is_empty() || label.to_ascii_lowercase().contains(&q))
            .collect()
    }

    pub fn open_command_palette(&mut self) {
        self.popup_menu = None;
        self.command_palette_open = true;
        self.command_palette_selected = 0;
        self.palette_scroll_y = 0.0;
        self.palette_input.set_text(String::new());
        self.focused_input = TextInputId::CommandPalette;
        self.invalidate();
    }

    pub fn run_palette_action(&mut self, action_id: &str) {
        self.command_palette_open = false;
        self.focused_input = TextInputId::None;
        match action_id {
            "go_home" => self.navigate_to_location(self.active_pane, TabLocation::Home),
            "go_this_pc" => self.navigate_to_location(self.active_pane, TabLocation::ThisPc),
            "new_folder" => {
                if let Some(parent) = self.active_dir() {
                    self.open_dialog(DialogKind::NewFolder { parent });
                }
            }
            "new_file" => {
                if let Some(parent) = self.active_dir() {
                    self.open_dialog(DialogKind::NewFile { parent });
                }
            }
            "view_details" => self.set_view_mode(ViewMode::Details),
            "view_compact" => self.set_view_mode(ViewMode::Compact),
            "view_medium" => self.set_view_mode(ViewMode::MediumIcons),
            "view_large" => self.set_view_mode(ViewMode::LargeIcons),
            "view_xlarge" => self.set_view_mode(ViewMode::ExtraLargeIcons),
            "search" | "filter" => {
                self.focused_input = TextInputId::SearchBox;
                self.search_input.select_all();
            }
            "undo" => self.undo(),
            "redo" => self.redo(),
            "compress_zip" => {
                let srcs = self.pane(self.active_pane).tab().selected_paths_ordered();
                if let Some(dest) = self.active_dir() {
                    self.start_compress_zip(srcs, dest);
                }
            }
            "reopen_tab" => self.reopen_closed_tab(),
            "dual_pane" => self.toggle_dual_pane(),
            "preview" => self.toggle_preview(),
            "hidden" => self.toggle_hidden(),
            "theme" => self.toggle_theme(),
            "bookmark" => {
                if let Some(dir) = self.active_dir() {
                    self.toggle_bookmark(dir);
                }
            }
            "terminal" => self.open_terminal_active(),
            "new_tab" => self.new_tab(self.active_pane),
            "refresh" => self.refresh_pane(self.active_pane),
            "calc_size" => {
                if let Some(entry) = self
                    .pane(self.active_pane)
                    .tab()
                    .primary_selected_entry()
                    .cloned()
                {
                    if entry.kind == EntryKind::Dir {
                        self.request_folder_size(self.active_pane, entry.path);
                    }
                }
            }
            "about" => self.open_dialog(DialogKind::About),
            _ => {}
        }
        self.invalidate();
    }

    fn execute_menu_action(&mut self, action: MenuAction) {
        self.popup_menu = None;
        let active = self.active_pane;
        match action {
            MenuAction::TabNew => self.new_tab(active),
            MenuAction::TabDuplicate(i) => self.duplicate_tab(active, i),
            MenuAction::TabReopenClosed => self.reopen_closed_tab(),
            MenuAction::TabClose(i) => self.close_tab(active, i),
            MenuAction::TabCloseOthers(i) => self.close_other_tabs(active, i),
            MenuAction::NewFolder(parent) => self.open_dialog(DialogKind::NewFolder { parent }),
            MenuAction::NewFile(parent) => self.open_dialog(DialogKind::NewFile { parent }),
            MenuAction::OpenTerminal(dir) => {
                if let Err(e) = open_terminal_in(&dir) {
                    self.notify(format!("Cannot open terminal: {e}"), true);
                }
            }
            MenuAction::SetSort(k) => self.set_sort(active, k),
            MenuAction::SetSortOrder(o) => self.set_sort_order(active, o),
            MenuAction::SetViewMode(m) => self.set_view_mode(m),
            MenuAction::ToggleHidden => self.toggle_hidden(),
            MenuAction::ToggleDualPane => self.toggle_dual_pane(),
            MenuAction::TogglePreview => self.toggle_preview(),
            MenuAction::Undo => self.undo(),
            MenuAction::Redo => self.redo(),
            MenuAction::OpenPalette => self.open_command_palette(),
            MenuAction::OpenRecursiveSearch => {
                self.focused_input = TextInputId::SearchBox;
                self.search_input.select_all();
            }
            MenuAction::SelectAll(p) => self.select_all(p),
            MenuAction::PropertiesSelected(p) => self.open_properties_selected(p),
            MenuAction::ToggleTheme => self.toggle_theme(),
            MenuAction::OpenAbout => self.open_dialog(DialogKind::About),
            MenuAction::OpenEntry(p, e) => {
                if e.is_dir() {
                    self.navigate_to(p, e.path);
                } else {
                    spawn_open_item(self.worker_tx.clone(), self.wakeup.clone(), e.path);
                }
            }
            MenuAction::OpenInNewTab(p, dir) => self.open_in_new_tab(p, TabLocation::Dir(dir)),
            MenuAction::CalcFolderSize(p, dir) => self.request_folder_size(p, dir),
            MenuAction::ToggleBookmark(dir) => self.toggle_bookmark(dir),
            MenuAction::OpenWith(path) => {
                spawn_open_with_dialog(self.worker_tx.clone(), self.wakeup.clone(), path)
            }
            MenuAction::ExtractZip(zip) => self.start_extract_zip(zip),
            MenuAction::CutPaths(paths) => self.copy_paths_to_clipboard(paths, ClipboardMode::Cut),
            MenuAction::CopyPaths(paths) => {
                self.copy_paths_to_clipboard(paths, ClipboardMode::Copy)
            }
            MenuAction::PasteInto(dest) => self.paste_clipboard(dest),
            MenuAction::CopyText(s) => {
                let _ = set_clipboard_text(&s);
                self.notify("Path copied to clipboard", false);
            }
            MenuAction::StartRename(p, _path) => self.start_inline_rename(p),
            MenuAction::CompressZip(srcs, dest) => self.start_compress_zip(srcs, dest),
            MenuAction::TrashPaths(paths) => self.request_trash_dialog(paths),
            MenuAction::PermDeletePaths(paths) => self.request_permanent_delete_dialog(paths),
            MenuAction::OpenProperties(entry, dir_size) => {
                self.open_dialog(DialogKind::Properties { entry, dir_size })
            }
            MenuAction::RefreshPane(p) => self.refresh_pane(p),
        }
        self.invalidate();
    }

    // --- Input Handling (Mouse / Wheel / Keyboard / Char) ---

    pub fn is_in_caption_drag(&self, pt: Pt) -> bool {
        self.popup_menu.is_none()
            && self.dialog.is_none()
            && !self.command_palette_open
            && matches!(self.active_drag, ActiveDrag::None)
            && self.layout.titlebar_drag_rect.contains(pt)
    }

    pub fn on_mouse_move(&mut self, pt: Pt, mods: Modifiers, d2d: &D2dRenderer) {
        self.mouse_pos = pt;
        self.mouse_in_window = true;
        self.mods = mods;

        if let Some(menu) = &mut self.popup_menu {
            let next = menu.hit_test_item(self.layout.win_w, self.layout.win_h, pt);
            if menu.hovered != next {
                menu.hovered = next;
                self.invalidate();
            }
            self.cursor = CursorKind::Default;
            return;
        }

        match self.active_drag.clone() {
            ActiveDrag::SidebarSplitter => {
                self.config.sidebar_width = pt.x.clamp(170.0, 360.0);
                self.cursor = CursorKind::ResizeEw;
                self.invalidate();
                return;
            }
            ActiveDrag::DualSplitter => {
                let l = self.layout.sidebar_rect.r;
                let r = if self.config.show_preview {
                    self.layout.preview_rect.l
                } else {
                    self.layout.win_w
                };
                let usable = (r - l - 6.0).max(1.0);
                self.config.dual_split_ratio = ((pt.x - l) / usable).clamp(0.25, 0.75);
                self.cursor = CursorKind::ResizeEw;
                self.invalidate();
                return;
            }
            ActiveDrag::PreviewSplitter => {
                self.layout.preview_width = (self.layout.win_w - pt.x).clamp(220.0, 520.0);
                self.cursor = CursorKind::ResizeEw;
                self.invalidate();
                return;
            }
            ActiveDrag::ColSplitter(idx, start_x, start_w) => {
                let nw = start_w + (pt.x - start_x);
                match idx {
                    0 => self.config.col_name_width = nw.clamp(140.0, 900.0),
                    1 => self.config.col_mod_width = nw.clamp(90.0, 280.0),
                    2 => self.config.col_kind_width = nw.clamp(65.0, 220.0),
                    _ => self.config.col_size_width = nw.clamp(65.0, 200.0),
                }
                self.cursor = CursorKind::ResizeEw;
                self.invalidate();
                return;
            }
            ActiveDrag::Scrollbar {
                target,
                track,
                thumb_h,
                content_h,
                grab_offset,
            } => {
                let avail = (track.height() - thumb_h).max(1.0);
                let ratio = ((pt.y - track.t - grab_offset) / avail).clamp(0.0, 1.0);
                let max_s = (content_h - track.height() - 4.0).max(0.0);
                let next_y = ratio * max_s;
                match target {
                    ScrollTarget::Sidebar => self.sidebar_scroll_y = next_y,
                    ScrollTarget::Preview => self.preview_scroll_y = next_y,
                    ScrollTarget::Pane(p) => self.pane_mut(p).tab_mut().scroll_y = next_y,
                }
                self.invalidate();
                return;
            }
            ActiveDrag::TabReorder(idx) => {
                let rel = ((pt.x - self.layout.tab_bar_left) / self.layout.tab_width.max(1.0))
                    .floor() as isize;
                let target =
                    rel.clamp(0, (self.layout.tab_count.saturating_sub(1)) as isize) as usize;
                if target != idx {
                    self.move_tab(self.active_pane, idx, target);
                    self.active_drag = ActiveDrag::TabReorder(target);
                }
                return;
            }
            ActiveDrag::PendingItemDrag { paths, origin, .. } => {
                if pt.distance(origin) >= 6.0 {
                    self.active_drag = ActiveDrag::ItemDrag(paths);
                    self.invalidate();
                }
                return;
            }
            ActiveDrag::ItemDrag(_) => {
                self.invalidate();
                return;
            }
            ActiveDrag::Marquee(pane) => {
                let hit_rects = self.layout.row_hit_rects[pane.idx()].clone();
                let tab = self.pane_mut(pane).tab_mut();
                if let Some(m) = &mut tab.marquee {
                    m.current = pt;
                    let mr = Rect::from_min_max(
                        m.origin.x.min(m.current.x),
                        m.origin.y.min(m.current.y),
                        m.origin.x.max(m.current.x),
                        m.origin.y.max(m.current.y),
                    );
                    if !m.additive {
                        tab.selected.clear();
                    }
                    for (row, rr) in hit_rects {
                        if mr.intersects(rr) {
                            if let Some(path) = tab.active_entry_at(row).map(|e| e.path.clone()) {
                                tab.selected.insert(path);
                            }
                        }
                    }
                }
                self.invalidate();
                return;
            }
            ActiveDrag::TextInputDrag(id, rect) => {
                let inner = rect.shrink2(4.0, 2.0);
                let inp = match id {
                    TextInputId::AddressBar => &mut self.address_input,
                    TextInputId::SearchBox => &mut self.search_input,
                    TextInputId::InlineRename => &mut self.rename_input,
                    TextInputId::CommandPalette => &mut self.palette_input,
                    TextInputId::DialogInput => &mut self.dialog_input,
                    TextInputId::None => return,
                };
                inp.handle_mouse_drag(d2d, inner, pt, TextStyle::Body);
                self.invalidate();
                return;
            }
            ActiveDrag::None => {}
        }

        // Update cursor & tooltip candidate
        let hit_info = self.hit_test_top(pt).map(|h| {
            (
                match h.target {
                    HitTarget::SidebarSplitter
                    | HitTarget::DualSplitter
                    | HitTarget::PreviewSplitter
                    | HitTarget::ColSplitter(_) => CursorKind::ResizeEw,
                    HitTarget::TextInput(_, _) => CursorKind::Text,
                    _ => CursorKind::Default,
                },
                h.tooltip.clone(),
            )
        });
        if let Some((cursor, tip_opt)) = hit_info {
            self.cursor = cursor;
            if let Some(tip) = tip_opt {
                match &self.tooltip_candidate {
                    Some((cur, _, _)) if cur == &tip => {}
                    _ => self.tooltip_candidate = Some((tip, pt, Instant::now())),
                }
            } else {
                self.tooltip_candidate = None;
            }
        } else {
            self.cursor = CursorKind::Default;
            self.tooltip_candidate = None;
        }
        self.invalidate();
    }

    pub fn on_mouse_leave(&mut self) {
        self.mouse_in_window = false;
        self.tooltip_candidate = None;
        self.invalidate();
    }

    pub fn on_left_down(&mut self, pt: Pt, mods: Modifiers, d2d: &D2dRenderer) {
        self.mouse_pos = pt;
        self.mouse_left_down = true;
        self.mods = mods;
        self.tooltip_candidate = None;

        // Popup menu takes priority
        if let Some(menu) = self.popup_menu.take() {
            if let Some(idx) = menu.hit_test_item(self.layout.win_w, self.layout.win_h, pt) {
                if let MenuItem::Item { action, .. } = &menu.items[idx] {
                    let act = (**action).clone();
                    self.execute_menu_action(act);
                }
            }
            self.invalidate();
            return;
        }

        // Unfocus previous text input if clicking outside it
        let clicked_target = self.hit_test_top(pt).map(|h| h.target.clone());
        if self.focused_input != TextInputId::None {
            let same_input = matches!(
                (&clicked_target, self.focused_input),
                (Some(HitTarget::TextInput(id, _)), cur) if *id == cur
            );
            if !same_input {
                if self.focused_input == TextInputId::AddressBar {
                    self.pane_mut(self.active_pane).tab_mut().edit_path_mode = false;
                } else if self.focused_input == TextInputId::InlineRename {
                    let p = self.active_pane;
                    self.cancel_inline_rename(p);
                }
                self.focused_input = TextInputId::None;
            }
        }

        let Some(target) = clicked_target else {
            self.invalidate();
            return;
        };

        match target {
            HitTarget::ModalBackdrop => {}
            HitTarget::WinMinimize => unsafe {
                let _ = ShowWindow(HWND(self.hwnd as *mut _), SW_MINIMIZE);
            },
            HitTarget::WinMaximize => unsafe {
                let _ = ShowWindow(
                    HWND(self.hwnd as *mut _),
                    if self.is_maximized {
                        SW_RESTORE
                    } else {
                        SW_MAXIMIZE
                    },
                );
            },
            HitTarget::WinClose => unsafe {
                let _ = PostMessageW(
                    Some(HWND(self.hwnd as *mut _)),
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                );
            },
            HitTarget::Tab(idx) => {
                self.switch_tab(self.active_pane, idx);
                self.active_drag = ActiveDrag::TabReorder(idx);
            }
            HitTarget::TabClose(idx) => self.close_tab(self.active_pane, idx),
            HitTarget::NewTab => self.new_tab(self.active_pane),
            HitTarget::NavBack => self.go_back(self.active_pane),
            HitTarget::NavForward => self.go_forward(self.active_pane),
            HitTarget::NavUp => self.go_up(self.active_pane),
            HitTarget::NavRefresh => self.refresh_pane(self.active_pane),
            HitTarget::AddressEditStart => {
                let display = self.pane(self.active_pane).tab().location.display_path();
                self.address_input.set_text(display);
                self.address_input.select_all();
                self.pane_mut(self.active_pane).tab_mut().edit_path_mode = true;
                self.focused_input = TextInputId::AddressBar;
            }
            HitTarget::Breadcrumb(loc) => self.navigate_to_location(self.active_pane, loc),
            HitTarget::BookmarkToggle(dir) => self.toggle_bookmark(dir),
            HitTarget::SearchClear => self.clear_tab_search(self.active_pane),
            HitTarget::SearchRun => {
                if self.search_input.text.trim().is_empty() {
                    self.focused_input = TextInputId::SearchBox;
                } else {
                    self.pane_mut(self.active_pane).tab_mut().filter_text =
                        self.search_input.text.clone();
                    self.schedule_tab_search(self.active_pane, true);
                }
            }
            HitTarget::SearchStop(p) => self.pane_mut(p).tab_mut().cancel_search(),
            HitTarget::CmdNewMenu(anchor) => {
                if let Some(parent) = self.active_dir() {
                    self.popup_menu = Some(build_new_menu(anchor, parent));
                }
            }
            HitTarget::CmdCut => self.copy_to_clipboard(ClipboardMode::Cut),
            HitTarget::CmdCopy => self.copy_to_clipboard(ClipboardMode::Copy),
            HitTarget::CmdPaste => {
                if let Some(dir) = self.active_dir() {
                    self.paste_clipboard(dir);
                }
            }
            HitTarget::CmdRename => self.start_inline_rename(self.active_pane),
            HitTarget::CmdCopyPath => {
                if let Some(entry) = self.pane(self.active_pane).tab().primary_selected_entry() {
                    let _ = set_clipboard_text(&entry.path.to_string_lossy());
                    self.notify("Path copied to clipboard", false);
                }
            }
            HitTarget::CmdTrash => {
                let paths = self.pane(self.active_pane).tab().selected_paths_ordered();
                if !paths.is_empty() {
                    self.request_trash_dialog(paths);
                }
            }
            HitTarget::CmdSortMenu(anchor) => {
                let t = self.pane(self.active_pane).tab();
                self.popup_menu = Some(build_sort_menu(anchor, t.sort_key, t.sort_order));
            }
            HitTarget::CmdViewMenu(anchor) => {
                self.popup_menu = Some(build_view_menu(
                    anchor,
                    self.config.view_mode,
                    self.config.show_hidden,
                    self.config.dual_pane,
                    self.config.show_preview,
                ));
            }
            HitTarget::CmdMoreMenu(anchor) => self.popup_menu = Some(build_more_menu(self, anchor)),
            HitTarget::CmdTheme => self.toggle_theme(),
            HitTarget::CmdDual => self.toggle_dual_pane(),
            HitTarget::CmdPreview => self.toggle_preview(),
            HitTarget::CmdPalette => self.open_command_palette(),
            HitTarget::QuickView(mode) => self.set_view_mode(mode),
            HitTarget::SidebarNav(loc) => self.navigate_to_location(self.active_pane, loc),
            HitTarget::SidebarRemoveBookmark(dir) => self.toggle_bookmark(dir),
            HitTarget::SidebarToggleThisPc => {
                self.nav_tree.this_pc_open = !self.nav_tree.this_pc_open
            }
            HitTarget::SidebarToggleDir(dir) => self.toggle_tree_node(dir),
            HitTarget::SidebarSplitter => self.active_drag = ActiveDrag::SidebarSplitter,
            HitTarget::DualSplitter => self.active_drag = ActiveDrag::DualSplitter,
            HitTarget::PreviewSplitter => self.active_drag = ActiveDrag::PreviewSplitter,
            HitTarget::ColSplitter(idx) => {
                let start_w = match idx {
                    0 => self.config.col_name_width,
                    1 => self.config.col_mod_width,
                    2 => self.config.col_kind_width,
                    _ => self.config.col_size_width,
                };
                self.active_drag = ActiveDrag::ColSplitter(idx, pt.x, start_w);
            }
            HitTarget::ColSort(pane, key) => self.set_sort(pane, key),
            HitTarget::ActivatePane(pane) => self.set_active_pane(pane),
            HitTarget::PaneUp(pane) => self.go_up(pane),
            HitTarget::PaneSync(pane) => {
                let other = if pane == PaneId::Left {
                    PaneId::Right
                } else {
                    PaneId::Left
                };
                let loc = self.pane(pane).tab().location.clone();
                self.load_location(other, loc, true, true, false);
            }
            HitTarget::CardNav(pane, loc) => self.navigate_to_location(pane, loc),
            HitTarget::EntryRow(pane, row) => {
                self.set_active_pane(pane);
                let now = Instant::now();
                let is_double = self.last_click.is_some_and(|(when, pos, r, p)| {
                    p == pane
                        && r == row
                        && when.elapsed() <= Duration::from_millis(450)
                        && pos.distance(pt) <= 6.0
                });
                self.last_click = Some((now, pt, row, pane));

                if is_double {
                    self.last_click = None;
                    if let Some(entry) = self.pane(pane).tab().active_entry_at(row).cloned() {
                        if entry.is_dir() {
                            self.navigate_to(pane, entry.path);
                        } else {
                            spawn_open_item(
                                self.worker_tx.clone(),
                                self.wakeup.clone(),
                                entry.path,
                            );
                        }
                    }
                    return;
                }

                let paths_for_drag = {
                    let tab = self.pane_mut(pane).tab_mut();
                    let Some(path) = tab.active_entry_at(row).map(|e| e.path.clone()) else {
                        return;
                    };
                    if mods.shift {
                        let anchor = tab.anchor_row.unwrap_or(row);
                        let lo = anchor.min(row);
                        let hi = anchor.max(row);
                        tab.selected.clear();
                        for r in lo..=hi {
                            if let Some(ep) = tab.active_entry_at(r).map(|e| e.path.clone()) {
                                tab.selected.insert(ep);
                            }
                        }
                        tab.focused_row = Some(row);
                        tab.anchor_row = Some(anchor);
                    } else if mods.ctrl {
                        if !tab.selected.remove(&path) {
                            tab.selected.insert(path.clone());
                        }
                        tab.focused_row = Some(row);
                        tab.anchor_row = Some(row);
                    } else {
                        if !tab.selected.contains(&path) {
                            tab.selected.clear();
                            tab.selected.insert(path.clone());
                        }
                        tab.focused_row = Some(row);
                        tab.anchor_row = Some(row);
                    }
                    tab.selected_paths_ordered()
                };
                self.active_drag = ActiveDrag::PendingItemDrag {
                    paths: paths_for_drag,
                    origin: pt,
                };
            }
            HitTarget::PaneBackground(pane) => {
                self.set_active_pane(pane);
                let is_dir = matches!(self.pane(pane).tab().location, TabLocation::Dir(_));
                if is_dir && !self.pane(pane).tab().is_search_active() {
                    let additive = mods.ctrl || mods.shift;
                    let tab = self.pane_mut(pane).tab_mut();
                    if !additive {
                        tab.selected.clear();
                        tab.focused_row = None;
                    }
                    tab.marquee = Some(MarqueeState {
                        origin: pt,
                        current: pt,
                        additive,
                    });
                    self.active_drag = ActiveDrag::Marquee(pane);
                }
            }
            HitTarget::Scrollbar(target, track, thumb_h, content_h) => {
                let cur_scroll = match target {
                    ScrollTarget::Sidebar => self.sidebar_scroll_y,
                    ScrollTarget::Preview => self.preview_scroll_y,
                    ScrollTarget::Pane(p) => self.pane(p).tab().scroll_y,
                };
                let max_s = (content_h - track.height() - 4.0).max(1.0);
                let thumb_t =
                    track.t + (cur_scroll / max_s).clamp(0.0, 1.0) * (track.height() - thumb_h);
                let grab = if pt.y >= thumb_t && pt.y <= thumb_t + thumb_h {
                    pt.y - thumb_t
                } else {
                    thumb_h * 0.5
                };
                self.active_drag = ActiveDrag::Scrollbar {
                    target,
                    track,
                    thumb_h,
                    content_h,
                    grab_offset: grab,
                };
            }
            HitTarget::TextInput(id, rect) => {
                self.focused_input = id;
                let inner = rect.shrink2(4.0, 2.0);
                let inp = match id {
                    TextInputId::AddressBar => &mut self.address_input,
                    TextInputId::SearchBox => &mut self.search_input,
                    TextInputId::InlineRename => &mut self.rename_input,
                    TextInputId::CommandPalette => &mut self.palette_input,
                    TextInputId::DialogInput => &mut self.dialog_input,
                    TextInputId::None => return,
                };
                inp.handle_mouse_down(d2d, inner, pt, mods.shift, TextStyle::Body);
                self.active_drag = ActiveDrag::TextInputDrag(id, rect);
            }
            HitTarget::CalcFolderSize(pane, dir) => self.request_folder_size(pane, dir),
            HitTarget::PaletteRun(id) => self.run_palette_action(id),
            HitTarget::PaletteClose => {
                self.command_palette_open = false;
                self.focused_input = TextInputId::None;
            }
            HitTarget::DialogClose => {
                self.dialog = None;
                self.focused_input = TextInputId::None;
            }
            HitTarget::DialogConfirmCreate { parent, is_dir } => {
                let name = self.dialog_input.text.trim().to_string();
                self.dialog = None;
                self.focused_input = TextInputId::None;
                if !name.is_empty() {
                    if is_dir {
                        self.run_new_folder(parent, name);
                    } else {
                        self.run_new_file(parent, name);
                    }
                }
            }
            HitTarget::DialogConfirmTrash(paths) => {
                self.dialog = None;
                self.start_trash(paths);
            }
            HitTarget::DialogConfirmPermDelete(paths) => {
                self.dialog = None;
                self.start_permanent_delete(paths);
            }
            HitTarget::DialogConfirmForceClose => {
                self.dialog = None;
                for task in &self.active_tasks {
                    task.cancel.store(true, Ordering::Relaxed);
                }
                self.allow_close_now = true;
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(self.hwnd as *mut _)),
                        WM_CLOSE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
            HitTarget::DialogConfirmUncNav {
                pane,
                path,
                new_tab,
            } => {
                self.dialog = None;
                if new_tab {
                    self.open_in_new_tab_confirmed_unc(pane, path);
                } else {
                    self.navigate_to_confirmed_unc(pane, path);
                }
            }
            HitTarget::DialogConfirmUncTransfer {
                op,
                sources,
                dest_dir,
                from_os_cut,
            } => {
                self.dialog = None;
                self.continue_transfer_after_unc_confirm(op, sources, dest_dir, from_os_cut);
            }
            HitTarget::DialogConfirmExtChange {
                pane,
                path,
                new_name,
            } => {
                self.dialog = None;
                self.execute_rename_confirmed(pane, path, new_name);
            }
            HitTarget::DialogConflict {
                op,
                sources,
                dest_dir,
                policy,
                from_os_cut,
            } => {
                self.dialog = None;
                match op {
                    PendingConflictOp::Copy => self.execute_copy(sources, dest_dir, policy),
                    PendingConflictOp::Move => {
                        self.execute_move_internal(sources, dest_dir, policy, from_os_cut)
                    }
                }
            }
            HitTarget::CancelTask(id) => {
                if let Some(task) = self.active_tasks.iter().find(|t| t.id == id) {
                    task.cancel.store(true, Ordering::Relaxed);
                }
            }
        }
        self.invalidate();
    }

    pub fn on_left_up(&mut self, pt: Pt, mods: Modifiers) {
        self.mouse_pos = pt;
        self.mouse_left_down = false;
        self.mods = mods;

        match std::mem::replace(&mut self.active_drag, ActiveDrag::None) {
            ActiveDrag::SidebarSplitter
            | ActiveDrag::DualSplitter
            | ActiveDrag::ColSplitter(_, _, _) => {
                self.config.save();
            }
            ActiveDrag::Marquee(pane) => {
                self.pane_mut(pane).tab_mut().marquee = None;
            }
            ActiveDrag::ItemDrag(srcs) => {
                // Internal drop: check folder row under cursor or target pane directory.
                if let Some(hit) = self.hit_test_top(pt) {
                    if let HitTarget::EntryRow(pane, row) = hit.target {
                        if let Some(entry) = self.pane(pane).tab().active_entry_at(row).cloned() {
                            if entry.is_dir() && !srcs.contains(&entry.path) {
                                self.dispatch_internal_drop(srcs, entry.path, mods);
                                self.invalidate();
                                return;
                            }
                        }
                    }
                }
                if self.config.dual_pane {
                    for p in [PaneId::Left, PaneId::Right] {
                        if self.layout.pane_rects[p.idx()].contains(pt) {
                            if let Some(dst) =
                                self.pane(p).tab().current_dir().map(|d| d.to_path_buf())
                            {
                                if !srcs.iter().all(|s| s.parent() == Some(dst.as_path())) {
                                    self.dispatch_internal_drop(srcs, dst, mods);
                                }
                            }
                            break;
                        }
                    }
                }
            }
            _ => {}
        }
        self.invalidate();
    }

    fn dispatch_internal_drop(&mut self, srcs: Vec<PathBuf>, dst: PathBuf, mods: Modifiers) {
        let should_copy = if mods.ctrl {
            true
        } else if mods.shift {
            false
        } else {
            let dst_s = dst.to_string_lossy().to_ascii_uppercase();
            let dst_p = dst_s.get(..2).unwrap_or("");
            dst_s.as_bytes().get(1) == Some(&b':')
                && srcs.iter().any(|s| {
                    let ss = s.to_string_lossy().to_ascii_uppercase();
                    ss.as_bytes().get(1) == Some(&b':') && ss.get(..2).unwrap_or("") != dst_p
                })
        };
        if should_copy {
            self.start_copy(srcs, dst);
        } else {
            self.start_move(srcs, dst);
        }
    }

    pub fn on_right_down(&mut self, pt: Pt, mods: Modifiers) {
        self.mouse_pos = pt;
        self.mods = mods;
        if self.dialog.is_some() || self.command_palette_open {
            return;
        }
        let Some(target) = self.hit_test_top(pt).map(|h| h.target.clone()) else {
            self.popup_menu = None;
            return;
        };
        match target {
            HitTarget::Tab(idx) => {
                let count = self.pane(self.active_pane).tabs.len();
                self.popup_menu =
                    Some(build_tab_menu(pt, idx, count, !self.closed_tabs.is_empty()));
            }
            HitTarget::EntryRow(pane, row) => {
                self.set_active_pane(pane);
                let (entry_opt, selected) = {
                    let tab = self.pane_mut(pane).tab_mut();
                    let Some(e) = tab.active_entry_at(row).cloned() else {
                        return;
                    };
                    if !tab.selected.contains(&e.path) {
                        tab.selected.clear();
                        tab.selected.insert(e.path.clone());
                        tab.focused_row = Some(row);
                        tab.anchor_row = Some(row);
                    }
                    (Some(e), true)
                };
                if let Some(entry) = entry_opt {
                    self.popup_menu = Some(build_entry_context_menu(
                        self, pt, pane, entry, selected, mods.shift,
                    ));
                }
            }
            HitTarget::PaneBackground(pane) => {
                self.set_active_pane(pane);
                self.popup_menu = build_background_context_menu(self, pt, pane);
            }
            _ => {
                self.popup_menu = None;
            }
        }
        self.invalidate();
    }

    pub fn on_middle_down(&mut self, pt: Pt) {
        let Some(target) = self.hit_test_top(pt).map(|h| h.target.clone()) else {
            return;
        };
        match target {
            HitTarget::Tab(idx) => self.close_tab(self.active_pane, idx),
            HitTarget::SidebarNav(loc) => self.open_in_new_tab(self.active_pane, loc),
            HitTarget::CardNav(pane, loc) => self.open_in_new_tab(pane, loc),
            HitTarget::EntryRow(pane, row) => {
                if let Some(e) = self.pane(pane).tab().active_entry_at(row).cloned() {
                    if e.is_dir() {
                        self.open_in_new_tab(pane, TabLocation::Dir(e.path));
                    }
                }
            }
            _ => {}
        }
    }

    pub fn on_mouse_wheel(&mut self, pt: Pt, delta_y: f32) {
        if self.popup_menu.is_some() || self.dialog.is_some() {
            return;
        }
        let step = -delta_y * 48.0;
        if self.command_palette_open {
            self.palette_scroll_y = (self.palette_scroll_y + step).max(0.0);
        } else if self.layout.sidebar_rect.contains(pt) {
            let max_s =
                (self.layout.sidebar_content_h - self.layout.sidebar_rect.height()).max(0.0);
            self.sidebar_scroll_y = (self.sidebar_scroll_y + step).clamp(0.0, max_s);
        } else if self.config.show_preview && self.layout.preview_rect.contains(pt) {
            self.preview_scroll_y = (self.preview_scroll_y + step).max(0.0);
        } else {
            let target_pane = if self.config.dual_pane && self.layout.pane_rects[1].contains(pt) {
                PaneId::Right
            } else {
                PaneId::Left
            };
            let max_s = (self.layout.list_content_heights[target_pane.idx()]
                - self.layout.list_rects[target_pane.idx()].height())
            .max(0.0);
            let sy = &mut self.pane_mut(target_pane).tab_mut().scroll_y;
            *sy = (*sy + step).clamp(0.0, max_s);
        }
        self.invalidate();
    }

    pub fn on_key_down(&mut self, vk: u16, mods: Modifiers) {
        self.mods = mods;
        const VK_BACK: u16 = 0x08;
        const VK_TAB: u16 = 0x09;
        const VK_RETURN: u16 = 0x0D;
        const VK_ESCAPE: u16 = 0x1B;
        const VK_SPACE: u16 = 0x20;
        const VK_PRIOR: u16 = 0x21;
        const VK_NEXT: u16 = 0x22;
        const VK_END: u16 = 0x23;
        const VK_HOME: u16 = 0x24;
        const VK_LEFT: u16 = 0x25;
        const VK_UP: u16 = 0x26;
        const VK_RIGHT: u16 = 0x27;
        const VK_DOWN: u16 = 0x28;
        const VK_DELETE: u16 = 0x2E;
        const VK_1: u16 = 0x31;
        const VK_9: u16 = 0x39;
        const VK_A: u16 = 0x41;
        const VK_C: u16 = 0x43;
        const VK_D: u16 = 0x44;
        const VK_F: u16 = 0x46;
        const VK_H: u16 = 0x48;
        const VK_K: u16 = 0x4B;
        const VK_L: u16 = 0x4C;
        const VK_N: u16 = 0x4E;
        const VK_P: u16 = 0x50;
        const VK_T: u16 = 0x54;
        const VK_V: u16 = 0x56;
        const VK_W: u16 = 0x57;
        const VK_X: u16 = 0x58;
        const VK_Y: u16 = 0x59;
        const VK_Z: u16 = 0x5A;
        const VK_F2: u16 = 0x71;
        const VK_F3: u16 = 0x72;
        const VK_F5: u16 = 0x74;

        let pane = self.active_pane;

        // Global Escape closes overlays/modes first
        if vk == VK_ESCAPE {
            if self.popup_menu.is_some() {
                self.popup_menu = None;
                self.invalidate();
                return;
            }
            if self.dialog.is_some() {
                self.dialog = None;
                self.focused_input = TextInputId::None;
                self.invalidate();
                return;
            }
            if self.command_palette_open {
                self.command_palette_open = false;
                self.focused_input = TextInputId::None;
                self.invalidate();
                return;
            }
            if self.pane(pane).tab().inline_rename.is_some() {
                self.cancel_inline_rename(pane);
                return;
            }
            if self.pane(pane).tab().edit_path_mode {
                self.pane_mut(pane).tab_mut().edit_path_mode = false;
                self.focused_input = TextInputId::None;
                self.invalidate();
                return;
            }
            if self.pane(pane).tab().is_search_active()
                || self.focused_input == TextInputId::SearchBox
            {
                self.focused_input = TextInputId::None;
                self.clear_tab_search(pane);
                return;
            }
        }

        // Command palette arrow navigation
        if self.command_palette_open {
            if vk == VK_DOWN {
                let len = self.filtered_palette_actions().len();
                if len > 0 {
                    self.command_palette_selected = (self.command_palette_selected + 1) % len;
                }
                self.invalidate();
                return;
            }
            if vk == VK_UP {
                let len = self.filtered_palette_actions().len();
                if len > 0 {
                    self.command_palette_selected = (self.command_palette_selected + len - 1) % len;
                }
                self.invalidate();
                return;
            }
        }

        // Focused text input routing
        if self.focused_input != TextInputId::None {
            let outcome = match self.focused_input {
                TextInputId::AddressBar => self.address_input.handle_key(vk, mods),
                TextInputId::SearchBox => self.search_input.handle_key(vk, mods),
                TextInputId::InlineRename => self.rename_input.handle_key(vk, mods),
                TextInputId::CommandPalette => self.palette_input.handle_key(vk, mods),
                TextInputId::DialogInput => self.dialog_input.handle_key(vk, mods),
                TextInputId::None => TextKeyOutcome::Ignored,
            };
            match (self.focused_input, outcome) {
                (TextInputId::AddressBar, TextKeyOutcome::Submit) => {
                    let raw = self.address_input.text.trim().to_string();
                    self.pane_mut(pane).tab_mut().edit_path_mode = false;
                    self.focused_input = TextInputId::None;
                    if raw.eq_ignore_ascii_case("home") {
                        self.navigate_to_location(pane, TabLocation::Home);
                    } else if raw.eq_ignore_ascii_case("this pc") {
                        self.navigate_to_location(pane, TabLocation::ThisPc);
                    } else if !raw.is_empty() {
                        self.navigate_to(pane, PathBuf::from(raw));
                    }
                    return;
                }
                (TextInputId::SearchBox, TextKeyOutcome::Changed) => {
                    self.pane_mut(pane).tab_mut().filter_text = self.search_input.text.clone();
                    self.schedule_tab_search(pane, false);
                    return;
                }
                (TextInputId::SearchBox, TextKeyOutcome::Submit) => {
                    self.pane_mut(pane).tab_mut().filter_text = self.search_input.text.clone();
                    self.schedule_tab_search(pane, true);
                    return;
                }
                (TextInputId::InlineRename, TextKeyOutcome::Submit) => {
                    self.commit_inline_rename(pane);
                    return;
                }
                (TextInputId::CommandPalette, TextKeyOutcome::Changed) => {
                    self.command_palette_selected = 0;
                    self.invalidate();
                    return;
                }
                (TextInputId::CommandPalette, TextKeyOutcome::Submit) => {
                    if let Some((id, _, _)) = self
                        .filtered_palette_actions()
                        .get(self.command_palette_selected)
                        .copied()
                    {
                        self.run_palette_action(id);
                    }
                    return;
                }
                (TextInputId::DialogInput, TextKeyOutcome::Submit) => {
                    let name = self.dialog_input.text.trim().to_string();
                    if let Some(d) = self.dialog.take() {
                        self.focused_input = TextInputId::None;
                        if !name.is_empty() {
                            match d {
                                DialogKind::NewFolder { parent } => {
                                    self.run_new_folder(parent, name)
                                }
                                DialogKind::NewFile { parent } => self.run_new_file(parent, name),
                                other => self.dialog = Some(other),
                            }
                        }
                    }
                    return;
                }
                (_, TextKeyOutcome::Moved | TextKeyOutcome::Changed) => {
                    self.invalidate();
                    return;
                }
                _ => {}
            }
            if !mods.ctrl && !mods.alt {
                return;
            }
        }

        if self.dialog.is_some() || self.command_palette_open {
            return;
        }

        // Global shortcuts
        if mods.ctrl && vk == VK_K {
            self.open_command_palette();
            return;
        }
        if mods.ctrl && vk == VK_L {
            let d = self.pane(pane).tab().location.display_path();
            self.address_input.set_text(d);
            self.address_input.select_all();
            self.pane_mut(pane).tab_mut().edit_path_mode = true;
            self.focused_input = TextInputId::AddressBar;
            self.invalidate();
            return;
        }
        if mods.ctrl && vk == VK_F {
            self.focused_input = TextInputId::SearchBox;
            self.search_input.select_all();
            self.invalidate();
            return;
        }
        if vk == VK_F3 {
            self.toggle_dual_pane();
            return;
        }
        if vk == VK_F5 {
            self.refresh_pane(pane);
            return;
        }
        if mods.alt && vk == VK_P {
            self.toggle_preview();
            return;
        }
        if mods.alt && vk == VK_LEFT {
            self.go_back(pane);
            return;
        }
        if mods.alt && vk == VK_RIGHT {
            self.go_forward(pane);
            return;
        }
        if mods.ctrl && mods.shift && vk == VK_T {
            self.reopen_closed_tab();
            return;
        }
        if mods.ctrl && !mods.shift && !mods.alt && (VK_1..=VK_9).contains(&vk) {
            let num = (vk - VK_1) as usize;
            let count = self.pane(pane).tabs.len();
            let target = if num == 8 {
                count.saturating_sub(1)
            } else {
                num
            };
            self.switch_tab(pane, target);
            return;
        }
        if mods.ctrl && vk == VK_T {
            self.new_tab(pane);
            return;
        }
        if mods.ctrl && vk == VK_W {
            let idx = self.pane(pane).active_tab;
            self.close_tab(pane, idx);
            return;
        }
        if mods.ctrl && vk == VK_TAB {
            self.cycle_tab(pane);
            return;
        }
        if mods.ctrl && vk == VK_H {
            self.toggle_hidden();
            return;
        }
        if mods.ctrl && vk == VK_D {
            if let Some(d) = self.active_dir() {
                self.toggle_bookmark(d);
            }
            return;
        }
        if mods.ctrl && mods.shift && vk == VK_N {
            if let Some(parent) = self.active_dir() {
                self.open_dialog(DialogKind::NewFolder { parent });
            }
            return;
        }
        if mods.ctrl && !mods.shift && vk == VK_Z {
            self.undo();
            return;
        }
        if mods.ctrl && (vk == VK_Y || (mods.shift && vk == VK_Z)) {
            self.redo();
            return;
        }
        if mods.alt && vk == VK_RETURN {
            self.open_properties_selected(pane);
            return;
        }
        if vk == VK_F2 {
            self.start_inline_rename(pane);
            return;
        }
        if mods.ctrl && vk == VK_A {
            self.select_all(pane);
            return;
        }
        if mods.ctrl && vk == VK_C {
            self.copy_to_clipboard(ClipboardMode::Copy);
            return;
        }
        if mods.ctrl && vk == VK_X {
            self.copy_to_clipboard(ClipboardMode::Cut);
            return;
        }
        if mods.ctrl && vk == VK_V {
            if let Some(dest) = self.active_dir() {
                self.paste_clipboard(dest);
            }
            return;
        }
        if mods.shift && vk == VK_DELETE {
            let paths = self.pane(pane).tab().selected_paths_ordered();
            if !paths.is_empty() {
                self.request_permanent_delete_dialog(paths);
            }
            return;
        }
        if vk == VK_DELETE {
            let paths = self.pane(pane).tab().selected_paths_ordered();
            if !paths.is_empty() {
                self.request_trash_dialog(paths);
            }
            return;
        }
        if vk == VK_RETURN {
            self.open_selected(pane);
            return;
        }
        if vk == VK_BACK {
            self.go_up(pane);
            return;
        }
        if vk == VK_SPACE {
            let tab = self.pane_mut(pane).tab_mut();
            if let Some(row) = tab.focused_row {
                if let Some(path) = tab.active_entry_at(row).map(|e| e.path.clone()) {
                    if !tab.selected.remove(&path) {
                        tab.selected.insert(path);
                    }
                    tab.anchor_row = Some(row);
                }
            }
            self.invalidate();
            return;
        }

        let delta = match vk {
            VK_UP => Some(-1isize),
            VK_DOWN => Some(1),
            VK_PRIOR => Some(-12),
            VK_NEXT => Some(12),
            _ => None,
        };
        if let Some(step) = delta {
            self.move_selection_step(pane, step, mods);
        } else if vk == VK_HOME || vk == VK_END {
            let count = self.pane(pane).tab().active_item_count();
            if count > 0 {
                let target = if vk == VK_HOME { 0 } else { count - 1 };
                self.select_row_keyboard(pane, target, mods);
            }
        }
    }

    fn move_selection_step(&mut self, pane: PaneId, step: isize, mods: Modifiers) {
        let count = self.pane(pane).tab().active_item_count();
        if count == 0 {
            return;
        }
        let next = match self.pane(pane).tab().focused_row {
            Some(cur) => (cur as isize + step).clamp(0, (count - 1) as isize) as usize,
            None => 0,
        };
        self.select_row_keyboard(pane, next, mods);
    }

    fn select_row_keyboard(&mut self, pane: PaneId, next: usize, mods: Modifiers) {
        let tab = self.pane_mut(pane).tab_mut();
        tab.focused_row = Some(next);
        tab.scroll_to_row = Some(next);
        if mods.shift {
            let anchor = tab.anchor_row.unwrap_or(next);
            let lo = anchor.min(next);
            let hi = anchor.max(next);
            tab.selected.clear();
            for r in lo..=hi {
                if let Some(p) = tab.active_entry_at(r).map(|e| e.path.clone()) {
                    tab.selected.insert(p);
                }
            }
            tab.anchor_row = Some(anchor);
        } else if !mods.ctrl {
            tab.anchor_row = Some(next);
            tab.selected.clear();
            if let Some(p) = tab.active_entry_at(next).map(|e| e.path.clone()) {
                tab.selected.insert(p);
            }
        }
        self.invalidate();
    }

    pub fn on_char(&mut self, ch: char) {
        if ch.is_control() || self.mods.ctrl || self.mods.alt {
            return;
        }
        if self.focused_input != TextInputId::None {
            let out = match self.focused_input {
                TextInputId::AddressBar => self.address_input.handle_char(ch),
                TextInputId::SearchBox => self.search_input.handle_char(ch),
                TextInputId::InlineRename => self.rename_input.handle_char(ch),
                TextInputId::CommandPalette => self.palette_input.handle_char(ch),
                TextInputId::DialogInput => self.dialog_input.handle_char(ch),
                TextInputId::None => TextKeyOutcome::Ignored,
            };
            if out == TextKeyOutcome::Changed {
                match self.focused_input {
                    TextInputId::SearchBox => {
                        let p = self.active_pane;
                        self.pane_mut(p).tab_mut().filter_text = self.search_input.text.clone();
                        self.schedule_tab_search(p, false);
                    }
                    TextInputId::CommandPalette => self.command_palette_selected = 0,
                    _ => {}
                }
                self.invalidate();
            }
            return;
        }

        if self.dialog.is_some() || self.command_palette_open {
            return;
        }

        // Type-ahead quick jump (like Windows File Explorer)
        let cleaned: String = ch.to_lowercase().collect();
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
        let pane = self.active_pane;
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
                self.invalidate();
            }
        }
    }
}
