use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke,
    TextStyle, Visuals,
};

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg_titlebar: Color32,
    pub bg_tab_active: Color32,
    pub bg_tab_hover: Color32,
    pub bg_nav_bar: Color32,
    pub bg_command_bar: Color32,
    pub bg_sidebar: Color32,
    pub bg_content: Color32,
    pub bg_address_box: Color32,
    pub bg_address_hover: Color32,
    pub bg_status_bar: Color32,
    pub bg_card: Color32,
    pub bg_card_hover: Color32,
    pub bg_row_hover: Color32,
    pub bg_row_selected: Color32,
    pub bg_row_selected_border: Color32,
    pub bg_menu: Color32,
    pub bg_pill_hover: Color32,
    pub border: Color32,
    pub border_subtle: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub text_disabled: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub danger: Color32,
    pub close_hover: Color32,
    pub folder_back: Color32,
    pub folder_front: Color32,
    pub folder_highlight: Color32,
    pub bar_track: Color32,
    pub drive_bar_ok: Color32,
    pub drive_bar_full: Color32,
}

impl Palette {
    /// Windows 11 24H2 File Explorer Dark Mode palette.
    pub fn dark() -> Self {
        Self {
            bg_titlebar: Color32::from_rgb(32, 32, 32),
            bg_tab_active: Color32::from_rgb(44, 44, 44),
            bg_tab_hover: Color32::from_rgb(40, 40, 40),
            bg_nav_bar: Color32::from_rgb(44, 44, 44),
            bg_command_bar: Color32::from_rgb(32, 32, 32),
            bg_sidebar: Color32::from_rgb(28, 28, 28),
            bg_content: Color32::from_rgb(25, 25, 25),
            bg_address_box: Color32::from_rgb(54, 54, 54),
            bg_address_hover: Color32::from_rgb(70, 70, 70),
            bg_status_bar: Color32::from_rgb(28, 28, 28),
            bg_card: Color32::from_rgb(36, 36, 36),
            bg_card_hover: Color32::from_rgb(46, 46, 46),
            bg_row_hover: Color32::from_rgb(42, 42, 42),
            bg_row_selected: Color32::from_rgb(45, 64, 84),
            bg_row_selected_border: Color32::from_rgb(76, 152, 224),
            bg_menu: Color32::from_rgb(44, 44, 44),
            bg_pill_hover: Color32::from_rgb(56, 56, 56),
            border: Color32::from_rgb(52, 52, 52),
            border_subtle: Color32::from_rgb(40, 40, 40),
            text_primary: Color32::from_rgb(245, 245, 245),
            text_secondary: Color32::from_rgb(196, 196, 196),
            text_muted: Color32::from_rgb(142, 142, 142),
            text_disabled: Color32::from_rgb(96, 96, 96),
            accent: Color32::from_rgb(96, 205, 255),
            accent_soft: Color32::from_rgba_unmultiplied(96, 205, 255, 36),
            danger: Color32::from_rgb(255, 110, 108),
            close_hover: Color32::from_rgb(196, 43, 28),
            folder_back: Color32::from_rgb(213, 154, 41),
            folder_front: Color32::from_rgb(247, 205, 82),
            folder_highlight: Color32::from_rgb(253, 229, 138),
            bar_track: Color32::from_rgb(58, 58, 58),
            drive_bar_ok: Color32::from_rgb(38, 160, 218),
            drive_bar_full: Color32::from_rgb(218, 46, 46),
        }
    }

    /// Windows 11 24H2 File Explorer Light Mode palette.
    pub fn light() -> Self {
        Self {
            bg_titlebar: Color32::from_rgb(233, 237, 243),
            bg_tab_active: Color32::from_rgb(249, 250, 252),
            bg_tab_hover: Color32::from_rgb(222, 228, 237),
            bg_nav_bar: Color32::from_rgb(249, 250, 252),
            bg_command_bar: Color32::from_rgb(244, 246, 249),
            bg_sidebar: Color32::from_rgb(243, 243, 243),
            bg_content: Color32::from_rgb(255, 255, 255),
            bg_address_box: Color32::from_rgb(255, 255, 255),
            bg_address_hover: Color32::from_rgb(236, 240, 246),
            bg_status_bar: Color32::from_rgb(243, 243, 243),
            bg_card: Color32::from_rgb(248, 249, 251),
            bg_card_hover: Color32::from_rgb(237, 242, 249),
            bg_row_hover: Color32::from_rgb(241, 245, 250),
            bg_row_selected: Color32::from_rgb(224, 240, 255),
            bg_row_selected_border: Color32::from_rgb(120, 180, 238),
            bg_menu: Color32::from_rgb(249, 249, 249),
            bg_pill_hover: Color32::from_rgb(232, 236, 242),
            border: Color32::from_rgb(226, 226, 226),
            border_subtle: Color32::from_rgb(238, 238, 238),
            text_primary: Color32::from_rgb(26, 26, 26),
            text_secondary: Color32::from_rgb(92, 92, 92),
            text_muted: Color32::from_rgb(126, 126, 126),
            text_disabled: Color32::from_rgb(172, 172, 172),
            accent: Color32::from_rgb(0, 103, 192),
            accent_soft: Color32::from_rgba_unmultiplied(0, 103, 192, 26),
            danger: Color32::from_rgb(196, 43, 28),
            close_hover: Color32::from_rgb(196, 43, 28),
            folder_back: Color32::from_rgb(206, 146, 36),
            folder_front: Color32::from_rgb(247, 202, 74),
            folder_highlight: Color32::from_rgb(254, 230, 142),
            bar_track: Color32::from_rgb(224, 224, 224),
            drive_bar_ok: Color32::from_rgb(38, 160, 218),
            drive_bar_full: Color32::from_rgb(218, 46, 46),
        }
    }

    pub fn for_mode(dark_mode: bool) -> Self {
        if dark_mode {
            Self::dark()
        } else {
            Self::light()
        }
    }
}

/// Loads Windows Segoe UI Variable (Win11) or Segoe UI (Win10+) directly from
/// the user's OS at runtime so we stay 100% open-source safe and lightweight.
pub fn install_system_fonts(ctx: &egui::Context) {
    #[cfg(windows)]
    {
        let fonts_dir = rdir_core::windows_fonts_dir();
        let candidates = [
            fonts_dir.join("SegUIVar.ttf"),
            fonts_dir.join("segoeui.ttf"),
        ];
        for path in candidates {
            if let Ok(bytes) = std::fs::read(&path) {
                let mut fonts = FontDefinitions::default();
                fonts
                    .font_data
                    .insert("segoe_ui".to_owned(), Arc::new(FontData::from_owned(bytes)));
                if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
                    prop.insert(0, "segoe_ui".to_owned());
                }
                ctx.set_fonts(fonts);
                return;
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = ctx;
    }
}

pub fn apply_theme(ctx: &egui::Context, dark_mode: bool) {
    let p = Palette::for_mode(dark_mode);
    let mut visuals = if dark_mode {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.panel_fill = p.bg_content;
    visuals.window_fill = p.bg_menu;
    visuals.window_stroke = Stroke::new(1.0, p.border);
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.extreme_bg_color = p.bg_address_box;
    visuals.faint_bg_color = p.bg_card;
    visuals.selection.bg_fill = p.bg_row_selected;
    visuals.selection.stroke = Stroke::new(1.0, p.accent);
    visuals.popup_shadow = egui::Shadow {
        offset: [0, 6],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(if dark_mode { 110 } else { 42 }),
    };
    visuals.window_shadow = visuals.popup_shadow;

    visuals.widgets.noninteractive.bg_fill = p.bg_menu;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(4);

    visuals.widgets.inactive.bg_fill = p.bg_card;
    visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    visuals.widgets.inactive.corner_radius = CornerRadius::same(4);

    visuals.widgets.hovered.bg_fill = p.bg_pill_hover;
    visuals.widgets.hovered.weak_bg_fill = p.bg_row_hover;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, p.border);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(4);

    visuals.widgets.active.bg_fill = p.bg_row_selected;
    visuals.widgets.active.weak_bg_fill = p.bg_row_selected;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    visuals.widgets.active.corner_radius = CornerRadius::same(4);

    visuals.widgets.open.bg_fill = p.bg_pill_hover;
    visuals.widgets.open.weak_bg_fill = p.bg_row_hover;
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, p.border);
    visuals.widgets.open.corner_radius = CornerRadius::same(4);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.global_style()).clone();
    style.spacing.item_spacing = egui::vec2(6.0, 4.0);
    style.spacing.button_padding = egui::vec2(8.0, 4.0);
    style.spacing.window_margin = Margin::same(12);
    style.spacing.menu_margin = Margin::same(6);
    style.spacing.scroll.bar_width = 6.0;
    style.spacing.scroll.bar_inner_margin = 2.0;

    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(12.5));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::proportional(12.5));
    style
        .text_styles
        .insert(TextStyle::Small, FontId::proportional(11.5));
    style
        .text_styles
        .insert(TextStyle::Monospace, FontId::monospace(12.0));
    style
        .text_styles
        .insert(TextStyle::Heading, FontId::proportional(14.5));

    ctx.set_global_style(style);
}
