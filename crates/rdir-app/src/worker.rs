use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use crossbeam_channel::{bounded, unbounded, Sender};
use rdir_core::{
    calculate_dir_size, compress_to_zip, copy_items, delete_permanent, extract_zip, list_directory,
    list_drives, list_subdirectories, load_preview, load_shell_icon, load_thumbnail, move_items,
    open_item, open_with_dialog, search_roots_bfs, trash_items_cancellable, ConflictPolicy,
    DriveInfo, FileEntry, OpResult, PreviewData, SearchHit, SortKey, SortOrder, ThumbnailData,
    TransferProgress, UndoAction,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::state::PaneId;

pub const WM_APP_WORKER: u32 = WM_APP + 1;

/// Lightweight coalescing wakeup handle that posts a single `WM_APP_WORKER`
/// message to the Win32 UI thread so idle CPU stays at 0%.
#[derive(Clone)]
pub struct UiWakeup {
    hwnd: isize,
    pending: Arc<AtomicBool>,
}

impl UiWakeup {
    pub fn new(hwnd: isize) -> Self {
        Self {
            hwnd,
            pending: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn wake(&self) {
        if self.hwnd == 0 {
            return;
        }
        if self
            .pending
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
        {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(self.hwnd as *mut _)),
                    WM_APP_WORKER,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }

    pub fn clear_pending(&self) {
        self.pending.store(false, Ordering::Release);
    }
}

#[derive(Debug)]
pub enum IconLoadResult {
    Loaded(ThumbnailData),
    Failed,
    Busy,
}

#[derive(Debug)]
pub enum WorkerEvent {
    DirLoaded {
        pane: PaneId,
        tab_id: u64,
        seq: u64,
        path: PathBuf,
        entries: Result<Vec<FileEntry>, String>,
        elapsed_ms: f32,
        preserve_selection: bool,
    },
    DrivesLoaded(Vec<DriveInfo>),
    SubdirsLoaded {
        parent: PathBuf,
        subdirs: Vec<(String, PathBuf)>,
    },
    ThumbnailLoaded {
        path: PathBuf,
        result: IconLoadResult,
    },
    ShellIconLoaded {
        cache_key: String,
        large: bool,
        result: IconLoadResult,
    },
    FolderSizeComputed {
        pane: PaneId,
        tab_id: u64,
        path: PathBuf,
        size: Option<u64>,
    },
    PreviewLoaded {
        seq: u64,
        path: PathBuf,
        data: PreviewData,
    },
    SearchBatch {
        pane: PaneId,
        tab_id: u64,
        seq: u64,
        hits: Vec<SearchHit>,
    },
    SearchFinished {
        pane: PaneId,
        tab_id: u64,
        seq: u64,
        cancelled: bool,
    },
    OpProgress {
        task_id: u64,
        progress: TransferProgress,
    },
    OpFinished {
        task_id: u64,
        label: String,
        result: OpResult,
        refresh_dirs: Vec<PathBuf>,
        undo_action: Option<UndoAction>,
        clear_os_clipboard: bool,
    },
    OpenError {
        message: String,
    },
}

// --- Bounded worker pools to eliminate unbounded OS thread spawning ---

struct ThumbJob {
    tx: Sender<WorkerEvent>,
    wakeup: UiWakeup,
    path: PathBuf,
    max_dim: u32,
}

fn thumb_pool_tx() -> &'static Sender<ThumbJob> {
    static POOL: OnceLock<Sender<ThumbJob>> = OnceLock::new();
    POOL.get_or_init(|| {
        let (tx, rx) = bounded::<ThumbJob>(64);
        for _ in 0..2 {
            let rx_c = rx.clone();
            std::thread::spawn(move || {
                while let Ok(job) = rx_c.recv() {
                    let result =
                        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            load_thumbnail(&job.path, job.max_dim)
                        }))
                        .ok()
                        .flatten()
                        {
                            Some(d) => IconLoadResult::Loaded(d),
                            None => IconLoadResult::Failed,
                        };
                    let _ = job.tx.send(WorkerEvent::ThumbnailLoaded {
                        path: job.path,
                        result,
                    });
                    job.wakeup.wake();
                }
            });
        }
        tx
    })
}

struct ShellIconJob {
    tx: Sender<WorkerEvent>,
    wakeup: UiWakeup,
    cache_key: String,
    path: PathBuf,
    large: bool,
}

fn icon_pool_tx() -> &'static Sender<ShellIconJob> {
    static POOL: OnceLock<Sender<ShellIconJob>> = OnceLock::new();
    POOL.get_or_init(|| {
        let (tx, rx) = bounded::<ShellIconJob>(128);
        for _ in 0..2 {
            let rx_c = rx.clone();
            std::thread::spawn(move || {
                while let Ok(job) = rx_c.recv() {
                    let result =
                        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            load_shell_icon(&job.path, job.large)
                        }))
                        .ok()
                        .flatten()
                        {
                            Some(d) => IconLoadResult::Loaded(d),
                            None => IconLoadResult::Failed,
                        };
                    let _ = job.tx.send(WorkerEvent::ShellIconLoaded {
                        cache_key: job.cache_key,
                        large: job.large,
                        result,
                    });
                    job.wakeup.wake();
                }
            });
        }
        tx
    })
}

type OpJob = Box<dyn FnOnce() + Send + 'static>;

fn op_queue_tx() -> &'static Sender<OpJob> {
    static OP_QUEUE: OnceLock<Sender<OpJob>> = OnceLock::new();
    OP_QUEUE.get_or_init(|| {
        let (tx, rx) = unbounded::<OpJob>();
        std::thread::spawn(move || {
            while let Ok(job) = rx.recv() {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
            }
        });
        tx
    })
}

static DRIVES_LOADING: AtomicBool = AtomicBool::new(false);

pub struct ListDirRequest {
    pub pane: PaneId,
    pub tab_id: u64,
    pub seq: u64,
    pub path: PathBuf,
    pub show_hidden: bool,
    pub sort_key: SortKey,
    pub sort_order: SortOrder,
    pub preserve_selection: bool,
}

pub fn spawn_list_dir(tx: Sender<WorkerEvent>, wakeup: UiWakeup, req: ListDirRequest) {
    std::thread::spawn(move || {
        let start = Instant::now();
        let res = list_directory(&req.path, req.show_hidden, req.sort_key, req.sort_order)
            .map_err(|e| e.to_string());
        let elapsed_ms = start.elapsed().as_secs_f32() * 1000.0;
        let _ = tx.send(WorkerEvent::DirLoaded {
            pane: req.pane,
            tab_id: req.tab_id,
            seq: req.seq,
            path: req.path,
            entries: res,
            elapsed_ms,
            preserve_selection: req.preserve_selection,
        });
        wakeup.wake();
    });
}

pub fn spawn_list_drives(tx: Sender<WorkerEvent>, wakeup: UiWakeup) {
    if DRIVES_LOADING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    std::thread::spawn(move || {
        let drives = list_drives();
        DRIVES_LOADING.store(false, Ordering::Release);
        let _ = tx.send(WorkerEvent::DrivesLoaded(drives));
        wakeup.wake();
    });
}

pub fn spawn_list_subdirs(
    tx: Sender<WorkerEvent>,
    wakeup: UiWakeup,
    parent: PathBuf,
    show_hidden: bool,
) {
    std::thread::spawn(move || {
        let subdirs = list_subdirectories(&parent, show_hidden).unwrap_or_default();
        let _ = tx.send(WorkerEvent::SubdirsLoaded { parent, subdirs });
        wakeup.wake();
    });
}

pub fn spawn_thumbnail(tx: Sender<WorkerEvent>, wakeup: UiWakeup, path: PathBuf, max_dim: u32) {
    let fallback_tx = tx.clone();
    let fallback_path = path.clone();
    if thumb_pool_tx()
        .try_send(ThumbJob {
            tx,
            wakeup,
            path,
            max_dim,
        })
        .is_err()
    {
        let _ = fallback_tx.send(WorkerEvent::ThumbnailLoaded {
            path: fallback_path,
            result: IconLoadResult::Busy,
        });
    }
}

pub fn spawn_shell_icon(
    tx: Sender<WorkerEvent>,
    wakeup: UiWakeup,
    cache_key: String,
    path: PathBuf,
    large: bool,
) {
    let fallback_tx = tx.clone();
    let fallback_key = cache_key.clone();
    if icon_pool_tx()
        .try_send(ShellIconJob {
            tx,
            wakeup,
            cache_key,
            path,
            large,
        })
        .is_err()
    {
        let _ = fallback_tx.send(WorkerEvent::ShellIconLoaded {
            cache_key: fallback_key,
            large,
            result: IconLoadResult::Busy,
        });
    }
}

pub fn spawn_folder_size(
    tx: Sender<WorkerEvent>,
    wakeup: UiWakeup,
    pane: PaneId,
    tab_id: u64,
    path: PathBuf,
    cancel: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let size = calculate_dir_size(&path, &cancel);
        let _ = tx.send(WorkerEvent::FolderSizeComputed {
            pane,
            tab_id,
            path,
            size,
        });
        wakeup.wake();
    });
}

pub fn spawn_preview(tx: Sender<WorkerEvent>, wakeup: UiWakeup, seq: u64, path: PathBuf) {
    std::thread::spawn(move || {
        let data = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load_preview(&path)))
            .unwrap_or_else(|_| PreviewData::Error(String::from("Preview crashed on this file")));
        let _ = tx.send(WorkerEvent::PreviewLoaded { seq, path, data });
        wakeup.wake();
    });
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_search(
    tx: Sender<WorkerEvent>,
    wakeup: UiWakeup,
    pane: PaneId,
    tab_id: u64,
    seq: u64,
    roots: Vec<PathBuf>,
    query: String,
    include_hidden: bool,
    cancel: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        use std::sync::Mutex;
        use std::time::Duration;

        let buf = Arc::new(Mutex::new((
            Vec::<SearchHit>::with_capacity(24),
            Instant::now(),
            0usize,
        )));
        let buf_cb = Arc::clone(&buf);
        let tx_hits = tx.clone();
        let wakeup_hits = wakeup.clone();

        search_roots_bfs(
            &roots,
            &query,
            include_hidden,
            2_000,
            Arc::clone(&cancel),
            move |hit| {
                let flush = {
                    let mut guard = buf_cb.lock().unwrap_or_else(|e| e.into_inner());
                    guard.0.push(hit);
                    guard.2 += 1;
                    if guard.2 <= 32
                        || guard.0.len() >= 24
                        || guard.1.elapsed() >= Duration::from_millis(35)
                    {
                        guard.1 = Instant::now();
                        Some(std::mem::take(&mut guard.0))
                    } else {
                        None
                    }
                };
                if let Some(hits) = flush {
                    let _ = tx_hits.send(WorkerEvent::SearchBatch {
                        pane,
                        tab_id,
                        seq,
                        hits,
                    });
                    wakeup_hits.wake();
                }
            },
        );

        let leftover = {
            let mut guard = buf.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut guard.0)
        };
        if !leftover.is_empty() {
            let _ = tx.send(WorkerEvent::SearchBatch {
                pane,
                tab_id,
                seq,
                hits: leftover,
            });
        }
        let cancelled = cancel.load(Ordering::Relaxed);
        let _ = tx.send(WorkerEvent::SearchFinished {
            pane,
            tab_id,
            seq,
            cancelled,
        });
        wakeup.wake();
    });
}

pub fn spawn_copy(
    tx: Sender<WorkerEvent>,
    wakeup: UiWakeup,
    task_id: u64,
    sources: Vec<PathBuf>,
    dest_dir: PathBuf,
    policy: ConflictPolicy,
    cancel: Arc<AtomicBool>,
) {
    let label = format!("Copying {} item(s)", sources.len());
    let refresh_dirs = vec![dest_dir.clone()];
    let _ = op_queue_tx().send(Box::new(move || {
        let tx_prog = tx.clone();
        let wakeup_prog = wakeup.clone();
        let mut last_emit = Instant::now();
        let result = copy_items(&sources, &dest_dir, policy, &cancel, |progress| {
            if last_emit.elapsed().as_millis() >= 60 {
                last_emit = Instant::now();
                let _ = tx_prog.send(WorkerEvent::OpProgress { task_id, progress });
                wakeup_prog.wake();
            }
        });
        let created_paths: Vec<PathBuf> = result
            .moved_or_created
            .iter()
            .map(|(_, dst)| dst)
            .filter(|dst| !result.overwritten_targets.contains(dst))
            .cloned()
            .collect();
        let undo_action = if !result.cancelled && !created_paths.is_empty() {
            Some(UndoAction::Created {
                paths: created_paths,
            })
        } else {
            None
        };
        let _ = tx.send(WorkerEvent::OpFinished {
            task_id,
            label,
            result,
            refresh_dirs,
            undo_action,
            clear_os_clipboard: false,
        });
        wakeup.wake();
    }));
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_move(
    tx: Sender<WorkerEvent>,
    wakeup: UiWakeup,
    task_id: u64,
    sources: Vec<PathBuf>,
    dest_dir: PathBuf,
    policy: ConflictPolicy,
    cancel: Arc<AtomicBool>,
    from_os_cut: bool,
) {
    let label = format!("Moving {} item(s)", sources.len());
    let mut refresh_dirs: Vec<PathBuf> = sources
        .iter()
        .filter_map(|p| p.parent().map(|pp| pp.to_path_buf()))
        .collect();
    refresh_dirs.push(dest_dir.clone());
    refresh_dirs.sort();
    refresh_dirs.dedup();

    let _ = op_queue_tx().send(Box::new(move || {
        let tx_prog = tx.clone();
        let wakeup_prog = wakeup.clone();
        let mut last_emit = Instant::now();
        let result = move_items(&sources, &dest_dir, policy, &cancel, |progress| {
            if last_emit.elapsed().as_millis() >= 60 {
                last_emit = Instant::now();
                let _ = tx_prog.send(WorkerEvent::OpProgress { task_id, progress });
                wakeup_prog.wake();
            }
        });
        let clear_os_clipboard = from_os_cut && !result.cancelled && result.errors.is_empty();
        let undo_action = if !result.cancelled && !result.moved_or_created.is_empty() {
            Some(UndoAction::Move {
                pairs: result.moved_or_created.clone(),
            })
        } else {
            None
        };
        let _ = tx.send(WorkerEvent::OpFinished {
            task_id,
            label,
            result,
            refresh_dirs,
            undo_action,
            clear_os_clipboard,
        });
        wakeup.wake();
    }));
}

pub fn spawn_trash(
    tx: Sender<WorkerEvent>,
    wakeup: UiWakeup,
    task_id: u64,
    paths: Vec<PathBuf>,
    cancel: Arc<AtomicBool>,
) {
    let label = format!("Moving {} item(s) to Recycle Bin", paths.len());
    let mut refresh_dirs: Vec<PathBuf> = paths
        .iter()
        .filter_map(|p| p.parent().map(|pp| pp.to_path_buf()))
        .collect();
    refresh_dirs.sort();
    refresh_dirs.dedup();

    let _ = op_queue_tx().send(Box::new(move || {
        let tx_prog = tx.clone();
        let wakeup_prog = wakeup.clone();
        let mut last_emit = Instant::now();
        let result = trash_items_cancellable(&paths, &cancel, |progress| {
            if last_emit.elapsed().as_millis() >= 60 {
                last_emit = Instant::now();
                let _ = tx_prog.send(WorkerEvent::OpProgress { task_id, progress });
                wakeup_prog.wake();
            }
        });
        let trashed_paths: Vec<PathBuf> = result
            .moved_or_created
            .iter()
            .map(|(p, _)| p.clone())
            .collect();
        let undo_action = if !trashed_paths.is_empty() {
            Some(UndoAction::Trashed {
                paths: trashed_paths,
            })
        } else {
            None
        };
        let _ = tx.send(WorkerEvent::OpFinished {
            task_id,
            label,
            result,
            refresh_dirs,
            undo_action,
            clear_os_clipboard: false,
        });
        wakeup.wake();
    }));
}

pub fn spawn_delete_permanent(
    tx: Sender<WorkerEvent>,
    wakeup: UiWakeup,
    task_id: u64,
    paths: Vec<PathBuf>,
    cancel: Arc<AtomicBool>,
) {
    let label = format!("Deleting {} item(s) permanently", paths.len());
    let mut refresh_dirs: Vec<PathBuf> = paths
        .iter()
        .filter_map(|p| p.parent().map(|pp| pp.to_path_buf()))
        .collect();
    refresh_dirs.sort();
    refresh_dirs.dedup();

    let _ = op_queue_tx().send(Box::new(move || {
        let tx_prog = tx.clone();
        let wakeup_prog = wakeup.clone();
        let mut last_emit = Instant::now();
        let result = delete_permanent(&paths, &cancel, |progress| {
            if last_emit.elapsed().as_millis() >= 60 {
                last_emit = Instant::now();
                let _ = tx_prog.send(WorkerEvent::OpProgress { task_id, progress });
                wakeup_prog.wake();
            }
        });
        let _ = tx.send(WorkerEvent::OpFinished {
            task_id,
            label,
            result,
            refresh_dirs,
            undo_action: None,
            clear_os_clipboard: false,
        });
        wakeup.wake();
    }));
}

pub fn spawn_compress_zip(
    tx: Sender<WorkerEvent>,
    wakeup: UiWakeup,
    task_id: u64,
    sources: Vec<PathBuf>,
    dest_zip: PathBuf,
    cancel: Arc<AtomicBool>,
) {
    let label = format!(
        "Compressing to {}",
        dest_zip
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| String::from("archive.zip"))
    );
    let refresh_dirs = dest_zip
        .parent()
        .map(|p| vec![p.to_path_buf()])
        .unwrap_or_default();

    let _ = op_queue_tx().send(Box::new(move || {
        let tx_prog = tx.clone();
        let wakeup_prog = wakeup.clone();
        let mut last_emit = Instant::now();
        let result = compress_to_zip(&sources, &dest_zip, &cancel, |progress| {
            if last_emit.elapsed().as_millis() >= 60 {
                last_emit = Instant::now();
                let _ = tx_prog.send(WorkerEvent::OpProgress { task_id, progress });
                wakeup_prog.wake();
            }
        });
        let undo_action = if !result.cancelled && result.errors.is_empty() {
            Some(UndoAction::Created {
                paths: vec![dest_zip],
            })
        } else {
            None
        };
        let _ = tx.send(WorkerEvent::OpFinished {
            task_id,
            label,
            result,
            refresh_dirs,
            undo_action,
            clear_os_clipboard: false,
        });
        wakeup.wake();
    }));
}

pub fn spawn_extract_zip(
    tx: Sender<WorkerEvent>,
    wakeup: UiWakeup,
    task_id: u64,
    zip_path: PathBuf,
    dest_dir: PathBuf,
    cancel: Arc<AtomicBool>,
) {
    let label = format!(
        "Extracting {}",
        zip_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| String::from("archive.zip"))
    );
    let refresh_dirs = dest_dir
        .parent()
        .map(|p| vec![p.to_path_buf()])
        .unwrap_or_default();

    let _ = op_queue_tx().send(Box::new(move || {
        let tx_prog = tx.clone();
        let wakeup_prog = wakeup.clone();
        let mut last_emit = Instant::now();
        let result = extract_zip(&zip_path, &dest_dir, &cancel, |progress| {
            if last_emit.elapsed().as_millis() >= 60 {
                last_emit = Instant::now();
                let _ = tx_prog.send(WorkerEvent::OpProgress { task_id, progress });
                wakeup_prog.wake();
            }
        });
        let undo_action = if !result.cancelled && result.errors.is_empty() {
            Some(UndoAction::Created {
                paths: vec![dest_dir],
            })
        } else {
            None
        };
        let _ = tx.send(WorkerEvent::OpFinished {
            task_id,
            label,
            result,
            refresh_dirs,
            undo_action,
            clear_os_clipboard: false,
        });
        wakeup.wake();
    }));
}

pub fn spawn_open_item(tx: Sender<WorkerEvent>, wakeup: UiWakeup, path: PathBuf) {
    std::thread::spawn(move || {
        if let Err(e) = open_item(&path) {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            let _ = tx.send(WorkerEvent::OpenError {
                message: format!("Cannot open '{name}': {e}"),
            });
            wakeup.wake();
        }
    });
}

pub fn spawn_open_with_dialog(tx: Sender<WorkerEvent>, wakeup: UiWakeup, path: PathBuf) {
    std::thread::spawn(move || {
        if let Err(e) = open_with_dialog(&path) {
            let _ = tx.send(WorkerEvent::OpenError {
                message: format!("Cannot open dialog: {e}"),
            });
            wakeup.wake();
        }
    });
}
