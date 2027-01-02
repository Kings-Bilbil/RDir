use std::path::PathBuf;

use rdir_core::{FileEntry, SortKey, SortOrder, ViewMode};

use crate::d2d::D2dRenderer;
use crate::geom::{Color, Pt, Rect, TextAlign, TextStyle};
use crate::icons::{paint_ui_icon, UiIcon};
use crate::state::{PaneId, TabLocation};
use crate::theme::Palette;

#[derive(Debug, Clone)]
pub enum MenuAction {
    // Tab menu
    TabNew,
    TabDuplicate(usize),
    TabReopenClosed,
    TabClose(usize),
    TabCloseOthers(usize),
    // Command bar: New
    NewFolder(PathBuf),
    NewFile(PathBuf),
    OpenTerminal(PathBuf),
    // Command bar: Sort
    SetSort(SortKey),
    SetSortOrder(SortOrder),
    // Command bar: View
    SetViewMode(ViewMode),
    ToggleHidden,
    ToggleDualPane,
    TogglePreview,
    // Command bar: More
    Undo,
    Redo,
    OpenPalette,
    OpenRecursiveSearch,
    SelectAll(PaneId),
    PropertiesSelected(PaneId),
    ToggleTheme,
    OpenAbout,
    // Entry / background context menu
    NavigateTo(TabLocation),
    OpenEntry(PaneId, FileEntry),
    OpenInNewTab(PaneId, PathBuf),
    CalcFolderSize(PaneId, PathBuf),
    ToggleBookmark(PathBuf),
    OpenWith(PathBuf),
    ExtractZip(PathBuf),
    CutPaths(Vec<PathBuf>),
    CopyPaths(Vec<PathBuf>),
    PasteInto(PathBuf),
    CopyText(String),
    StartRename(PaneId, PathBuf),
    CompressZip(Vec<PathBuf>, PathBuf),
    TrashPaths(Vec<PathBuf>),
    PermDeletePaths(Vec<PathBuf>),
    OpenProperties(FileEntry, Option<u64>),
    RefreshPane(PaneId),
}

#[derive(Debug, Clone)]
pub enum MenuItem {
    Item {
        label: String,
        shortcut: String,
        checked: bool,
        danger: bool,
        enabled: bool,
        action: Box<MenuAction>,
    },
    Separator,
}

impl MenuItem {
    pub fn item(
        label: impl Into<String>,
        shortcut: impl Into<String>,
        checked: bool,
        action: MenuAction,
    ) -> Self {
        Self::Item {
            label: label.into(),
            shortcut: shortcut.into(),
            checked,
            danger: false,
            enabled: true,
            action: Box::new(action),
        }
    }

    pub fn danger(
        label: impl Into<String>,
        shortcut: impl Into<String>,
        action: MenuAction,
    ) -> Self {
        Self::Item {
            label: label.into(),
            shortcut: shortcut.into(),
            checked: false,
            danger: true,
            enabled: true,
            action: Box::new(action),
        }
    }
}

pub struct PopupMenuState {
    pub anchor: Pt,
    pub min_width: f32,
    pub items: Vec<MenuItem>,
    pub hovered: Option<usize>,
}

const ITEM_H: f32 = 28.0;
const SEP_H: f32 = 9.0;
const PAD_X: f32 = 6.0;
const PAD_Y: f32 = 6.0;

impl PopupMenuState {
    pub fn new(anchor: Pt, min_width: f32, items: Vec<MenuItem>) -> Self {
        Self {
            anchor,
            min_width,
            items,
            hovered: None,
        }
    }

    pub fn compute_rect(&self, win_w: f32, win_h: f32) -> Rect {
        let mut h = PAD_Y * 2.0;
        for item in &self.items {
            h += match item {
                MenuItem::Item { .. } => ITEM_H,
                MenuItem::Separator => SEP_H,
            };
        }
        let w = self.min_width.max(160.0).min((win_w - 16.0).max(160.0));
        let mut x = self.anchor.x;
        let mut y = self.anchor.y;
        if x + w > win_w - 6.0 {
            x = (win_w - w - 6.0).max(6.0);
        }
        if y + h > win_h - 6.0 {
            y = (self.anchor.y - h).max(6.0).min((win_h - h - 6.0).max(6.0));
        }
        Rect::from_min_size(x, y, w, h)
    }

    pub fn item_rect(&self, menu_rect: Rect, idx: usize) -> Option<Rect> {
        let mut y = menu_rect.t + PAD_Y;
        for (i, item) in self.items.iter().enumerate() {
            let ih = match item {
                MenuItem::Item { .. } => ITEM_H,
                MenuItem::Separator => SEP_H,
            };
            if i == idx {
                return match item {
                    MenuItem::Item { .. } => Some(Rect::from_min_size(
                        menu_rect.l + PAD_X,
                        y,
                        menu_rect.width() - PAD_X * 2.0,
                        ih,
                    )),
                    MenuItem::Separator => None,
                };
            }
            y += ih;
        }
        None
    }

    pub fn hit_test_item(&self, win_w: f32, win_h: f32, pt: Pt) -> Option<usize> {
        let mr = self.compute_rect(win_w, win_h);
        if !mr.contains(pt) {
            return None;
        }
        for i in 0..self.items.len() {
            if let Some(ir) = self.item_rect(mr, i) {
                if ir.contains(pt) {
                    if matches!(self.items[i], MenuItem::Item { enabled: true, .. }) {
                        return Some(i);
                    }
                    return None;
                }
            }
        }
        None
    }

    pub fn render(&self, d2d: &mut D2dRenderer, win_w: f32, win_h: f32, p: &Palette) {
        let mr = self.compute_rect(win_w, win_h);
        let shadow_alpha = if p.is_dark() { 64 } else { 22 };
        d2d.fill_rounded_rect(mr.expand(3.0), 10.0, Color::rgba(0, 0, 0, shadow_alpha / 2));
        d2d.fill_rounded_rect(
            Rect::from_min_size(mr.l, mr.t + 3.0, mr.width(), mr.height()),
            8.0,
            Color::rgba(0, 0, 0, shadow_alpha),
        );
        d2d.fill_rounded_rect(mr, 8.0, p.bg_menu);
        d2d.stroke_rounded_rect(mr, 8.0, p.border, 1.0);

        let mut y = mr.t + PAD_Y;
        for (i, item) in self.items.iter().enumerate() {
            match item {
                MenuItem::Separator => {
                    let sy = y + SEP_H * 0.5;
                    d2d.line(
                        Pt::new(mr.l + 10.0, sy),
                        Pt::new(mr.r - 10.0, sy),
                        p.border_subtle,
                        1.0,
                    );
                    y += SEP_H;
                }
                MenuItem::Item {
                    label,
                    shortcut,
                    checked,
                    danger,
                    enabled,
                    ..
                } => {
                    let ir = Rect::from_min_size(mr.l + PAD_X, y, mr.width() - PAD_X * 2.0, ITEM_H);
                    if self.hovered == Some(i) && *enabled {
                        d2d.fill_rounded_rect(ir, 5.0, p.bg_row_hover);
                    }
                    let fg = if !*enabled {
                        p.text_disabled
                    } else if *danger {
                        p.danger
                    } else {
                        p.text_primary
                    };
                    if *checked {
                        let cr =
                            Rect::from_center_size(Pt::new(ir.l + 13.0, ir.center().y), 12.0, 12.0);
                        paint_ui_icon(d2d, cr, UiIcon::Check, p.accent);
                    }
                    let text_l = ir.l + 26.0;
                    let shortcut_w = if shortcut.is_empty() { 8.0 } else { 76.0 };
                    let lr = Rect::from_min_max(
                        text_l,
                        ir.t,
                        (ir.r - shortcut_w).max(text_l + 20.0),
                        ir.b,
                    );
                    d2d.draw_text(lr, label, TextStyle::Body, TextAlign::Left, fg);
                    if !shortcut.is_empty() {
                        let sr =
                            Rect::from_min_max((ir.r - 78.0).max(lr.r), ir.t, ir.r - 8.0, ir.b);
                        d2d.draw_text(
                            sr,
                            shortcut,
                            TextStyle::Tiny,
                            TextAlign::Right,
                            p.text_muted,
                        );
                    }
                    y += ITEM_H;
                }
            }
        }
    }
}
