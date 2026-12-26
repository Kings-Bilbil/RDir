#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod chrome;
mod icons;
mod sidebar;
mod state;
mod theme;
mod views;
mod worker;

use app::RDirApp;

fn main() -> eframe::Result<()> {
    rdir_core::harden_dll_search_order();
    let initial_arg = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    let icon = icons::build_app_icon();
    let cfg = rdir_core::AppConfig::load();
    let win_w = cfg.window_width.clamp(780.0, 2400.0);
    let win_h = cfg.window_height.clamp(440.0, 1400.0);

    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Home - RDir")
            .with_decorations(false)
            .with_inner_size([win_w, win_h])
            .with_min_inner_size([780.0, 440.0])
            .with_icon(icon)
            .with_drag_and_drop(true),
        ..Default::default()
    };

    #[cfg(windows)]
    {
        use eframe::wgpu;
        let mut wgpu_cfg = eframe::WgpuConfiguration::default()
            .with_surface_config(eframe::SurfaceConfig::LOW_LATENCY);
        let mut setup = eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle();
        setup.power_preference = wgpu::PowerPreference::LowPower;
        setup.instance_descriptor.backends = wgpu::Backends::DX12;
        setup
            .instance_descriptor
            .backend_options
            .dx12
            .shader_compiler = wgpu::Dx12Compiler::Fxc;
        setup.device_descriptor = std::sync::Arc::new(|_adapter| wgpu::DeviceDescriptor {
            label: Some("rdir dx12 device"),
            required_limits: wgpu::Limits {
                max_texture_dimension_2d: 8192,
                ..wgpu::Limits::default()
            },
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        });
        wgpu_cfg.wgpu_setup = eframe::egui_wgpu::WgpuSetup::CreateNew(setup);
        options.wgpu_options = wgpu_cfg;
    }

    eframe::run_native(
        "RDir",
        options,
        Box::new(move |cc| Ok(Box::new(RDirApp::new(cc, initial_arg)))),
    )
}
