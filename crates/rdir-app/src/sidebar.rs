use std::path::PathBuf;

use eframe::egui::{self, CornerRadius, Pos2, Rect, ScrollArea, Sense, Stroke, Vec2};
use rdir_core::FileCategory;

use crate::app::RDirApp;
use crate::chrome::truncate_str;
use crate::icons::{
    paint_drive_icon, paint_entry_icon, paint_home_icon, paint_pin_icon, paint_quick_access_icon,
    paint_star_icon, paint_this_pc_icon, paint_ui_icon, UiIcon,
};
use crate::state::TabLocation;
use crate::theme::Palette;

enum RowAction {
    None,
    Navigate,
    OpenNewTab,
    ToggleExpand,
}

/// Zone 4: Authentic Windows 11 Left Navigation Pane with accent pill & lazy folder tree.
pub fn render_sidebar(app: &mut RDirApp, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
    let active_pane = app.active_pane;
    let current_loc = app.pane(active_pane).tab().location.clone();
    let mut nav_to: Option<TabLocation> = None;
    let mut new_tab_to: Option<TabLocation> = None;
    let mut toggle_dir: Option<PathBuf> = None;
    let mut remove_bookmark: Option<PathBuf> = None;

    let quick_items = app.quick_access.clone();
    let bookmarks = app.config.bookmarks.clone();
    let drives = app.drives.clone();

    ScrollArea::vertical()
        .id_salt("w11_nav_pane")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;

            // Home
            match nav_item_row(
                ui,
                "w11_nav_home",
                0,
                false,
                false,
                current_loc == TabLocation::Home,
                "Home",
                false,
                p,
                |painter, r| paint_home_icon(painter, r, p),
            ) {
                RowAction::Navigate => nav_to = Some(TabLocation::Home),
                RowAction::OpenNewTab => new_tab_to = Some(TabLocation::Home),
                _ => {}
            }

            ui.add_space(4.0);
            sidebar_divider(ui, p);
            ui.add_space(4.0);

            // Quick Access pinned folders
            for (idx, item) in quick_items.iter().enumerate() {
                if item.label == "Home" {
                    continue;
                }
                let active = matches!(&current_loc, TabLocation::Dir(d) if d == &item.path);
                let label = item.label.clone();
                match nav_item_row(
                    ui,
                    ("w11_qa", idx),
                    0,
                    false,
                    false,
                    active,
                    &label,
                    true,
                    p,
                    |painter, r| paint_quick_access_icon(painter, r, &label, p),
                ) {
                    RowAction::Navigate => nav_to = Some(TabLocation::Dir(item.path.clone())),
                    RowAction::OpenNewTab => new_tab_to = Some(TabLocation::Dir(item.path.clone())),
                    _ => {}
                }
            }

            // Bookmarks (if user pinned custom folders)
            if !bookmarks.is_empty() {
                ui.add_space(4.0);
                sidebar_divider(ui, p);
                ui.add_space(4.0);
                for (idx, bm) in bookmarks.iter().enumerate() {
                    let name = bm
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| bm.to_string_lossy().into_owned());
                    let active = matches!(&current_loc, TabLocation::Dir(d) if d == bm);
                    let row_w = ui.available_width();
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(row_w, 28.0), Sense::click());
                    let x_rect = Rect::from_center_size(
                        Pos2::new(rect.right() - 14.0, rect.center().y),
                        Vec2::splat(18.0),
                    );
                    let bm_hovered = resp.hovered() || ui.rect_contains_pointer(rect);
                    let x_resp = if bm_hovered {
                        Some(ui.interact(
                            x_rect,
                            ui.scope_id().with(("w11_bm_x", idx)),
                            Sense::click(),
                        ))
                    } else {
                        None
                    };

                    if active || bm_hovered {
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(4), p.bg_row_hover);
                    }
                    if active {
                        paint_accent_pill(ui.painter(), rect, p);
                    }
                    let icon_rect = Rect::from_min_size(
                        Pos2::new(rect.left() + 22.0, rect.center().y - 8.0),
                        Vec2::splat(16.0),
                    );
                    paint_star_icon(ui.painter(), icon_rect.shrink(1.0), true, p.folder_front);
                    ui.painter().text(
                        Pos2::new(rect.left() + 44.0, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        truncate_str(&rdir_core::sanitize_display_name(&name), 20),
                        egui::FontId::proportional(12.5),
                        p.text_primary,
                    );
                    if let Some(xr) = x_resp {
                        paint_ui_icon(
                            ui.painter(),
                            x_rect.shrink(4.0),
                            UiIcon::Close,
                            p.text_muted,
                        );
                        if xr.clicked() {
                            remove_bookmark = Some(bm.clone());
                        } else if resp.middle_clicked() {
                            new_tab_to = Some(TabLocation::Dir(bm.clone()));
                        } else if resp.clicked() {
                            nav_to = Some(TabLocation::Dir(bm.clone()));
                        }
                    } else if resp.middle_clicked() {
                        new_tab_to = Some(TabLocation::Dir(bm.clone()));
                    } else if resp.clicked() {
                        nav_to = Some(TabLocation::Dir(bm.clone()));
                    }
                }
            }

            ui.add_space(4.0);
            sidebar_divider(ui, p);
            ui.add_space(4.0);

            // This PC root node (expandable)
            let pc_open = app.nav_tree.this_pc_open;
            match nav_item_row(
                ui,
                "w11_nav_thispc",
                0,
                true,
                pc_open,
                current_loc == TabLocation::ThisPc,
                "This PC",
                false,
                p,
                |painter, r| paint_this_pc_icon(painter, r, p),
            ) {
                RowAction::Navigate => nav_to = Some(TabLocation::ThisPc),
                RowAction::OpenNewTab => new_tab_to = Some(TabLocation::ThisPc),
                RowAction::ToggleExpand => app.nav_tree.this_pc_open = !pc_open,
                RowAction::None => {}
            }

            if app.nav_tree.this_pc_open {
                for drive in &drives {
                    let is_sys = drive
                        .root
                        .to_string_lossy()
                        .to_ascii_uppercase()
                        .starts_with("C:");
                    let expanded = app.nav_tree.expanded.contains(&drive.root);
                    let active = matches!(&current_loc, TabLocation::Dir(d) if d == &drive.root);
                    let label = drive.display_name();

                    match nav_item_row(
                        ui,
                        ("w11_drv", &drive.root),
                        1,
                        true,
                        expanded,
                        active,
                        &label,
                        false,
                        p,
                        |painter, r| paint_drive_icon(painter, r, is_sys, p),
                    ) {
                        RowAction::Navigate => nav_to = Some(TabLocation::Dir(drive.root.clone())),
                        RowAction::OpenNewTab => {
                            new_tab_to = Some(TabLocation::Dir(drive.root.clone()))
                        }
                        RowAction::ToggleExpand => toggle_dir = Some(drive.root.clone()),
                        RowAction::None => {}
                    }

                    if expanded {
                        render_tree_children(
                            app,
                            ui,
                            &drive.root,
                            2,
                            &current_loc,
                            p,
                            &mut nav_to,
                            &mut new_tab_to,
                            &mut toggle_dir,
                        );
                    }
                }
            }
        });

    if let Some(bm) = remove_bookmark {
        app.toggle_bookmark(bm);
    }
    if let Some(dir) = toggle_dir {
        app.toggle_tree_node(dir, ctx);
    }
    if let Some(loc) = new_tab_to {
        app.open_in_new_tab(active_pane, loc, ctx);
    } else if let Some(loc) = nav_to {
        app.navigate_to_location(active_pane, loc, ctx);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_tree_children(
    app: &RDirApp,
    ui: &mut egui::Ui,
    parent: &PathBuf,
    depth: usize,
    current_loc: &TabLocation,
    p: &Palette,
    nav_to: &mut Option<TabLocation>,
    new_tab_to: &mut Option<TabLocation>,
    toggle_dir: &mut Option<PathBuf>,
) {
    if depth > 8 {
        return;
    }
    if app.nav_tree.loading.contains(parent) {
        let indent = 26.0 + depth as f32 * 14.0;
        ui.horizontal(|ui| {
            ui.add_space(indent);
            ui.label(
                egui::RichText::new("Loading...")
                    .size(11.5)
                    .color(p.text_muted),
            );
        });
        return;
    }
    let Some(children) = app.nav_tree.children.get(parent) else {
        return;
    };
    for (name, path) in children {
        let expanded = app.nav_tree.expanded.contains(path);
        let active = matches!(current_loc, TabLocation::Dir(d) if d == path);
        match nav_item_row(
            ui,
            ("w11_node", path),
            depth,
            true,
            expanded,
            active,
            name,
            false,
            p,
            |painter, r| paint_entry_icon(painter, r, FileCategory::Folder, p),
        ) {
            RowAction::Navigate => *nav_to = Some(TabLocation::Dir(path.clone())),
            RowAction::OpenNewTab => *new_tab_to = Some(TabLocation::Dir(path.clone())),
            RowAction::ToggleExpand => *toggle_dir = Some(path.clone()),
            RowAction::None => {}
        }
        if expanded {
            render_tree_children(
                app,
                ui,
                path,
                depth + 1,
                current_loc,
                p,
                nav_to,
                new_tab_to,
                toggle_dir,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn nav_item_row(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    depth: usize,
    has_chevron: bool,
    expanded: bool,
    active: bool,
    label: &str,
    show_pin: bool,
    p: &Palette,
    paint_icon: impl FnOnce(&egui::Painter, Rect),
) -> RowAction {
    let row_w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, 28.0), Sense::click());
    let indent = depth as f32 * 14.0;
    let chev_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 4.0 + indent, rect.center().y - 8.0),
        Vec2::splat(16.0),
    );
    let chev_resp = if has_chevron {
        Some(ui.interact(
            chev_rect,
            ui.scope_id().with(("chev", &id_salt)),
            Sense::click(),
        ))
    } else {
        None
    };

    if active || resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), p.bg_row_hover);
    }
    if active {
        paint_accent_pill(ui.painter(), rect, p);
    }

    if has_chevron {
        let chev_color = if chev_resp.as_ref().is_some_and(|r| r.hovered()) {
            p.text_primary
        } else {
            p.text_muted
        };
        paint_ui_icon(
            ui.painter(),
            chev_rect.shrink(3.5),
            if expanded {
                UiIcon::ChevronDown
            } else {
                UiIcon::ChevronRight
            },
            chev_color,
        );
    }

    let icon_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 22.0 + indent, rect.center().y - 8.0),
        Vec2::splat(16.0),
    );
    paint_icon(ui.painter(), icon_rect);

    let text_x = icon_rect.right() + 7.0;
    let right_pad = if show_pin { 24.0 } else { 8.0 };
    let max_chars = ((rect.right() - right_pad - text_x) / 6.6).max(6.0) as usize;
    ui.painter().text(
        Pos2::new(text_x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        truncate_str(label, max_chars),
        egui::FontId::proportional(12.5),
        if active {
            p.text_primary
        } else {
            p.text_secondary
        },
    );

    if show_pin {
        let pin_rect = Rect::from_min_size(
            Pos2::new(rect.right() - 18.0, rect.center().y - 5.5),
            Vec2::splat(11.0),
        );
        paint_pin_icon(ui.painter(), pin_rect, p.text_muted);
    }

    if let Some(cr) = chev_resp {
        if cr.clicked() {
            return RowAction::ToggleExpand;
        }
    }
    if resp.middle_clicked() {
        return RowAction::OpenNewTab;
    }
    if resp.clicked() {
        return RowAction::Navigate;
    }
    RowAction::None
}

/// Signature Windows 11 left-edge 3×16px rounded vertical accent pill on the active sidebar row.
fn paint_accent_pill(painter: &egui::Painter, row_rect: Rect, p: &Palette) {
    let pill = Rect::from_min_size(
        Pos2::new(row_rect.left() + 1.0, row_rect.center().y - 8.0),
        Vec2::new(3.0, 16.0),
    );
    painter.rect_filled(pill, CornerRadius::same(2), p.accent);
}

fn sidebar_divider(ui: &mut egui::Ui, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(r.left() + 8.0, r.center().y),
            Pos2::new(r.right() - 8.0, r.center().y),
        ],
        Stroke::new(1.0, p.border_subtle),
    );
}
