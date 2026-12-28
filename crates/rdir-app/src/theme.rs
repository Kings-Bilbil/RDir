use crate::geom::Color;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg_titlebar: Color,
    pub bg_tab_active: Color,
    pub bg_tab_hover: Color,
    pub bg_nav_bar: Color,
    pub bg_command_bar: Color,
    pub bg_sidebar: Color,
    pub bg_content: Color,
    pub bg_address_box: Color,
    pub bg_address_hover: Color,
    pub bg_status_bar: Color,
    pub bg_card: Color,
    pub bg_card_hover: Color,
    pub bg_row_hover: Color,
    pub bg_row_selected: Color,
    pub bg_row_selected_border: Color,
    pub bg_menu: Color,
    pub bg_pill_hover: Color,
    pub border: Color,
    pub border_subtle: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub text_disabled: Color,
    pub accent: Color,
    pub accent_soft: Color,
    pub danger: Color,
    pub close_hover: Color,
    pub folder_back: Color,
    pub folder_front: Color,
    pub folder_highlight: Color,
    pub bar_track: Color,
    pub drive_bar_ok: Color,
    pub drive_bar_full: Color,
}

impl Palette {
    /// Windows 11 24H2 File Explorer Dark Mode palette.
    pub fn dark() -> Self {
        Self {
            bg_titlebar: Color::rgb(32, 32, 32),
            bg_tab_active: Color::rgb(44, 44, 44),
            bg_tab_hover: Color::rgb(40, 40, 40),
            bg_nav_bar: Color::rgb(44, 44, 44),
            bg_command_bar: Color::rgb(32, 32, 32),
            bg_sidebar: Color::rgb(28, 28, 28),
            bg_content: Color::rgb(25, 25, 25),
            bg_address_box: Color::rgb(54, 54, 54),
            bg_address_hover: Color::rgb(70, 70, 70),
            bg_status_bar: Color::rgb(28, 28, 28),
            bg_card: Color::rgb(36, 36, 36),
            bg_card_hover: Color::rgb(46, 46, 46),
            bg_row_hover: Color::rgb(42, 42, 42),
            bg_row_selected: Color::rgb(45, 64, 84),
            bg_row_selected_border: Color::rgb(76, 152, 224),
            bg_menu: Color::rgb(44, 44, 44),
            bg_pill_hover: Color::rgb(56, 56, 56),
            border: Color::rgb(52, 52, 52),
            border_subtle: Color::rgb(40, 40, 40),
            text_primary: Color::rgb(245, 245, 245),
            text_secondary: Color::rgb(196, 196, 196),
            text_muted: Color::rgb(142, 142, 142),
            text_disabled: Color::rgb(96, 96, 96),
            accent: Color::rgb(96, 205, 255),
            accent_soft: Color::rgba(96, 205, 255, 36),
            danger: Color::rgb(255, 110, 108),
            close_hover: Color::rgb(196, 43, 28),
            folder_back: Color::rgb(213, 154, 41),
            folder_front: Color::rgb(247, 205, 82),
            folder_highlight: Color::rgb(253, 229, 138),
            bar_track: Color::rgb(58, 58, 58),
            drive_bar_ok: Color::rgb(38, 160, 218),
            drive_bar_full: Color::rgb(218, 46, 46),
        }
    }

    /// Windows 11 24H2 File Explorer Light Mode palette.
    pub fn light() -> Self {
        Self {
            bg_titlebar: Color::rgb(233, 237, 243),
            bg_tab_active: Color::rgb(249, 250, 252),
            bg_tab_hover: Color::rgb(222, 228, 237),
            bg_nav_bar: Color::rgb(249, 250, 252),
            bg_command_bar: Color::rgb(244, 246, 249),
            bg_sidebar: Color::rgb(243, 243, 243),
            bg_content: Color::rgb(255, 255, 255),
            bg_address_box: Color::rgb(255, 255, 255),
            bg_address_hover: Color::rgb(236, 240, 246),
            bg_status_bar: Color::rgb(243, 243, 243),
            bg_card: Color::rgb(248, 249, 251),
            bg_card_hover: Color::rgb(237, 242, 249),
            bg_row_hover: Color::rgb(241, 245, 250),
            bg_row_selected: Color::rgb(224, 240, 255),
            bg_row_selected_border: Color::rgb(120, 180, 238),
            bg_menu: Color::rgb(249, 249, 249),
            bg_pill_hover: Color::rgb(232, 236, 242),
            border: Color::rgb(226, 226, 226),
            border_subtle: Color::rgb(238, 238, 238),
            text_primary: Color::rgb(26, 26, 26),
            text_secondary: Color::rgb(92, 92, 92),
            text_muted: Color::rgb(126, 126, 126),
            text_disabled: Color::rgb(172, 172, 172),
            accent: Color::rgb(0, 103, 192),
            accent_soft: Color::rgba(0, 103, 192, 26),
            danger: Color::rgb(196, 43, 28),
            close_hover: Color::rgb(196, 43, 28),
            folder_back: Color::rgb(206, 146, 36),
            folder_front: Color::rgb(247, 202, 74),
            folder_highlight: Color::rgb(254, 230, 142),
            bar_track: Color::rgb(224, 224, 224),
            drive_bar_ok: Color::rgb(38, 160, 218),
            drive_bar_full: Color::rgb(218, 46, 46),
        }
    }

    pub fn for_mode(dark_mode: bool) -> Self {
        if dark_mode {
            Self::dark()
        } else {
            Self::light()
        }
    }

    pub fn is_dark(&self) -> bool {
        self.bg_content.r < 128
    }
}
