//! Core filesystem, caching, search, watching, preview, archive, clipboard, undo,
//! and safe file-ops engine for RDir.
//!
//! This crate intentionally has zero GUI dependencies so it stays fast, testable,
//! and reusable across frontends.

pub mod archive;
pub mod cache;
pub mod clipboard;
pub mod config;
pub mod drag_drop;
pub mod drives;
pub mod entry;
pub mod listing;
pub mod ops;
pub mod platform;
pub mod preview;
pub mod search;
pub mod shell_icon;
pub mod sizes;
pub mod undo;
pub mod watcher;

pub use archive::{compress_to_zip, extract_zip, reserve_unique_extract_dir};
pub use cache::DirCache;
#[cfg(windows)]
pub use clipboard::parse_hdrop_hglobal;
pub use clipboard::{
    clear_clipboard_files, get_clipboard_files, get_clipboard_text, has_clipboard_files,
    set_clipboard_files, set_clipboard_text, OsClipboardFiles, OsClipboardMode,
};
pub use config::{AppConfig, ViewMode};
pub use drag_drop::{
    is_cursor_outside_own_windows, is_primary_mouse_down, start_external_file_drag,
    start_external_file_drag_with_hwnd, ExternalDragOutcome,
};
pub use drives::{list_drives, DriveInfo, DriveKind};
pub use entry::{
    format_size, format_timestamp, natural_cmp, sanitize_display_name, sanitize_preview_text,
    sort_entries, EntryKind, FileCategory, FileEntry, SortKey, SortOrder,
};
pub use listing::{list_directory, list_subdirectories};
pub use ops::{
    copy_items, create_dir, create_file, deduplicate_selected_paths, delete_permanent,
    ensure_no_symlink_components, ensure_safe_dir_chain, find_conflicts, is_drive_root_path,
    is_protected_system_path, move_items, rename_item, same_path_ci, same_physical_file,
    to_extended_path, trash_items, trash_items_cancellable, unique_dest_path, unique_dest_path_os,
    validate_archive_segment, validate_entry_name, ConflictPolicy, OpResult, TransferProgress,
};
pub use platform::{
    allow_foreground_activation, copy_zone_identifier, ensure_motw_on_copy, expand_env_vars,
    harden_dll_search_order, has_internet_motw, is_dir_symlink, is_network_drive_path,
    is_removable_or_network_path, is_safe_address_uri, is_shortcut_ext, is_unc_path,
    normalize_shell_path, open_item, open_terminal_in, open_with_dialog, quick_access_dirs,
    resolve_shell_folder, resolve_symlink_target_is_unc, resolve_trusted_command_exe,
    run_address_bar_command, shortcut_has_remote_reference, split_address_command,
    trim_working_set, windows_fonts_dir, windows_system_dir, QuickAccess,
};
pub use preview::{
    decode_png_rgba, is_safe_local_regular_file, load_preview, load_thumbnail, PreviewData,
    ThumbnailData,
};
pub use search::{
    deduplicate_roots, is_content_indexed_dir, search_recursive, search_roots_bfs, ParsedQuery,
    SearchHit, SearchMatchKind,
};
pub use shell_icon::{
    is_fast_image_thumb_ext, is_per_file_icon_ext, is_shell_thumbnail_ext, is_thumbnail_ext,
    load_shell_icon, load_shell_thumbnail,
};
pub use sizes::calculate_dir_size;
pub use undo::{apply_undo, apply_undo_mode, UndoAction, UndoOutcome, UndoStack};
pub use watcher::DirWatcher;
