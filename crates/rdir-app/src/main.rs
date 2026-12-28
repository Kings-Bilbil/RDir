#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod d2d;
#[cfg(windows)]
mod geom;
#[cfg(windows)]
mod icons;
#[cfg(windows)]
mod menu;
#[cfg(windows)]
mod state;
#[cfg(windows)]
mod text_input;
#[cfg(windows)]
mod theme;
#[cfg(windows)]
mod ui_chrome;
#[cfg(windows)]
mod ui_sidebar;
#[cfg(windows)]
mod ui_views;
#[cfg(windows)]
mod win32;
#[cfg(windows)]
mod worker;

#[cfg(windows)]
fn main() {
    rdir_core::harden_dll_search_order();
    let initial_arg = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    let code = win32::run(initial_arg);
    if code != 0 {
        std::process::exit(code);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("RDir is Windows-only (Windows 10/11 64-bit).");
    std::process::exit(1);
}
