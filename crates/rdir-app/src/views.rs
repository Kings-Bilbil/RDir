use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use eframe::egui::{
    self, Align, Color32, CornerRadius, Id, Layout, Margin, Pos2, Rect, ScrollArea, Sense, Stroke,
    StrokeKind, Vec2,
};
use rdir_core::{
    format_size, FileCategory, FileEntry, PreviewData, SearchMatchKind, SortKey, SortOrder,
    ViewMode,
};

use crate::app::RDirApp;
use crate::chrome::{menu_item, truncate_str};
use crate::icons::{
    paint_drive_icon, paint_entry_icon, paint_pin_icon, paint_quick_access_icon,
    paint_shortcut_badge, paint_ui_icon, UiIcon,
};
use crate::state::{
    shell_icon_cache_key, ClipboardMode, DialogKind, MarqueeState, PaneId, PendingConflictOp,
    TabLocation,
};
use crate::theme::Palette;

pub fn render_panes(app: &mut RDirApp, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
    let full = ui.available_rect_before_wrap();
    if !app.config.dual_pane {
        ui.scope_builder(egui::UiBuilder::new().max_rect(full), |ui| {
            ui.set_clip_rect(full);
            render_single_pane(app, PaneId::Left, full, ui, ctx, p, false);
        });
    } else {
        let splitter_w = 6.0;
        let ratio = app.config.dual_split_ratio.clamp(0.25, 0.75);
        let max_left = (full.width() - splitter_w - 180.0).max(180.0);
        let left_w = ((full.width() - splitter_w) * ratio).clamp(180.0, max_left);
        let left_rect = Rect::from_min_size(full.min, Vec2::new(left_w, full.height()));
        let split_rect = Rect::from_min_size(
            Pos2::new(left_rect.right(), full.top()),
            Vec2::new(splitter_w, full.height()),
        );
        let right_rect = Rect::from_min_max(Pos2::new(split_rect.right(), full.top()), full.max);

        // Draggable vertical divider between panes
        let split_resp = ui
            .interact(
                split_rect,
                ui.scope_id().with("w11_dual_splitter"),
                Sense::drag(),
            )
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        let line_color = if split_resp.hovered() || split_resp.dragged() {
            p.accent
        } else {
            p.border_subtle
        };
        ui.painter().line_segment(
            [
                Pos2::new(split_rect.center().x, split_rect.top() + 6.0),
                Pos2::new(split_rect.center().x, split_rect.bottom() - 6.0),
            ],
            Stroke::new(
                if split_resp.dragged() || split_resp.hovered() {
                    2.0
                } else {
                    1.0
                },
                line_color,
            ),
        );
        if split_resp.dragged() {
            let usable = (full.width() - splitter_w).max(1.0);
            let next_ratio = ((left_w + split_resp.drag_delta().x) / usable).clamp(0.25, 0.75);
            app.config.dual_split_ratio = next_ratio;
        }
        if split_resp.drag_stopped() {
            app.config.save();
        }

        // Hard-clipped left & right panes so neither can ever overflow into the other
        ui.scope_builder(egui::UiBuilder::new().max_rect(left_rect), |ui| {
            ui.set_clip_rect(left_rect);
            render_single_pane(app, PaneId::Left, left_rect, ui, ctx, p, true);
        });
        ui.scope_builder(egui::UiBuilder::new().max_rect(right_rect), |ui| {
            ui.set_clip_rect(right_rect);
            render_single_pane(app, PaneId::Right, right_rect, ui, ctx, p, true);
        });
    }

    // Floating ghost pill while dragging items internally (drawn once for both single & dual pane).
    if let Some(srcs) = &app.dragging_paths {
        if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
            let copy_mode = ctx.input(|i| i.modifiers.ctrl || i.modifiers.command);
            let move_forced = ctx.input(|i| i.modifiers.shift);
            let verb = if copy_mode {
                "Copy"
            } else if move_forced {
                "Move"
            } else {
                "Drag"
            };
            let label = format!("{verb} {} item(s)", srcs.len());
            egui::Area::new(Id::unique("w11_drag_ghost"))
                .order(egui::Order::Tooltip)
                .fixed_pos(pos + Vec2::new(14.0, 14.0))
                .show(ctx, |ui| {
                    egui::Frame::new()
                        .fill(p.bg_menu)
                        .stroke(Stroke::new(1.0, p.accent))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new(label).size(12.0).color(p.text_primary));
                        });
                });
        }
    }
}

fn is_cross_volume(srcs: &[PathBuf], dst: &Path) -> bool {
    let dst_s = dst.to_string_lossy().to_ascii_uppercase();
    let dst_prefix = dst_s.get(..2).unwrap_or("");
    if dst_s.as_bytes().get(1) != Some(&b':') {
        return false;
    }
    srcs.iter().any(|s| {
        let ss = s.to_string_lossy().to_ascii_uppercase();
        ss.as_bytes().get(1) == Some(&b':') && ss.get(..2).unwrap_or("") != dst_prefix
    })
}

fn dispatch_drag_drop(app: &mut RDirApp, srcs: Vec<PathBuf>, dst: PathBuf, ctx: &egui::Context) {
    let (ctrl, shift) = ctx.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift));
    let should_copy = if ctrl {
        true
    } else if shift {
        false
    } else {
        // Match Windows Explorer: same volume = Move, cross volume = Copy.
        is_cross_volume(&srcs, &dst)
    };
    if should_copy {
        app.start_copy(srcs, dst, ctx);
    } else {
        app.start_move(srcs, dst, ctx);
    }
}

fn render_single_pane(
    app: &mut RDirApp,
    pane: PaneId,
    pane_rect: Rect,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &Palette,
    show_dual_chrome: bool,
) {
    let pointer_in_pane = ui.rect_contains_pointer(pane_rect);
    let dragging_from_elsewhere = app
        .dragging_paths
        .as_ref()
        .map(|srcs| {
            app.pane(pane)
                .tab()
                .current_dir()
                .map(|dst| !srcs.iter().all(|s| s.parent() == Some(dst)))
                .unwrap_or(false)
        })
        .unwrap_or(false);
    let is_pane_drop_target = show_dual_chrome && pointer_in_pane && dragging_from_elsewhere;

    // Click/press anywhere inside a pane focuses it reliably (ignoring popups/dialogs).
    if show_dual_chrome
        && pointer_in_pane
        && app.active_pane != pane
        && !ctx.any_popup_open()
        && app.dialog.is_none()
        && !app.command_palette_open
        && ctx.input(|i| i.pointer.any_pressed())
    {
        app.set_active_pane(pane, ctx);
    }

    let is_active = app.active_pane == pane;
    let border_stroke = if is_pane_drop_target {
        Stroke::new(1.5, p.accent)
    } else if show_dual_chrome {
        Stroke::new(
            1.0,
            if is_active {
                p.bg_row_selected_border
            } else {
                p.border
            },
        )
    } else {
        Stroke::NONE
    };

    let mut pane_up = false;
    let mut pane_sync = false;

    egui::Frame::new()
        .fill(p.bg_content)
        .stroke(border_stroke)
        .corner_radius(CornerRadius::same(if show_dual_chrome { 6 } else { 0 }))
        .inner_margin(Margin::symmetric(if show_dual_chrome { 8 } else { 10 }, 6))
        .show(ui, |ui| {
            ui.set_min_size(Vec2::new(
                (pane_rect.width() - if show_dual_chrome { 16.0 } else { 20.0 }).max(100.0),
                (pane_rect.height() - 12.0).max(100.0),
            ));

            if show_dual_chrome {
                let header_title = app.pane(pane).tab().location.display_path();
                let (hr, hresp) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::click());
                if is_active {
                    let line = Rect::from_min_size(hr.min, Vec2::new(hr.width(), 2.0));
                    ui.painter()
                        .rect_filled(line, CornerRadius::same(1), p.accent);
                }

                let sync_rect = Rect::from_center_size(
                    Pos2::new(hr.right() - 12.0, hr.center().y + 1.0),
                    Vec2::splat(20.0),
                );
                let up_rect = Rect::from_center_size(
                    Pos2::new(sync_rect.left() - 14.0, hr.center().y + 1.0),
                    Vec2::splat(20.0),
                );
                let sync_resp = ui
                    .interact(
                        sync_rect,
                        ui.scope_id().with(("dp_sync", pane as u8)),
                        Sense::click(),
                    )
                    .on_hover_text("Sync other pane to this folder");
                let up_resp = ui
                    .interact(
                        up_rect,
                        ui.scope_id().with(("dp_up", pane as u8)),
                        Sense::click(),
                    )
                    .on_hover_text("Up one level in this pane");

                let max_chars = ((up_rect.left() - hr.left() - 8.0) / 6.5).max(8.0) as usize;
                ui.painter().text(
                    Pos2::new(hr.left() + 2.0, hr.center().y + 1.0),
                    egui::Align2::LEFT_CENTER,
                    truncate_str(&header_title, max_chars),
                    egui::FontId::proportional(11.5),
                    if is_active {
                        p.text_primary
                    } else {
                        p.text_muted
                    },
                );

                let can_up = app.pane(pane).tab().can_go_up();
                if up_resp.hovered() && can_up {
                    ui.painter()
                        .rect_filled(up_rect, CornerRadius::same(3), p.bg_pill_hover);
                }
                paint_ui_icon(
                    ui.painter(),
                    up_rect.shrink(4.5),
                    UiIcon::Up,
                    if can_up {
                        p.text_secondary
                    } else {
                        p.text_disabled
                    },
                );
                if up_resp.clicked() && can_up {
                    pane_up = true;
                }

                if sync_resp.hovered() {
                    ui.painter()
                        .rect_filled(sync_rect, CornerRadius::same(3), p.bg_pill_hover);
                }
                paint_ui_icon(
                    ui.painter(),
                    sync_rect.shrink(4.5),
                    UiIcon::DualPane,
                    p.text_secondary,
                );
                if sync_resp.clicked() {
                    pane_sync = true;
                } else if hresp.clicked() {
                    app.set_active_pane(pane, ctx);
                }

                ui.painter().line_segment(
                    [
                        Pos2::new(hr.left(), hr.bottom()),
                        Pos2::new(hr.right(), hr.bottom()),
                    ],
                    Stroke::new(1.0, p.border_subtle),
                );
                ui.add_space(4.0);
            }

            if app.pane(pane).tab().is_search_active() {
                render_inline_search_view(app, pane, ui, ctx, p);
            } else {
                let location = app.pane(pane).tab().location.clone();
                match location {
                    TabLocation::Home => render_home_view(app, pane, ui, ctx, p),
                    TabLocation::ThisPc => render_this_pc_view(app, pane, ui, ctx, p),
                    TabLocation::Dir(dir) => match app.config.view_mode {
                        ViewMode::Details => {
                            render_details_view(app, pane, &dir, 30.0, ui, ctx, p);
                        }
                        ViewMode::Compact => {
                            render_details_view(app, pane, &dir, 24.0, ui, ctx, p);
                        }
                        ViewMode::MediumIcons => {
                            render_icon_grid_view(app, pane, &dir, 98.0, 102.0, 48.0, ui, ctx, p);
                        }
                        ViewMode::LargeIcons => {
                            render_icon_grid_view(app, pane, &dir, 126.0, 132.0, 68.0, ui, ctx, p);
                        }
                        ViewMode::ExtraLargeIcons => {
                            render_icon_grid_view(app, pane, &dir, 160.0, 168.0, 96.0, ui, ctx, p);
                        }
                    },
                }
            }
        });

    if pane_up {
        app.set_active_pane(pane, ctx);
        app.go_up(pane, ctx);
    } else if pane_sync {
        let loc = app.pane(pane).tab().location.clone();
        let other = if pane == PaneId::Left {
            PaneId::Right
        } else {
            PaneId::Left
        };
        app.navigate_to_location(other, loc, ctx);
        app.set_active_pane(pane, ctx);
    }

    // Cross-pane drop onto empty area of this pane (primary mouse button only).
    if is_pane_drop_target && ctx.input(|i| i.pointer.primary_released()) {
        if let Some(srcs) = app.dragging_paths.take() {
            if let Some(dst) = app.pane(pane).tab().current_dir().map(|d| d.to_path_buf()) {
                dispatch_drag_drop(app, srcs, dst, ctx);
            }
        }
    }
}

/// Windows 11 Home screen: collapsible Quick Access cards + Devices and drives.
fn render_home_view(
    app: &mut RDirApp,
    pane: PaneId,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &Palette,
) {
    let quick = app.quick_access.clone();
    let drives = app.drives.clone();
    let mut nav_to: Option<TabLocation> = None;

    ScrollArea::vertical()
        .id_salt(("w11_home_scroll", pane as u8))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(6.0);
            let qa_open = app.nav_tree.quick_access_open;
            if collapsible_section_header(ui, "Quick access", qa_open, p) {
                app.nav_tree.quick_access_open = !qa_open;
            }
            if app.nav_tree.quick_access_open {
                ui.add_space(6.0);
                let card_w = 228.0;
                let card_h = 56.0;
                let gap = 10.0;
                let cols = ((ui.available_width() + gap) / (card_w + gap))
                    .floor()
                    .max(1.0) as usize;
                let filtered: Vec<_> = quick.iter().filter(|q| q.label != "Home").collect();
                for chunk in filtered.chunks(cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for item in chunk {
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());
                            let bg = if resp.hovered() {
                                p.bg_card_hover
                            } else {
                                p.bg_card
                            };
                            ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(6),
                                Stroke::new(1.0, p.border_subtle),
                                StrokeKind::Inside,
                            );
                            let icon_r = Rect::from_min_size(
                                Pos2::new(rect.left() + 12.0, rect.center().y - 14.0),
                                Vec2::splat(28.0),
                            );
                            paint_quick_access_icon(ui.painter(), icon_r, &item.label, p);
                            ui.painter().text(
                                Pos2::new(rect.left() + 50.0, rect.center().y - 8.0),
                                egui::Align2::LEFT_CENTER,
                                &item.label,
                                egui::FontId::proportional(13.0),
                                p.text_primary,
                            );
                            let subtitle = item
                                .path
                                .parent()
                                .map(|pp| pp.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            ui.painter().text(
                                Pos2::new(rect.left() + 50.0, rect.center().y + 10.0),
                                egui::Align2::LEFT_CENTER,
                                truncate_str(&subtitle, 22),
                                egui::FontId::proportional(11.0),
                                p.text_muted,
                            );
                            let pin_r = Rect::from_min_size(
                                Pos2::new(rect.right() - 22.0, rect.top() + 8.0),
                                Vec2::splat(11.0),
                            );
                            paint_pin_icon(ui.painter(), pin_r, p.text_muted);

                            if resp.clicked() || resp.double_clicked() {
                                nav_to = Some(TabLocation::Dir(item.path.clone()));
                            }
                        }
                    });
                    ui.add_space(gap);
                }
            }

            ui.add_space(16.0);
            let pc_open = app.nav_tree.this_pc_open;
            if collapsible_section_header(ui, "Devices and drives", pc_open, p) {
                app.nav_tree.this_pc_open = !pc_open;
            }
            if app.nav_tree.this_pc_open {
                ui.add_space(6.0);
                if let Some(d) = render_drive_cards(ui, &drives, p) {
                    nav_to = Some(TabLocation::Dir(d));
                }
            }
        });

    if let Some(loc) = nav_to {
        app.navigate_to_location(pane, loc, ctx);
    }
}

/// Windows 11 This PC screen: clean Devices and drives card grid.
fn render_this_pc_view(
    app: &mut RDirApp,
    pane: PaneId,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &Palette,
) {
    let drives = app.drives.clone();
    let mut nav_to: Option<TabLocation> = None;

    ScrollArea::vertical()
        .id_salt(("w11_thispc_scroll", pane as u8))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(6.0);
            collapsible_section_header(ui, "Devices and drives", true, p);
            ui.add_space(6.0);
            if let Some(d) = render_drive_cards(ui, &drives, p) {
                nav_to = Some(TabLocation::Dir(d));
            }
        });

    if let Some(loc) = nav_to {
        app.navigate_to_location(pane, loc, ctx);
    }
}

fn render_drive_cards(
    ui: &mut egui::Ui,
    drives: &[rdir_core::DriveInfo],
    p: &Palette,
) -> Option<PathBuf> {
    let card_w = 264.0;
    let card_h = 68.0;
    let gap = 10.0;
    let cols = ((ui.available_width() + gap) / (card_w + gap))
        .floor()
        .max(1.0) as usize;
    let mut open_drive = None;

    for chunk in drives.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for drive in chunk {
                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());
                let bg = if resp.hovered() {
                    p.bg_card_hover
                } else {
                    p.bg_card
                };
                ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::same(6),
                    Stroke::new(1.0, p.border_subtle),
                    StrokeKind::Inside,
                );
                let is_sys = drive
                    .root
                    .to_string_lossy()
                    .to_ascii_uppercase()
                    .starts_with("C:");
                let icon_r = Rect::from_min_size(
                    Pos2::new(rect.left() + 12.0, rect.center().y - 18.0),
                    Vec2::splat(36.0),
                );
                paint_drive_icon(ui.painter(), icon_r, is_sys, p);
                ui.painter().text(
                    Pos2::new(rect.left() + 58.0, rect.top() + 18.0),
                    egui::Align2::LEFT_CENTER,
                    truncate_str(&drive.display_name(), 24),
                    egui::FontId::proportional(13.0),
                    p.text_primary,
                );
                if drive.total_bytes > 0 {
                    let frac = drive.used_fraction();
                    let bar = Rect::from_min_size(
                        Pos2::new(rect.left() + 58.0, rect.top() + 31.0),
                        Vec2::new(card_w - 72.0, 10.0),
                    );
                    ui.painter()
                        .rect_filled(bar, CornerRadius::same(2), p.bar_track);
                    let bar_color = if frac > 0.90 {
                        p.drive_bar_full
                    } else {
                        p.drive_bar_ok
                    };
                    let fill = Rect::from_min_size(
                        bar.min,
                        Vec2::new((bar.width() * frac).max(2.0), bar.height()),
                    );
                    ui.painter()
                        .rect_filled(fill, CornerRadius::same(2), bar_color);
                    ui.painter().text(
                        Pos2::new(rect.left() + 58.0, rect.top() + 52.0),
                        egui::Align2::LEFT_CENTER,
                        format!(
                            "{} free of {}",
                            format_size(drive.free_bytes),
                            format_size(drive.total_bytes)
                        ),
                        egui::FontId::proportional(11.0),
                        p.text_secondary,
                    );
                }
                if resp.double_clicked() || resp.clicked() {
                    open_drive = Some(drive.root.clone());
                }
            }
        });
        ui.add_space(gap);
    }
    open_drive
}

fn collapsible_section_header(ui: &mut egui::Ui, title: &str, open: bool, p: &Palette) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::click());
    let ch = Rect::from_min_size(
        Pos2::new(rect.left() + 2.0, rect.center().y - 6.0),
        Vec2::splat(12.0),
    );
    paint_ui_icon(
        ui.painter(),
        ch.shrink(1.0),
        if open {
            UiIcon::ChevronDown
        } else {
            UiIcon::ChevronRight
        },
        p.text_secondary,
    );
    ui.painter().text(
        Pos2::new(rect.left() + 20.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(13.0),
        p.text_primary,
    );
    resp.clicked()
}

/// Windows 11 Details & Compact virtualized list with resizable column headers,
/// optional selection checkboxes, inline rename, and marquee selection.
fn render_details_view(
    app: &mut RDirApp,
    pane: PaneId,
    current_dir: &Path,
    row_height: f32,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &Palette,
) {
    let avail_w = ui.available_width();
    let show_mod = avail_w >= 400.0;
    let show_kind = avail_w >= 540.0;

    let mut mod_w = app.config.col_mod_width.clamp(95.0, 220.0);
    let mut kind_w = app.config.col_kind_width.clamp(62.0, 160.0);
    let mut size_w = app.config.col_size_width.clamp(62.0, 150.0);

    let splitters_w = 5.0 * (1 + usize::from(show_mod) + usize::from(show_kind) + 1) as f32;
    let fixed_extra = if show_mod { mod_w } else { 0.0 }
        + if show_kind { kind_w } else { 0.0 }
        + size_w
        + splitters_w
        + 4.0;
    // Strictly cap Name column so Dual-Pane never overflows its clipped bounds.
    let name_w = (avail_w - fixed_extra).max(110.0);

    let (sort_key, sort_order) = {
        let t = app.pane(pane).tab();
        (t.sort_key, t.sort_order)
    };
    let mut clicked_sort = None;
    let mut cols_changed = false;

    // Resizable Windows 11 column header row
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        if col_header(
            ui,
            "Name",
            SortKey::Name,
            sort_key,
            sort_order,
            name_w,
            Align::Min,
            p,
        ) {
            clicked_sort = Some(SortKey::Name);
        }
        let d = col_splitter(ui, ("sp_name", pane as u8), p);
        if d != 0.0 {
            app.config.col_name_width = (app.config.col_name_width + d).clamp(140.0, 900.0);
            cols_changed = true;
        }
        if show_mod {
            if col_header(
                ui,
                "Date modified",
                SortKey::Modified,
                sort_key,
                sort_order,
                mod_w,
                Align::Min,
                p,
            ) {
                clicked_sort = Some(SortKey::Modified);
            }
            let d = col_splitter(ui, ("sp_mod", pane as u8), p);
            if d != 0.0 {
                mod_w = (mod_w + d).clamp(90.0, 280.0);
                app.config.col_mod_width = mod_w;
                cols_changed = true;
            }
        }
        if show_kind {
            if col_header(
                ui,
                "Type",
                SortKey::Kind,
                sort_key,
                sort_order,
                kind_w,
                Align::Min,
                p,
            ) {
                clicked_sort = Some(SortKey::Kind);
            }
            let d = col_splitter(ui, ("sp_kind", pane as u8), p);
            if d != 0.0 {
                kind_w = (kind_w + d).clamp(65.0, 220.0);
                app.config.col_kind_width = kind_w;
                cols_changed = true;
            }
        }
        if col_header(
            ui,
            "Size",
            SortKey::Size,
            sort_key,
            sort_order,
            size_w,
            Align::Max,
            p,
        ) {
            clicked_sort = Some(SortKey::Size);
        }
        let d = col_splitter(ui, ("sp_size", pane as u8), p);
        if d != 0.0 {
            size_w = (size_w + d).clamp(65.0, 200.0);
            app.config.col_size_width = size_w;
            cols_changed = true;
        }
    });
    if cols_changed && !ctx.input(|i| i.pointer.any_down()) {
        app.config.save();
    }
    if let Some(key) = clicked_sort {
        app.active_pane = pane;
        app.set_sort(pane, key);
    }

    let sep_y = ui.cursor().top();
    ui.painter().line_segment(
        [
            Pos2::new(ui.min_rect().left(), sep_y),
            Pos2::new(ui.min_rect().left() + avail_w, sep_y),
        ],
        Stroke::new(1.0, p.border_subtle),
    );
    ui.add_space(2.0);

    // Register background interaction BEFORE scroll rows so rows/checkboxes/scrollbars win hit-testing.
    let bg_rect = ui.available_rect_before_wrap();
    let bg_resp = ui.interact(
        bg_rect,
        ui.scope_id().with(("w11_bg", pane as u8)),
        Sense::click_and_drag(),
    );

    let (loading, error, visible_len, scroll_to) = {
        let t = app.pane(pane).tab();
        (t.loading, t.error.clone(), t.visible.len(), t.scroll_to_row)
    };
    if render_dir_state_messages(ui, loading, error.as_deref(), visible_len, p) {
        if !loading && error.is_none() {
            handle_background_area(app, pane, current_dir, &bg_resp, true, &[], ui, ctx, p);
        }
        return;
    }

    let mut deferred = DeferredActions::default();
    let active_drag = app.dragging_paths.clone();
    let mut row_rects: Vec<(PathBuf, Rect)> = Vec::new();
    let mut shell_icon_requests: Vec<(String, PathBuf)> = Vec::new();
    let mut any_row_hit = false;

    let mut scroll_area = ScrollArea::vertical()
        .id_salt(("w11_details_rows", pane as u8))
        .scroll_source(
            egui::scroll_area::ScrollSource::SCROLL_BAR
                | egui::scroll_area::ScrollSource::MOUSE_WHEEL,
        )
        .auto_shrink([false, false]);
    if let Some(target_row) = scroll_to {
        scroll_area = scroll_area.vertical_scroll_offset(target_row as f32 * row_height - 80.0);
        app.pane_mut(pane).tab_mut().scroll_to_row = None;
    }

    let cut_set: Option<Vec<PathBuf>> = app
        .clipboard
        .as_ref()
        .filter(|c| c.mode == ClipboardMode::Cut)
        .map(|c| c.paths.clone());

    scroll_area.show_rows(ui, row_height, visible_len, |ui, row_range| {
        let rename_path = app
            .pane(pane)
            .tab()
            .inline_rename
            .as_ref()
            .map(|r| r.path.clone());

        for row_idx in row_range {
            let Some(entry) = app
                .pane(pane)
                .tab()
                .visible
                .get(row_idx)
                .and_then(|&i| app.pane(pane).tab().entries.get(i))
                .cloned()
            else {
                continue;
            };
            let entry = &entry;
            let selected = app.pane(pane).tab().selected.contains(&entry.path);
            let is_cut = cut_set
                .as_ref()
                .map(|s| s.contains(&entry.path))
                .unwrap_or(false);
            let (rect, resp) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), row_height),
                Sense::click_and_drag(),
            );
            row_rects.push((entry.path.clone(), rect));

            let row_hovered =
                resp.hovered() || (ui.rect_contains_pointer(rect) && !ctx.any_popup_open());
            if row_hovered || resp.clicked() || resp.secondary_clicked() {
                any_row_hit = true;
            }
            let is_drop_target = row_hovered
                && entry.is_dir()
                && active_drag
                    .as_ref()
                    .is_some_and(|srcs| !srcs.contains(&entry.path));

            // Clean Windows 11 rounded row highlight (no zebra stripes!)
            if is_drop_target {
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(4), p.accent_soft);
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::same(4),
                    Stroke::new(1.2, p.accent),
                    StrokeKind::Inside,
                );
            } else if selected {
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(4), p.bg_row_selected);
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::same(4),
                    Stroke::new(1.0, p.bg_row_selected_border),
                    StrokeKind::Inside,
                );
            } else if row_hovered {
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(4), p.bg_row_hover);
            }

            let icon_size = if row_height < 26.0 { 16.0 } else { 18.0 };
            let icon_rect = Rect::from_min_size(
                Pos2::new(rect.left() + 8.0, rect.center().y - icon_size * 0.5),
                Vec2::splat(icon_size),
            );
            let mut drew_shell = false;
            if let Some(cache_key) = shell_icon_cache_key(entry) {
                if let Some(tex) = app.shell_icons.get(&cache_key, false) {
                    let ts = tex.resolution_vec2();
                    let scale = (icon_size / ts.x.max(1.0)).min(icon_size / ts.y.max(1.0));
                    let dst = Rect::from_center_size(icon_rect.center(), ts * scale);
                    ui.painter().image(
                        tex.id(),
                        dst,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    if entry.category == FileCategory::Shortcut {
                        paint_shortcut_badge(ui.painter(), dst);
                    }
                    drew_shell = true;
                } else {
                    let k = (cache_key.clone(), false);
                    if !app.shell_icons.in_flight.contains(&k)
                        && !app.shell_icons.failed.contains(&k)
                        && app.shell_icons.in_flight.len() + shell_icon_requests.len() < 16
                    {
                        shell_icon_requests.push((cache_key, entry.path.clone()));
                    }
                }
            }
            if !drew_shell {
                paint_entry_icon(ui.painter(), icon_rect, entry.category, p);
            }

            let alpha = if is_cut || entry.is_hidden { 145 } else { 255 };
            let name_color = Color32::from_rgba_unmultiplied(
                p.text_primary.r(),
                p.text_primary.g(),
                p.text_primary.b(),
                alpha,
            );
            let meta_color = Color32::from_rgba_unmultiplied(
                p.text_secondary.r(),
                p.text_secondary.g(),
                p.text_secondary.b(),
                alpha,
            );

            let text_left = icon_rect.right() + 8.0;
            let renaming_this = rename_path.as_deref() == Some(entry.path.as_path());
            if !renaming_this {
                let max_chars =
                    ((name_w - (text_left - rect.left()) - 6.0) / 6.7).max(8.0) as usize;
                ui.painter().text(
                    Pos2::new(text_left, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    truncate_str(&entry.safe_display_name(), max_chars),
                    egui::FontId::proportional(12.5),
                    name_color,
                );
            } else {
                deferred.inline_rename_rect = Some(Rect::from_min_size(
                    Pos2::new(text_left - 2.0, rect.center().y - 11.0),
                    Vec2::new((name_w - (text_left - rect.left()) - 6.0).max(120.0), 22.0),
                ));
            }

            let mut x = rect.left() + name_w + 8.0;
            if show_mod {
                ui.painter().text(
                    Pos2::new(x + 4.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    &entry.modified_label,
                    egui::FontId::proportional(12.0),
                    meta_color,
                );
                x += mod_w + 4.0;
            }
            if show_kind {
                ui.painter().text(
                    Pos2::new(x + 4.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    entry.kind_label(),
                    egui::FontId::proportional(12.0),
                    meta_color,
                );
                x += kind_w + 4.0;
            }

            let size_text = if entry.is_dir() {
                let tab = app.pane(pane).tab();
                if tab.calculating_sizes.contains(&entry.path) {
                    String::from("...")
                } else if let Some(&sz) = tab.folder_sizes.get(&entry.path) {
                    format_size(sz)
                } else {
                    String::new()
                }
            } else {
                entry.size.map(format_size).unwrap_or_default()
            };
            ui.painter().text(
                Pos2::new(x + size_w - 6.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                size_text,
                egui::FontId::proportional(12.0),
                meta_color,
            );

            handle_entry_interactions(
                app,
                pane,
                row_idx,
                entry,
                selected,
                current_dir,
                is_drop_target,
                &active_drag,
                &resp,
                ui,
                p,
                &mut deferred,
            );
        }
    });

    for (cache_key, path) in shell_icon_requests {
        app.request_shell_icon(cache_key, path, false, ctx);
    }

    // Inline rename floating TextEdit directly over the row!
    render_inline_rename_overlay(app, pane, deferred.inline_rename_rect, ui, ctx, p);

    // Background click / marquee selection / empty-space context menu
    handle_background_area(
        app,
        pane,
        current_dir,
        &bg_resp,
        any_row_hit,
        &row_rects,
        ui,
        ctx,
        p,
    );

    apply_deferred_actions(app, pane, deferred, ctx);
}

/// Virtualized Windows 11 Icon Grid (Medium / Large / Extra Large Icons) with lazy thumbnails.
#[allow(clippy::too_many_arguments)]
fn render_icon_grid_view(
    app: &mut RDirApp,
    pane: PaneId,
    current_dir: &Path,
    tile_w: f32,
    tile_h: f32,
    icon_dim: f32,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &Palette,
) {
    // Register background interaction BEFORE scroll tiles so tiles/scrollbars win hit-testing.
    let bg_rect = ui.available_rect_before_wrap();
    let bg_resp = ui.interact(
        bg_rect,
        ui.scope_id().with(("w11_bg", pane as u8)),
        Sense::click_and_drag(),
    );

    let (loading, error, visible_len, scroll_to) = {
        let t = app.pane(pane).tab();
        (t.loading, t.error.clone(), t.visible.len(), t.scroll_to_row)
    };
    if render_dir_state_messages(ui, loading, error.as_deref(), visible_len, p) {
        if !loading && error.is_none() {
            handle_background_area(app, pane, current_dir, &bg_resp, true, &[], ui, ctx, p);
        }
        return;
    }

    let gap = 8.0;
    let avail_w = ui.available_width().max(tile_w);
    let cols = ((avail_w + gap) / (tile_w + gap)).floor().max(1.0) as usize;
    let num_rows = visible_len.div_ceil(cols);
    let grid_row_h = tile_h + gap;

    let mut deferred = DeferredActions::default();
    let mut thumb_requests: Vec<PathBuf> = Vec::new();
    let mut shell_icon_requests: Vec<(String, PathBuf)> = Vec::new();
    let mut row_rects: Vec<(PathBuf, Rect)> = Vec::new();
    let mut any_row_hit = false;
    let active_drag = app.dragging_paths.clone();
    let max_thumb_dim = (icon_dim * 2.0).ceil().clamp(192.0, 256.0) as u32;

    let mut scroll_area = ScrollArea::vertical()
        .id_salt(("w11_grid_rows", pane as u8))
        .scroll_source(
            egui::scroll_area::ScrollSource::SCROLL_BAR
                | egui::scroll_area::ScrollSource::MOUSE_WHEEL,
        )
        .auto_shrink([false, false]);
    if let Some(target_item) = scroll_to {
        let target_grid_row = target_item / cols;
        scroll_area =
            scroll_area.vertical_scroll_offset(target_grid_row as f32 * grid_row_h - 60.0);
        app.pane_mut(pane).tab_mut().scroll_to_row = None;
    }

    let cut_set: Option<Vec<PathBuf>> = app
        .clipboard
        .as_ref()
        .filter(|c| c.mode == ClipboardMode::Cut)
        .map(|c| c.paths.clone());

    scroll_area.show_rows(ui, grid_row_h, num_rows, |ui, grid_range| {
        for grid_row in grid_range {
            let start = grid_row * cols;
            let end = (start + cols).min(visible_len);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for row_idx in start..end {
                    let Some(entry) = app
                        .pane(pane)
                        .tab()
                        .visible
                        .get(row_idx)
                        .and_then(|&i| app.pane(pane).tab().entries.get(i))
                        .cloned()
                    else {
                        continue;
                    };
                    let selected = app.pane(pane).tab().selected.contains(&entry.path);
                    let is_cut = cut_set
                        .as_ref()
                        .map(|s| s.contains(&entry.path))
                        .unwrap_or(false);
                    let renaming_this = app
                        .pane(pane)
                        .tab()
                        .inline_rename
                        .as_ref()
                        .map(|r| r.path == entry.path)
                        .unwrap_or(false);

                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(tile_w, tile_h), Sense::click_and_drag());
                    row_rects.push((entry.path.clone(), rect));
                    let hovered = resp.hovered();
                    if hovered || resp.clicked() || resp.secondary_clicked() {
                        any_row_hit = true;
                    }
                    let is_drop_target = hovered
                        && entry.is_dir()
                        && active_drag
                            .as_ref()
                            .is_some_and(|srcs| !srcs.contains(&entry.path));

                    if is_drop_target {
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(6), p.accent_soft);
                        ui.painter().rect_stroke(
                            rect,
                            CornerRadius::same(6),
                            Stroke::new(1.5, p.accent),
                            StrokeKind::Inside,
                        );
                    } else if selected {
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(6), p.bg_row_selected);
                        ui.painter().rect_stroke(
                            rect,
                            CornerRadius::same(6),
                            Stroke::new(1.0, p.bg_row_selected_border),
                            StrokeKind::Inside,
                        );
                    } else if hovered {
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(6), p.bg_row_hover);
                    }

                    // Thumbnail (lazy) or scaled Fluent vector icon
                    let icon_rect = Rect::from_center_size(
                        Pos2::new(rect.center().x, rect.top() + 10.0 + icon_dim * 0.5),
                        Vec2::splat(icon_dim),
                    );
                    let mut drew_thumb = false;
                    if !entry.is_dir() && rdir_core::is_thumbnail_ext(&entry.ext) {
                        if let Some(tex) = app.thumbnails.get(&entry.path) {
                            let ts = tex.resolution_vec2();
                            let scale = (icon_dim / ts.x.max(1.0))
                                .min(icon_dim / ts.y.max(1.0))
                                .min(1.0);
                            let dst = Rect::from_center_size(icon_rect.center(), ts * scale);
                            ui.painter().image(
                                tex.id(),
                                dst,
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                            ui.painter().rect_stroke(
                                dst,
                                CornerRadius::same(2),
                                Stroke::new(1.0, p.border),
                                StrokeKind::Inside,
                            );
                            if entry.category == FileCategory::Video {
                                let badge_s =
                                    (dst.width().min(dst.height()) * 0.28).clamp(14.0, 24.0);
                                let center = Pos2::new(
                                    dst.right() - badge_s * 0.58,
                                    dst.bottom() - badge_s * 0.58,
                                );
                                ui.painter().circle_filled(
                                    center,
                                    badge_s * 0.5,
                                    Color32::from_black_alpha(170),
                                );
                                let tr = badge_s * 0.22;
                                let tri = vec![
                                    Pos2::new(center.x - tr * 0.65, center.y - tr),
                                    Pos2::new(center.x + tr * 1.15, center.y),
                                    Pos2::new(center.x - tr * 0.65, center.y + tr),
                                ];
                                ui.painter().add(egui::Shape::convex_polygon(
                                    tri,
                                    Color32::WHITE,
                                    Stroke::NONE,
                                ));
                            }
                            drew_thumb = true;
                        } else if !app.thumbnails.in_flight.contains(&entry.path)
                            && !app.thumbnails.failed.contains(&entry.path)
                            && app.thumbnails.in_flight.len() + thumb_requests.len() < 8
                        {
                            thumb_requests.push(entry.path.clone());
                        }
                    }
                    if !drew_thumb {
                        if let Some(cache_key) = shell_icon_cache_key(&entry) {
                            if let Some(tex) = app.shell_icons.get(&cache_key, true) {
                                let ts = tex.resolution_vec2();
                                let scale =
                                    (icon_dim / ts.x.max(1.0)).min(icon_dim / ts.y.max(1.0));
                                let dst = Rect::from_center_size(icon_rect.center(), ts * scale);
                                ui.painter().image(
                                    tex.id(),
                                    dst,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                                if entry.category == FileCategory::Shortcut {
                                    paint_shortcut_badge(ui.painter(), dst);
                                }
                                drew_thumb = true;
                            } else {
                                let k = (cache_key.clone(), true);
                                if !app.shell_icons.in_flight.contains(&k)
                                    && !app.shell_icons.failed.contains(&k)
                                    && app.shell_icons.in_flight.len() + shell_icon_requests.len()
                                        < 12
                                {
                                    shell_icon_requests.push((cache_key, entry.path.clone()));
                                }
                            }
                        }
                    }
                    if !drew_thumb {
                        paint_entry_icon(ui.painter(), icon_rect, entry.category, p);
                    }

                    // 1-2 line centered label (or inline rename rect)
                    let label_top = icon_rect.bottom() + 6.0;
                    if renaming_this {
                        deferred.inline_rename_rect = Some(Rect::from_min_size(
                            Pos2::new(rect.left() + 4.0, label_top),
                            Vec2::new(tile_w - 8.0, 22.0),
                        ));
                    } else {
                        let alpha = if is_cut || entry.is_hidden { 145 } else { 255 };
                        let fg = Color32::from_rgba_unmultiplied(
                            p.text_primary.r(),
                            p.text_primary.g(),
                            p.text_primary.b(),
                            alpha,
                        );
                        let chars_per_line = ((tile_w - 12.0) / 6.6).max(8.0) as usize;
                        let galley = ui.painter().layout(
                            truncate_str(&entry.safe_display_name(), chars_per_line * 2),
                            egui::FontId::proportional(11.8),
                            fg,
                            tile_w - 10.0,
                        );
                        let text_pos =
                            Pos2::new(rect.center().x - galley.size().x * 0.5, label_top);
                        ui.painter().galley(text_pos, galley, fg);
                    }

                    handle_entry_interactions(
                        app,
                        pane,
                        row_idx,
                        &entry,
                        selected,
                        current_dir,
                        is_drop_target,
                        &active_drag,
                        &resp,
                        ui,
                        p,
                        &mut deferred,
                    );
                }
            });
            ui.add_space(gap);
        }
    });

    for path in thumb_requests {
        app.request_thumbnail(path, max_thumb_dim, ctx);
    }
    for (cache_key, path) in shell_icon_requests {
        app.request_shell_icon(cache_key, path, true, ctx);
    }

    render_inline_rename_overlay(app, pane, deferred.inline_rename_rect, ui, ctx, p);

    handle_background_area(
        app,
        pane,
        current_dir,
        &bg_resp,
        any_row_hit,
        &row_rects,
        ui,
        ctx,
        p,
    );

    apply_deferred_actions(app, pane, deferred, ctx);
}

#[derive(Default)]
struct DeferredActions {
    clicked_row: Option<(usize, PathBuf, bool, bool)>,
    right_clicked_row: Option<(usize, PathBuf)>,
    open_new_tab: Option<PathBuf>,
    start_drag: Option<Vec<PathBuf>>,
    drop_into: Option<(Vec<PathBuf>, PathBuf)>,
    nav_dir: Option<PathBuf>,
    open_file: Option<PathBuf>,
    open_with: Option<PathBuf>,
    compress_zip: Option<Vec<PathBuf>>,
    extract_zip: Option<PathBuf>,
    calc_size: Option<PathBuf>,
    term_dir: Option<PathBuf>,
    bookmark_dir: Option<PathBuf>,
    start_rename: bool,
    copy_clip_paths: Option<Vec<PathBuf>>,
    cut_clip_paths: Option<Vec<PathBuf>>,
    paste_dir: Option<PathBuf>,
    copy_text: Option<String>,
    trash_paths: Option<Vec<PathBuf>>,
    perm_del_paths: Option<Vec<PathBuf>>,
    props: Option<(FileEntry, Option<u64>)>,
    inline_rename_rect: Option<Rect>,
}

#[allow(clippy::too_many_arguments)]
fn handle_entry_interactions(
    app: &RDirApp,
    pane: PaneId,
    row_idx: usize,
    entry: &FileEntry,
    selected: bool,
    current_dir: &Path,
    is_drop_target: bool,
    active_drag: &Option<Vec<PathBuf>>,
    resp: &egui::Response,
    ui: &egui::Ui,
    p: &Palette,
    deferred: &mut DeferredActions,
) {
    let tab = app.pane(pane).tab();
    if resp.clicked() {
        let mods = ui.input(|i| i.modifiers);
        deferred.clicked_row = Some((
            row_idx,
            entry.path.clone(),
            mods.ctrl || mods.command,
            mods.shift,
        ));
    }
    if resp.double_clicked() {
        if entry.is_dir() {
            deferred.nav_dir = Some(entry.path.clone());
        } else {
            deferred.open_file = Some(entry.path.clone());
        }
    }
    if resp.middle_clicked() && entry.is_dir() {
        deferred.open_new_tab = Some(entry.path.clone());
    }
    if resp.secondary_clicked() {
        deferred.right_clicked_row = Some((row_idx, entry.path.clone()));
    }
    if resp.dragged() && active_drag.is_none() && ui.input(|i| i.pointer.primary_down()) {
        let drag_ok = ui.input(|i| {
            if let (Some(orig), Some(cur)) = (i.pointer.press_origin(), i.pointer.hover_pos()) {
                orig.distance(cur) >= 6.0
            } else {
                false
            }
        });
        if drag_ok {
            let paths = if selected {
                tab.selected_paths_ordered()
            } else {
                vec![entry.path.clone()]
            };
            deferred.start_drag = Some(paths);
        }
    }
    if is_drop_target && ui.input(|i| i.pointer.primary_released()) {
        if let Some(srcs) = active_drag.clone() {
            deferred.drop_into = Some((srcs, entry.path.clone()));
        }
    }

    let entry_clone = entry.clone();
    let dir_sz = tab.folder_sizes.get(&entry.path).copied();
    let has_clip = app.can_paste();
    let sel_paths = if selected {
        tab.selected_paths_ordered()
    } else {
        vec![entry.path.clone()]
    };
    let is_zip = !entry.is_dir() && entry.ext == "zip";

    resp.context_menu(|ui| {
        ui.set_min_width(220.0);
        if menu_item(ui, "Open", "Enter", false, p) {
            if entry_clone.is_dir() {
                deferred.nav_dir = Some(entry_clone.path.clone());
            } else {
                deferred.open_file = Some(entry_clone.path.clone());
            }
            ui.close();
        }
        if entry_clone.is_dir() {
            if menu_item(ui, "Open in new tab", "", false, p) {
                deferred.open_new_tab = Some(entry_clone.path.clone());
                ui.close();
            }
            if menu_item(ui, "Calculate folder size", "", false, p) {
                deferred.calc_size = Some(entry_clone.path.clone());
                ui.close();
            }
            if menu_item(ui, "Pin to Quick access", "", false, p) {
                deferred.bookmark_dir = Some(entry_clone.path.clone());
                ui.close();
            }
            if menu_item(ui, "Open in Terminal", "", false, p) {
                deferred.term_dir = Some(entry_clone.path.clone());
                ui.close();
            }
        } else {
            if menu_item(ui, "Open with...", "", false, p) {
                deferred.open_with = Some(entry_clone.path.clone());
                ui.close();
            }
            if is_zip && menu_item(ui, "Extract All...", "", false, p) {
                deferred.extract_zip = Some(entry_clone.path.clone());
                ui.close();
            }
        }
        ui.separator();
        if menu_item(ui, "Cut", "Ctrl+X", false, p) {
            deferred.cut_clip_paths = Some(sel_paths.clone());
            ui.close();
        }
        if menu_item(ui, "Copy", "Ctrl+C", false, p) {
            deferred.copy_clip_paths = Some(sel_paths.clone());
            ui.close();
        }
        if has_clip && menu_item(ui, "Paste", "Ctrl+V", false, p) {
            deferred.paste_dir = Some(if entry_clone.is_dir() {
                entry_clone.path.clone()
            } else {
                current_dir.to_path_buf()
            });
            ui.close();
        }
        if menu_item(ui, "Copy as path", "", false, p) {
            deferred.copy_text = Some(entry_clone.path.to_string_lossy().into_owned());
            ui.close();
        }
        if menu_item(ui, "Rename", "F2", false, p) {
            deferred.start_rename = true;
            ui.close();
        }
        if menu_item(ui, "Compress to ZIP file", "", false, p) {
            deferred.compress_zip = Some(sel_paths.clone());
            ui.close();
        }
        ui.separator();
        if menu_item(ui, "Delete (Recycle Bin)", "Del", false, p) {
            deferred.trash_paths = Some(sel_paths.clone());
            ui.close();
        }
        // Match Windows Explorer: only expose permanent delete in context menu when Shift is held.
        if ui.input(|i| i.modifiers.shift)
            && ui
                .button(egui::RichText::new("Delete permanently (Shift+Del)").color(p.danger))
                .clicked()
        {
            deferred.perm_del_paths = Some(sel_paths.clone());
            ui.close();
        }
        ui.separator();
        if menu_item(ui, "Properties", "Alt+Enter", false, p) {
            deferred.props = Some((entry_clone, dir_sz));
            ui.close();
        }
    });
}

fn render_inline_rename_overlay(
    app: &mut RDirApp,
    pane: PaneId,
    rect_opt: Option<Rect>,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &Palette,
) {
    let Some(rect) = rect_opt else {
        // Auto-cancel inline rename if the target row scrolled out of view.
        if app.pane(pane).tab().inline_rename.is_some() {
            app.cancel_inline_rename(pane);
        }
        return;
    };
    let mut commit = false;
    let mut cancel = false;

    egui::Area::new(Id::unique(("w11_inline_rename", pane as u8)))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let Some(rename) = app.pane_mut(pane).tab_mut().inline_rename.as_mut() else {
                return;
            };
            let mut output = egui::TextEdit::singleline(&mut rename.text)
                .desired_width(rect.width())
                .background_color(p.bg_address_box)
                .margin(Margin::symmetric(4, 2))
                .show(ui);
            if rename.focus_requested {
                output.response.request_focus();
                // Smart stem selection (selects filename without extension, like Windows Explorer)
                let stem_chars = if rename.is_dir {
                    rename.text.chars().count()
                } else if let Some(dot) = rename.text.rfind('.') {
                    if dot == 0 {
                        rename.text.chars().count()
                    } else {
                        rename.text[..dot].chars().count()
                    }
                } else {
                    rename.text.chars().count()
                };
                output
                    .state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(stem_chars),
                    )));
                output.state.store(ctx, output.response.id);
                rename.focus_requested = false;
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancel = true;
            } else if output.response.lost_focus() {
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    commit = true;
                } else {
                    cancel = true;
                }
            }
        });

    let _ = ui;
    if commit {
        app.commit_inline_rename(pane, ctx);
    } else if cancel {
        app.cancel_inline_rename(pane);
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_background_area(
    app: &mut RDirApp,
    pane: PaneId,
    current_dir: &Path,
    bg_resp: &egui::Response,
    any_row_hit: bool,
    row_rects: &[(PathBuf, Rect)],
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &Palette,
) {
    // Start marquee lasso selection when dragging on empty space
    if !any_row_hit && bg_resp.drag_started() && app.dragging_paths.is_none() {
        if let Some(pos) = ctx.input(|i| i.pointer.press_origin()) {
            let additive = ctx.input(|i| i.modifiers.ctrl || i.modifiers.shift);
            app.active_pane = pane;
            app.pane_mut(pane).tab_mut().marquee = Some(MarqueeState {
                origin: pos,
                current: pos,
                additive,
            });
        }
    }

    if let Some(mut m) = app.pane(pane).tab().marquee {
        if ctx.input(|i| i.pointer.any_down()) {
            if let Some(cur) = ctx.input(|i| i.pointer.hover_pos()) {
                m.current = cur;
            }
            let sel_rect = Rect::from_two_pos(m.origin, m.current);
            ui.painter()
                .rect_filled(sel_rect, CornerRadius::same(2), p.accent_soft);
            ui.painter().rect_stroke(
                sel_rect,
                CornerRadius::same(2),
                Stroke::new(1.0, p.accent),
                StrokeKind::Inside,
            );
            let tab = app.pane_mut(pane).tab_mut();
            if !m.additive {
                tab.selected.clear();
            }
            for (path, r) in row_rects {
                if sel_rect.intersects(*r) {
                    tab.selected.insert(path.clone());
                }
            }
            tab.marquee = Some(m);
        } else {
            app.pane_mut(pane).tab_mut().marquee = None;
        }
    } else if !any_row_hit && bg_resp.clicked() {
        app.active_pane = pane;
        app.pane_mut(pane).tab_mut().selected.clear();
    }

    // Windows 11 folder background right-click menu
    let mut action_view: Option<ViewMode> = None;
    let mut action_sort: Option<SortKey> = None;
    let mut action_refresh = false;
    let mut action_new_folder = false;
    let mut action_new_file = false;
    let mut action_paste = false;
    let mut action_term = false;
    let has_clip = app.can_paste();
    let cur_mode = app.config.view_mode;

    bg_resp.context_menu(|ui| {
        ui.set_min_width(200.0);
        if menu_item(ui, "Refresh", "F5", false, p) {
            action_refresh = true;
            ui.close();
        }
        ui.separator();
        for (lbl, mode) in [
            ("Large icons", ViewMode::LargeIcons),
            ("Medium icons", ViewMode::MediumIcons),
            ("Details", ViewMode::Details),
        ] {
            if menu_item(ui, lbl, "", cur_mode == mode, p) {
                action_view = Some(mode);
                ui.close();
            }
        }
        ui.separator();
        for (lbl, key) in [
            ("Sort by Name", SortKey::Name),
            ("Sort by Date modified", SortKey::Modified),
            ("Sort by Size", SortKey::Size),
        ] {
            if menu_item(ui, lbl, "", false, p) {
                action_sort = Some(key);
                ui.close();
            }
        }
        ui.separator();
        if has_clip && menu_item(ui, "Paste", "Ctrl+V", false, p) {
            action_paste = true;
            ui.close();
        }
        if menu_item(ui, "New folder", "Ctrl+Shift+N", false, p) {
            action_new_folder = true;
            ui.close();
        }
        if menu_item(ui, "New text document", "", false, p) {
            action_new_file = true;
            ui.close();
        }
        ui.separator();
        if menu_item(ui, "Open in Terminal", "", false, p) {
            action_term = true;
            ui.close();
        }
    });

    if let Some(m) = action_view {
        app.set_view_mode(m);
    }
    if let Some(k) = action_sort {
        app.set_sort(pane, k);
    }
    if action_refresh {
        app.refresh_pane(pane, ctx);
    }
    if action_paste {
        app.paste_clipboard(current_dir.to_path_buf(), ctx);
    }
    if action_new_folder {
        app.open_dialog(DialogKind::NewFolder {
            parent: current_dir.to_path_buf(),
            name: String::from("New Folder"),
        });
    }
    if action_new_file {
        app.open_dialog(DialogKind::NewFile {
            parent: current_dir.to_path_buf(),
            name: String::from("New Text Document.txt"),
        });
    }
    if action_term {
        if let Err(e) = rdir_core::open_terminal_in(current_dir) {
            app.notify(format!("Cannot open terminal: {e}"), true);
        }
    }
}

fn apply_deferred_actions(
    app: &mut RDirApp,
    pane: PaneId,
    d: DeferredActions,
    ctx: &egui::Context,
) {
    if let Some((row_idx, path, ctrl, shift)) = d.clicked_row {
        app.active_pane = pane;
        let tab = app.pane_mut(pane).tab_mut();
        if shift {
            if let Some(anchor) = tab.anchor_row {
                let lo = anchor.min(row_idx);
                let hi = anchor.max(row_idx);
                if !ctrl {
                    tab.selected.clear();
                }
                for r in lo..=hi {
                    if let Some(e) = tab.visible.get(r).and_then(|&i| tab.entries.get(i)) {
                        tab.selected.insert(e.path.clone());
                    }
                }
            } else {
                tab.selected.clear();
                tab.selected.insert(path);
                tab.anchor_row = Some(row_idx);
            }
        } else if ctrl {
            if !tab.selected.remove(&path) {
                tab.selected.insert(path);
            }
            tab.anchor_row = Some(row_idx);
        } else {
            tab.selected.clear();
            tab.selected.insert(path);
            tab.anchor_row = Some(row_idx);
        }
        tab.focused_row = Some(row_idx);
    }

    if let Some((row_idx, path)) = d.right_clicked_row {
        app.active_pane = pane;
        let tab = app.pane_mut(pane).tab_mut();
        if !tab.selected.contains(&path) {
            tab.selected.clear();
            tab.selected.insert(path);
            tab.anchor_row = Some(row_idx);
        }
        tab.focused_row = Some(row_idx);
    }

    if let Some(paths) = d.start_drag {
        app.dragging_paths = Some(paths);
    }
    if let Some((srcs, dst)) = d.drop_into {
        app.dragging_paths = None;
        dispatch_drag_drop(app, srcs, dst, ctx);
    }
    if let Some(dir) = d.open_new_tab {
        app.open_in_new_tab(pane, TabLocation::Dir(dir), ctx);
    }
    if let Some(dir) = d.nav_dir {
        app.navigate_to(pane, dir, ctx);
    }
    if let Some(file) = d.open_file {
        app.open_file_async(file, ctx);
    }
    if let Some(file) = d.open_with {
        app.open_with_async(file, ctx);
    }
    if let Some(paths) = d.compress_zip {
        if let Some(dest) = app.pane(pane).tab().current_dir().map(|p| p.to_path_buf()) {
            app.start_compress_zip(paths, dest, ctx);
        }
    }
    if let Some(zip_path) = d.extract_zip {
        app.start_extract_zip(zip_path, ctx);
    }
    if let Some(dir) = d.calc_size {
        app.request_folder_size(pane, dir, ctx);
    }
    if let Some(dir) = d.term_dir {
        if let Err(e) = rdir_core::open_terminal_in(&dir) {
            app.notify(format!("Cannot open terminal: {e}"), true);
        }
    }
    if let Some(dir) = d.bookmark_dir {
        app.toggle_bookmark(dir);
    }
    if d.start_rename {
        app.start_inline_rename(pane);
    }
    if let Some(paths) = d.copy_clip_paths {
        app.copy_paths_to_clipboard(paths, ClipboardMode::Copy);
    }
    if let Some(paths) = d.cut_clip_paths {
        app.copy_paths_to_clipboard(paths, ClipboardMode::Cut);
    }
    if let Some(dir) = d.paste_dir {
        app.paste_clipboard(dir, ctx);
    }
    if let Some(text) = d.copy_text {
        ctx.copy_text(text);
        app.notify("Path copied to clipboard", false);
    }
    if let Some(paths) = d.trash_paths {
        app.request_trash_dialog(paths);
    }
    if let Some(paths) = d.perm_del_paths {
        app.request_permanent_delete_dialog(paths);
    }
    if let Some((entry, dir_size)) = d.props {
        app.open_dialog(DialogKind::Properties { entry, dir_size });
    }
}

fn render_dir_state_messages(
    ui: &mut egui::Ui,
    loading: bool,
    error: Option<&str>,
    visible_len: usize,
    p: &Palette,
) -> bool {
    if let Some(err) = error {
        ui.add_space(20.0);
        ui.colored_label(p.danger, format!("Unable to open this folder: {err}"));
        return true;
    }
    if loading && visible_len == 0 {
        ui.add_space(20.0);
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(egui::RichText::new("Loading folder...").color(p.text_secondary));
        });
        return true;
    }
    if visible_len == 0 {
        ui.add_space(32.0);
        ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new("This folder is empty.")
                    .color(p.text_muted)
                    .size(13.0),
            );
        });
        return true;
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn col_header(
    ui: &mut egui::Ui,
    label: &str,
    key: SortKey,
    current_key: SortKey,
    current_order: SortOrder,
    width: f32,
    align: Align,
    p: &Palette,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(3), p.bg_row_hover);
    }
    let (anchor, x) = match align {
        Align::Max => (egui::Align2::RIGHT_CENTER, rect.right() - 8.0),
        _ => (egui::Align2::LEFT_CENTER, rect.left() + 8.0),
    };
    ui.painter().text(
        Pos2::new(x, rect.center().y),
        anchor,
        label,
        egui::FontId::proportional(11.8),
        if current_key == key {
            p.text_primary
        } else {
            p.text_secondary
        },
    );
    if current_key == key {
        let chev_x = if align == Align::Max {
            rect.left() + 10.0
        } else {
            rect.right() - 15.0
        };
        let chev_r = Rect::from_center_size(Pos2::new(chev_x, rect.center().y), Vec2::splat(9.0));
        paint_ui_icon(
            ui.painter(),
            chev_r,
            if current_order == SortOrder::Asc {
                UiIcon::ChevronDown
            } else {
                UiIcon::Up
            },
            p.text_muted,
        );
    }
    resp.clicked()
}

fn col_splitter(ui: &mut egui::Ui, _id_salt: impl std::hash::Hash, p: &Palette) -> f32 {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(5.0, 28.0), Sense::drag());
    let resp = resp.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    let color = if resp.hovered() || resp.dragged() {
        p.accent
    } else {
        p.border_subtle
    };
    ui.painter().line_segment(
        [
            Pos2::new(rect.center().x, rect.top() + 5.0),
            Pos2::new(rect.center().x, rect.bottom() - 5.0),
        ],
        Stroke::new(1.0, color),
    );
    if resp.dragged() {
        resp.drag_delta().x
    } else {
        0.0
    }
}

pub fn render_preview_pane(app: &mut RDirApp, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("Preview")
                .size(12.5)
                .strong()
                .color(p.text_primary),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (r, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
            if resp.hovered() {
                ui.painter()
                    .rect_filled(r, CornerRadius::same(4), p.bg_pill_hover);
            }
            paint_ui_icon(ui.painter(), r.shrink(5.0), UiIcon::Close, p.text_secondary);
            if resp.on_hover_text("Close Preview (Alt+P)").clicked() {
                app.toggle_preview(ctx);
            }
        });
    });
    ui.add_space(4.0);
    ui.separator();

    let Some(entry) = app
        .pane(app.active_pane)
        .tab()
        .primary_selected_entry()
        .cloned()
    else {
        ui.add_space(32.0);
        ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new("Select a file to preview.")
                    .color(p.text_muted)
                    .size(12.5),
            );
        });
        return;
    };

    ui.add_space(6.0);
    ui.label(
        egui::RichText::new(entry.safe_display_name())
            .strong()
            .size(13.5)
            .color(p.text_primary),
    );
    ui.label(
        egui::RichText::new(format!(
            "{}  •  {}",
            entry.kind_label(),
            entry.modified_label
        ))
        .size(11.5)
        .color(p.text_secondary),
    );
    ui.add_space(10.0);

    if app.preview.loading {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(egui::RichText::new("Loading preview...").color(p.text_muted));
        });
        return;
    }

    match &app.preview.data {
        PreviewData::None => {}
        PreviewData::Directory => {
            let icon_r = Rect::from_min_size(ui.cursor().min, Vec2::splat(56.0));
            ui.allocate_space(Vec2::splat(56.0));
            paint_entry_icon(ui.painter(), icon_r, FileCategory::Folder, p);
            ui.add_space(8.0);
            let known = app
                .pane(app.active_pane)
                .tab()
                .folder_sizes
                .get(&entry.path)
                .copied();
            let calc = app
                .pane(app.active_pane)
                .tab()
                .calculating_sizes
                .contains(&entry.path);
            if let Some(sz) = known {
                ui.label(format!("Total size: {}", format_size(sz)));
            } else if calc {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Calculating folder size...");
                });
            } else if ui.button("Calculate folder size").clicked() {
                app.request_folder_size(app.active_pane, entry.path.clone(), ctx);
            }
        }
        PreviewData::Image {
            src_width,
            src_height,
            total_size,
            ..
        } => {
            let meta_label = if *src_width > 0 && *src_height > 0 {
                format!(
                    "{src_width} × {src_height}  •  {}",
                    format_size(*total_size)
                )
            } else {
                format_size(*total_size)
            };
            ui.label(
                egui::RichText::new(meta_label)
                    .size(11.5)
                    .color(p.text_secondary),
            );
            ui.add_space(8.0);
            if let Some((ref tex_path, ref tex)) = app.preview.texture {
                if tex_path == &entry.path {
                    let avail = ui.available_size();
                    let tex_size = tex.resolution_vec2();
                    let scale = (avail.x / tex_size.x.max(1.0))
                        .min((avail.y - 20.0).max(80.0) / tex_size.y.max(1.0))
                        .min(1.0);
                    ui.image(egui::load::SizedTexture::new(tex.id(), tex_size * scale));
                }
            }
        }
        PreviewData::Text {
            content,
            truncated,
            total_size,
        } => {
            ui.label(
                egui::RichText::new(if *truncated {
                    format!("{} (first 64 KB)", format_size(*total_size))
                } else {
                    format_size(*total_size)
                })
                .size(11.5)
                .color(p.text_muted),
            );
            ui.add_space(6.0);
            egui::Frame::new()
                .fill(p.bg_content)
                .stroke(Stroke::new(1.0, p.border_subtle))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ScrollArea::vertical()
                        .id_salt("w11_preview_text")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(content)
                                        .monospace()
                                        .size(11.5)
                                        .color(p.text_primary),
                                )
                                .wrap_mode(egui::TextWrapMode::Wrap),
                            );
                        });
                });
        }
        PreviewData::Binary { total_size, ext } => {
            ui.label(
                egui::RichText::new(format!(
                    "Binary file ({})  •  {}",
                    if ext.is_empty() { "unknown" } else { ext },
                    format_size(*total_size)
                ))
                .color(p.text_secondary),
            );
        }
        PreviewData::Error(err) => {
            ui.colored_label(p.danger, format!("Preview error: {err}"));
        }
    }
}

fn render_inline_search_view(
    app: &mut RDirApp,
    pane: PaneId,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &Palette,
) {
    let (query, scope, searching, hits_len, folder_count, scroll_to) = {
        let tab = app.pane(pane).tab();
        let fc = if tab.search_searching {
            0
        } else {
            tab.search_hits.iter().filter(|h| h.entry.is_dir()).count()
        };
        (
            tab.filter_text.trim().to_string(),
            if tab.search_scope_label.is_empty() {
                tab.title()
            } else {
                tab.search_scope_label.clone()
            },
            tab.search_searching,
            tab.search_hits.len(),
            fc,
            tab.scroll_to_row,
        )
    };
    let file_count = hits_len.saturating_sub(folder_count);

    let mut stop_search = false;
    let mut clear_search = false;

    // Compact live search header strip: spinner hides counts until search finishes completely.
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if searching {
            ui.spinner();
            ui.label(
                egui::RichText::new(format!("Searching for \"{query}\" in {scope}..."))
                    .size(12.0)
                    .color(p.text_primary),
            );
        } else {
            let cap_note = if hits_len >= 2_000 {
                " (limit 2,000)"
            } else {
                ""
            };
            ui.label(
                egui::RichText::new(format!(
                    "{hits_len} result(s) ({folder_count} folder(s), {file_count} file(s)) for \"{query}\" in {scope}{cap_note}"
                ))
                .size(12.0)
                .color(p.text_secondary),
            );
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.small_button("Clear").clicked() {
                clear_search = true;
            }
            if searching && ui.small_button("Stop").clicked() {
                stop_search = true;
            }
        });
    });

    ui.add_space(4.0);
    let avail_w = ui.available_width();
    let show_mod = avail_w >= 720.0;
    let show_kind = avail_w >= 860.0;
    let size_w = 78.0;
    let mod_w = if show_mod { 126.0 } else { 0.0 };
    let kind_w = if show_kind { 136.0 } else { 0.0 };
    let fixed_extra = mod_w + kind_w + size_w + 34.0;
    let rem_w = (avail_w - fixed_extra).max(200.0);
    let name_w = (rem_w * 0.44).clamp(130.0, 360.0);
    let loc_w = (rem_w - name_w).max(90.0);

    // Column header bar
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let hdr = |ui: &mut egui::Ui, label: &str, w: f32, align: Align| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 22.0), Sense::hover());
            let (pos, a2) = if align == Align::Max {
                (
                    Pos2::new(r.right() - 4.0, r.center().y),
                    egui::Align2::RIGHT_CENTER,
                )
            } else {
                (
                    Pos2::new(r.left() + 6.0, r.center().y),
                    egui::Align2::LEFT_CENTER,
                )
            };
            ui.painter().text(
                pos,
                a2,
                label,
                egui::FontId::proportional(11.8),
                p.text_muted,
            );
        };
        hdr(ui, "Name", name_w, Align::Min);
        hdr(ui, "Location", loc_w, Align::Min);
        if show_mod {
            hdr(ui, "Date modified", mod_w, Align::Min);
        }
        if show_kind {
            hdr(ui, "Type", kind_w, Align::Min);
        }
        hdr(ui, "Size", size_w, Align::Max);
    });

    let sep_y = ui.cursor().top();
    ui.painter().line_segment(
        [
            Pos2::new(ui.min_rect().left(), sep_y),
            Pos2::new(ui.min_rect().left() + avail_w, sep_y),
        ],
        Stroke::new(1.0, p.border_subtle),
    );
    ui.add_space(2.0);

    if !searching && hits_len == 0 {
        ui.add_space(36.0);
        ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new("No items match your search.")
                    .size(13.5)
                    .color(p.text_muted),
            );
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(format!(
                    "Try a different keyword or press Esc to return to {scope}."
                ))
                .size(11.5)
                .color(p.text_disabled),
            );
        });
        if stop_search {
            app.stop_tab_search(pane);
        }
        if clear_search {
            app.clear_tab_search(pane);
        }
        return;
    }

    let row_height = 30.0;
    let mut shell_icon_requests: Vec<(String, PathBuf)> = Vec::new();
    let mut clicked_row: Option<(usize, PathBuf, bool, bool)> = None;
    let mut right_clicked_row: Option<(usize, PathBuf)> = None;
    let mut nav_dir: Option<PathBuf> = None;
    let mut open_file: Option<PathBuf> = None;
    let mut open_with: Option<PathBuf> = None;
    let mut open_new_tab: Option<PathBuf> = None;
    let mut open_location: Option<PathBuf> = None;
    let mut copy_clip_paths: Option<Vec<PathBuf>> = None;
    let mut cut_clip_paths: Option<Vec<PathBuf>> = None;
    let mut trash_paths: Option<Vec<PathBuf>> = None;
    let mut props_entry: Option<FileEntry> = None;
    let mut start_drag: Option<Vec<PathBuf>> = None;
    let active_drag = app.dragging_paths.clone();

    let mut scroll_area = ScrollArea::vertical()
        .id_salt(("w11_inline_search_rows", pane as u8))
        .scroll_source(
            egui::scroll_area::ScrollSource::SCROLL_BAR
                | egui::scroll_area::ScrollSource::MOUSE_WHEEL,
        )
        .auto_shrink([false, false]);
    if let Some(target_row) = scroll_to {
        scroll_area = scroll_area.vertical_scroll_offset(target_row as f32 * row_height - 80.0);
        app.pane_mut(pane).tab_mut().scroll_to_row = None;
    }

    scroll_area.show_rows(ui, row_height, hits_len, |ui, row_range| {
        for row_idx in row_range {
            let Some(hit) = app.pane(pane).tab().search_hits.get(row_idx).cloned() else {
                continue;
            };
            let entry = &hit.entry;
            let selected = app.pane(pane).tab().selected.contains(&entry.path);
            let (rect, resp) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), row_height),
                Sense::click_and_drag(),
            );
            let row_hovered =
                resp.hovered() || (ui.rect_contains_pointer(rect) && !ctx.any_popup_open());

            if selected {
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(4), p.bg_row_selected);
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::same(4),
                    Stroke::new(1.0, p.bg_row_selected_border),
                    StrokeKind::Inside,
                );
            } else if row_hovered {
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(4), p.bg_row_hover);
            }

            let icon_size = 18.0;
            let icon_rect = Rect::from_min_size(
                Pos2::new(rect.left() + 8.0, rect.center().y - icon_size * 0.5),
                Vec2::splat(icon_size),
            );
            let mut drew_shell = false;
            if let Some(cache_key) = shell_icon_cache_key(entry) {
                if let Some(tex) = app.shell_icons.get(&cache_key, false) {
                    let ts = tex.resolution_vec2();
                    let scale = (icon_size / ts.x.max(1.0)).min(icon_size / ts.y.max(1.0));
                    let dst = Rect::from_center_size(icon_rect.center(), ts * scale);
                    ui.painter().image(
                        tex.id(),
                        dst,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    if entry.category == FileCategory::Shortcut {
                        paint_shortcut_badge(ui.painter(), dst);
                    }
                    drew_shell = true;
                } else {
                    let k = (cache_key.clone(), false);
                    if !app.shell_icons.in_flight.contains(&k)
                        && !app.shell_icons.failed.contains(&k)
                        && app.shell_icons.in_flight.len() + shell_icon_requests.len() < 16
                    {
                        shell_icon_requests.push((cache_key, entry.path.clone()));
                    }
                }
            }
            if !drew_shell {
                paint_entry_icon(ui.painter(), icon_rect, entry.category, p);
            }

            let text_left = icon_rect.right() + 8.0;
            let max_name_chars =
                ((name_w - (text_left - rect.left()) - 6.0) / 6.7).max(8.0) as usize;
            ui.painter().text(
                Pos2::new(text_left, rect.center().y),
                egui::Align2::LEFT_CENTER,
                truncate_str(&entry.safe_display_name(), max_name_chars),
                egui::FontId::proportional(12.5),
                p.text_primary,
            );

            let mut x = rect.left() + name_w + 8.0;
            let max_loc_chars = ((loc_w - 8.0) / 6.2).max(8.0) as usize;
            ui.painter().text(
                Pos2::new(x, rect.center().y),
                egui::Align2::LEFT_CENTER,
                truncate_str(&hit.parent_display, max_loc_chars),
                egui::FontId::proportional(11.8),
                p.text_muted,
            );
            x += loc_w + 4.0;

            if show_mod {
                ui.painter().text(
                    Pos2::new(x + 4.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    &entry.modified_label,
                    egui::FontId::proportional(12.0),
                    p.text_secondary,
                );
                x += mod_w + 4.0;
            }
            if show_kind {
                let kind_text = match hit.match_kind {
                    SearchMatchKind::Name => entry.kind_label().to_string(),
                    SearchMatchKind::Metadata => format!("{}  • Metadata", entry.kind_label()),
                    SearchMatchKind::Content => format!("{}  • Content", entry.kind_label()),
                };
                ui.painter().text(
                    Pos2::new(x + 4.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    kind_text,
                    egui::FontId::proportional(11.8),
                    if hit.match_kind == SearchMatchKind::Content {
                        p.accent
                    } else {
                        p.text_secondary
                    },
                );
                x += kind_w + 4.0;
            }
            let size_text = if entry.is_dir() {
                String::new()
            } else {
                entry.size.map(format_size).unwrap_or_default()
            };
            ui.painter().text(
                Pos2::new(x + size_w - 6.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                size_text,
                egui::FontId::proportional(12.0),
                p.text_secondary,
            );

            if resp.clicked() {
                let mods = ui.input(|i| i.modifiers);
                clicked_row = Some((
                    row_idx,
                    entry.path.clone(),
                    mods.ctrl || mods.command,
                    mods.shift,
                ));
            }
            if resp.double_clicked() {
                if entry.is_dir() {
                    nav_dir = Some(entry.path.clone());
                } else {
                    open_file = Some(entry.path.clone());
                }
            }
            if resp.middle_clicked() && entry.is_dir() {
                open_new_tab = Some(entry.path.clone());
            }
            if resp.secondary_clicked() {
                right_clicked_row = Some((row_idx, entry.path.clone()));
            }
            if resp.dragged() && active_drag.is_none() && ui.input(|i| i.pointer.primary_down()) {
                let drag_ok = ui.input(|i| {
                    if let (Some(orig), Some(cur)) =
                        (i.pointer.press_origin(), i.pointer.hover_pos())
                    {
                        orig.distance(cur) >= 6.0
                    } else {
                        false
                    }
                });
                if drag_ok {
                    let paths = if selected {
                        app.pane(pane).tab().selected_paths_ordered()
                    } else {
                        vec![entry.path.clone()]
                    };
                    start_drag = Some(paths);
                }
            }

            let entry_clone = entry.clone();
            let sel_paths = if selected {
                app.pane(pane).tab().selected_paths_ordered()
            } else {
                vec![entry.path.clone()]
            };
            resp.context_menu(|ui| {
                ui.set_min_width(220.0);
                if menu_item(ui, "Open", "Enter", false, p) {
                    if entry_clone.is_dir() {
                        nav_dir = Some(entry_clone.path.clone());
                    } else {
                        open_file = Some(entry_clone.path.clone());
                    }
                    ui.close();
                }
                if menu_item(ui, "Open file location", "", false, p) {
                    open_location = Some(entry_clone.path.clone());
                    ui.close();
                }
                if entry_clone.is_dir() {
                    if menu_item(ui, "Open in new tab", "", false, p) {
                        open_new_tab = Some(entry_clone.path.clone());
                        ui.close();
                    }
                } else if menu_item(ui, "Open with...", "", false, p) {
                    open_with = Some(entry_clone.path.clone());
                    ui.close();
                }
                ui.separator();
                if menu_item(ui, "Cut", "Ctrl+X", false, p) {
                    cut_clip_paths = Some(sel_paths.clone());
                    ui.close();
                }
                if menu_item(ui, "Copy", "Ctrl+C", false, p) {
                    copy_clip_paths = Some(sel_paths.clone());
                    ui.close();
                }
                if menu_item(ui, "Copy as path", "", false, p) {
                    let text = sel_paths
                        .iter()
                        .map(|sp| sp.to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("\n");
                    ui.ctx().copy_text(text);
                    ui.close();
                }
                ui.separator();
                if menu_item(ui, "Delete", "Del", false, p) {
                    trash_paths = Some(sel_paths.clone());
                    ui.close();
                }
                if menu_item(ui, "Properties", "Alt+Enter", false, p) {
                    props_entry = Some(entry_clone.clone());
                    ui.close();
                }
            });
        }
    });

    for (cache_key, path) in shell_icon_requests {
        app.request_shell_icon(cache_key, path, false, ctx);
    }

    if let Some((row_idx, path, ctrl, shift)) = clicked_row {
        app.active_pane = pane;
        let tab = app.pane_mut(pane).tab_mut();
        if shift {
            if let Some(anchor) = tab.anchor_row {
                let (lo, hi) = if anchor <= row_idx {
                    (anchor, row_idx)
                } else {
                    (row_idx, anchor)
                };
                if !ctrl {
                    tab.selected.clear();
                }
                for r in lo..=hi {
                    if let Some(h) = tab.search_hits.get(r) {
                        tab.selected.insert(h.entry.path.clone());
                    }
                }
            } else {
                tab.selected.clear();
                tab.selected.insert(path);
                tab.anchor_row = Some(row_idx);
            }
        } else if ctrl {
            if !tab.selected.remove(&path) {
                tab.selected.insert(path);
            }
            tab.anchor_row = Some(row_idx);
        } else {
            tab.selected.clear();
            tab.selected.insert(path);
            tab.anchor_row = Some(row_idx);
        }
        tab.focused_row = Some(row_idx);
    }

    if let Some((row_idx, path)) = right_clicked_row {
        app.active_pane = pane;
        let tab = app.pane_mut(pane).tab_mut();
        if !tab.selected.contains(&path) {
            tab.selected.clear();
            tab.selected.insert(path);
            tab.anchor_row = Some(row_idx);
        }
        tab.focused_row = Some(row_idx);
    }

    if let Some(paths) = start_drag {
        app.dragging_paths = Some(paths);
    }
    if stop_search {
        app.stop_tab_search(pane);
    }
    if clear_search {
        app.clear_tab_search(pane);
    }
    if let Some(dir) = nav_dir {
        app.clear_tab_search(pane);
        app.navigate_to(pane, dir, ctx);
    }
    if let Some(file) = open_file {
        app.open_file_async(file, ctx);
    }
    if let Some(file) = open_with {
        app.open_with_async(file, ctx);
    }
    if let Some(dir) = open_new_tab {
        app.open_in_new_tab(pane, TabLocation::Dir(dir), ctx);
    }
    if let Some(path) = open_location {
        if let Some(parent) = path.parent().map(|pp| pp.to_path_buf()) {
            app.clear_tab_search(pane);
            app.navigate_to(pane, parent, ctx);
            let tab = app.pane_mut(pane).tab_mut();
            tab.selected.clear();
            tab.selected.insert(path);
        }
    }
    if let Some(paths) = copy_clip_paths {
        app.copy_paths_to_clipboard(paths, ClipboardMode::Copy);
    }
    if let Some(paths) = cut_clip_paths {
        app.copy_paths_to_clipboard(paths, ClipboardMode::Cut);
    }
    if let Some(paths) = trash_paths {
        app.request_trash_dialog(paths);
    }
    if let Some(entry) = props_entry {
        app.open_dialog(DialogKind::Properties {
            entry,
            dir_size: None,
        });
    }
}

pub fn render_command_palette(app: &mut RDirApp, ctx: &egui::Context, p: &Palette) {
    if !app.command_palette_open {
        return;
    }
    let actions = app.palette_actions();
    let query = app.command_palette_query.trim().to_ascii_lowercase();
    let filtered: Vec<_> = actions
        .into_iter()
        .filter(|(_, label, _)| query.is_empty() || label.to_ascii_lowercase().contains(&query))
        .collect();

    if !filtered.is_empty() && app.command_palette_selected >= filtered.len() {
        app.command_palette_selected = 0;
    }
    if ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) && !filtered.is_empty() {
        app.command_palette_selected = (app.command_palette_selected + 1) % filtered.len();
    }
    if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) && !filtered.is_empty() {
        app.command_palette_selected =
            (app.command_palette_selected + filtered.len() - 1) % filtered.len();
    }

    let mut run_id: Option<&'static str> = None;
    let mut close = false;

    egui::Window::new("Command Palette")
        .title_bar(false)
        .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 96.0))
        .fixed_size(Vec2::new(470.0, 340.0))
        .frame(
            egui::Frame::new()
                .fill(p.bg_menu)
                .stroke(Stroke::new(1.0, p.accent))
                .corner_radius(CornerRadius::same(8))
                .shadow(ctx.global_style().visuals.popup_shadow)
                .inner_margin(Margin::same(12)),
        )
        .show(ctx, |ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut app.command_palette_query)
                    .desired_width(f32::INFINITY)
                    .hint_text("Type a command..."),
            );
            if app.command_palette_focus {
                edit.request_focus();
                app.command_palette_focus = false;
            }
            if edit.changed() {
                app.command_palette_selected = 0;
            }
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                if let Some((id, _, _)) = filtered.get(app.command_palette_selected) {
                    run_id = Some(id);
                }
            }
            ui.add_space(6.0);
            ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for (i, (id, label, shortcut)) in filtered.iter().enumerate() {
                    let is_sel = i == app.command_palette_selected;
                    let (r, resp) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
                    if is_sel {
                        ui.painter()
                            .rect_filled(r, CornerRadius::same(4), p.bg_row_selected);
                    } else if resp.hovered() {
                        ui.painter()
                            .rect_filled(r, CornerRadius::same(4), p.bg_row_hover);
                    }
                    ui.painter().text(
                        Pos2::new(r.left() + 10.0, r.center().y),
                        egui::Align2::LEFT_CENTER,
                        *label,
                        egui::FontId::proportional(12.8),
                        p.text_primary,
                    );
                    if !shortcut.is_empty() {
                        ui.painter().text(
                            Pos2::new(r.right() - 10.0, r.center().y),
                            egui::Align2::RIGHT_CENTER,
                            *shortcut,
                            egui::FontId::proportional(11.0),
                            p.text_muted,
                        );
                    }
                    if resp.clicked() {
                        run_id = Some(id);
                    }
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("↑↓ Navigate  •  Enter Run  •  Esc Close")
                        .size(11.0)
                        .color(p.text_muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("Close").clicked() {
                        close = true;
                    }
                });
            });
        });

    if let Some(id) = run_id {
        app.run_palette_action(id, ctx);
    } else if close {
        app.command_palette_open = false;
    }
}

pub fn render_dialogs(app: &mut RDirApp, ctx: &egui::Context, p: &Palette) {
    let Some(mut dialog) = app.dialog.take() else {
        return;
    };

    let mut keep_open = true;
    let mut focus_next = app.dialog_focus_pending;
    app.dialog_focus_pending = false;

    let mut on_new_folder: Option<(PathBuf, String)> = None;
    let mut on_new_file: Option<(PathBuf, String)> = None;
    let mut on_trash: Option<Vec<PathBuf>> = None;
    let mut on_perm_del: Option<Vec<PathBuf>> = None;
    let mut on_calc_size: Option<PathBuf> = None;
    let mut on_conflict_choice: Option<(
        PendingConflictOp,
        Vec<PathBuf>,
        PathBuf,
        rdir_core::ConflictPolicy,
        bool,
    )> = None;

    // Modal backdrop prevents clicks from reaching panels behind active confirmation dialogs.
    let screen = ctx.viewport_rect();
    egui::Area::new(Id::unique("w11_modal_backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (r, _) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
            ui.painter()
                .rect_filled(r, CornerRadius::ZERO, Color32::from_black_alpha(120));
        });

    let mut on_confirm_close = false;
    let mut on_confirm_unc: Option<(PaneId, PathBuf, bool)> = None;
    let mut on_confirm_unc_transfer: Option<(PendingConflictOp, Vec<PathBuf>, PathBuf, bool)> =
        None;
    let mut on_confirm_ext: Option<(PaneId, PathBuf, String)> = None;

    match &mut dialog {
        DialogKind::NewFolder { parent, name } => {
            egui::Window::new("New folder")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    let edit = ui.add(egui::TextEdit::singleline(name).desired_width(300.0));
                    if focus_next {
                        edit.request_focus();
                        focus_next = false;
                    }
                    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Create").clicked() || enter {
                            on_new_folder = Some((parent.clone(), name.clone()));
                            keep_open = false;
                        }
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                    });
                });
        }
        DialogKind::NewFile { parent, name } => {
            egui::Window::new("New file")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    let edit = ui.add(egui::TextEdit::singleline(name).desired_width(300.0));
                    if focus_next {
                        edit.request_focus();
                        focus_next = false;
                    }
                    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Create").clicked() || enter {
                            on_new_file = Some((parent.clone(), name.clone()));
                            keep_open = false;
                        }
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                    });
                });
        }
        DialogKind::ConfirmTrash { paths } => {
            let has_sys = paths
                .iter()
                .any(|sp| rdir_core::is_protected_system_path(sp));
            egui::Window::new("Delete File")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.set_max_width(440.0);
                    ui.label(format!(
                        "Are you sure you want to move {} item(s) to the Recycle Bin?",
                        paths.len()
                    ));
                    if has_sys {
                        ui.add_space(4.0);
                        ui.colored_label(
                            p.danger,
                            "Warning: Selection includes a protected Windows system folder!",
                        );
                    }
                    ui.add_space(6.0);
                    for sp in paths.iter().take(8) {
                        let name = sp
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| sp.to_string_lossy().into_owned());
                        ui.label(
                            egui::RichText::new(format!(
                                "• {}  ({})",
                                rdir_core::sanitize_display_name(&name),
                                truncate_str(
                                    &sp.parent()
                                        .map(|pp| pp.to_string_lossy().into_owned())
                                        .unwrap_or_default(),
                                    34
                                )
                            ))
                            .size(11.5)
                            .color(p.text_secondary),
                        );
                    }
                    if paths.len() > 8 {
                        ui.label(
                            egui::RichText::new(format!("... and {} more", paths.len() - 8))
                                .size(11.5)
                                .color(p.text_muted),
                        );
                    }
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("You can restore them from the Recycle Bin later.")
                            .size(11.5)
                            .color(p.text_muted),
                    );
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button("Yes").clicked() {
                            on_trash = Some(paths.clone());
                            keep_open = false;
                        }
                        if ui.button("No").clicked() {
                            keep_open = false;
                        }
                    });
                });
        }
        DialogKind::ConfirmPermanentDelete { paths } => {
            let has_sys = paths
                .iter()
                .any(|sp| rdir_core::is_protected_system_path(sp));
            egui::Window::new("Delete Permanently")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.set_max_width(440.0);
                    ui.colored_label(
                        p.danger,
                        format!(
                            "Permanently delete {} item(s)? This cannot be undone!",
                            paths.len()
                        ),
                    );
                    if has_sys {
                        ui.add_space(4.0);
                        ui.colored_label(
                            p.danger,
                            "CRITICAL: Selection includes a protected Windows system folder!",
                        );
                    }
                    ui.add_space(6.0);
                    for sp in paths.iter().take(8) {
                        let name = sp
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| sp.to_string_lossy().into_owned());
                        ui.label(
                            egui::RichText::new(format!(
                                "• {}  ({})",
                                rdir_core::sanitize_display_name(&name),
                                truncate_str(
                                    &sp.parent()
                                        .map(|pp| pp.to_string_lossy().into_owned())
                                        .unwrap_or_default(),
                                    34
                                )
                            ))
                            .size(11.5)
                            .color(p.text_secondary),
                        );
                    }
                    if paths.len() > 8 {
                        ui.label(
                            egui::RichText::new(format!("... and {} more", paths.len() - 8))
                                .size(11.5)
                                .color(p.text_muted),
                        );
                    }
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui
                            .button(egui::RichText::new("Delete forever").color(p.danger))
                            .clicked()
                        {
                            on_perm_del = Some(paths.clone());
                            keep_open = false;
                        }
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                    });
                });
        }
        DialogKind::ConfirmCloseWithTasks => {
            egui::Window::new("File Operation in Progress")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label("One or more file operations are still running.");
                    ui.label(
                        egui::RichText::new(
                            "Closing now will request cancellation and may leave partial files.",
                        )
                        .size(11.5)
                        .color(p.text_muted),
                    );
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button("Keep RDir open").clicked() {
                            keep_open = false;
                        }
                        if ui
                            .button(egui::RichText::new("Cancel tasks & exit").color(p.danger))
                            .clicked()
                        {
                            on_confirm_close = true;
                            keep_open = false;
                        }
                    });
                });
        }
        DialogKind::OpErrorReport { label, errors } => {
            egui::Window::new("Operation Completed With Errors")
                .collapsible(false)
                .resizable(true)
                .default_width(480.0)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.colored_label(
                        p.danger,
                        format!("{label}: {} error(s) occurred.", errors.len()),
                    );
                    ui.add_space(6.0);
                    ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        for err in errors.iter() {
                            ui.label(
                                egui::RichText::new(format!("• {err}"))
                                    .size(11.5)
                                    .color(p.text_secondary),
                            );
                        }
                    });
                    ui.add_space(10.0);
                    if ui.button("Close").clicked() {
                        keep_open = false;
                    }
                });
        }
        DialogKind::ConfirmUncNavigation {
            pane,
            path,
            new_tab,
        } => {
            egui::Window::new("Open Network Location")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.set_max_width(420.0);
                    ui.label(
                        "Connecting to a remote network path will authenticate with the server:",
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(path.to_string_lossy().as_ref())
                            .monospace()
                            .size(11.5)
                            .color(p.accent),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("Only continue if you trust this server.")
                            .size(11.5)
                            .color(p.text_muted),
                    );
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button("Open").clicked() {
                            on_confirm_unc = Some((*pane, path.clone(), *new_tab));
                            keep_open = false;
                        }
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                    });
                });
        }
        DialogKind::ConfirmUncTransfer {
            op,
            sources,
            dest_dir,
            from_os_cut,
        } => {
            let verb = match op {
                PendingConflictOp::Copy => "Copying",
                PendingConflictOp::Move => "Moving",
            };
            egui::Window::new("Confirm Network Transfer")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.set_max_width(440.0);
                    ui.label(format!(
                        "{verb} {} item(s) involving a remote network path will authenticate with the server:",
                        sources.len()
                    ));
                    ui.add_space(4.0);
                    for sp in sources.iter().take(4) {
                        ui.label(
                            egui::RichText::new(format!("• {}", truncate_str(&sp.to_string_lossy(), 54)))
                                .monospace()
                                .size(11.0)
                                .color(p.text_secondary),
                        );
                    }
                    if sources.len() > 4 {
                        ui.label(
                            egui::RichText::new(format!("... and {} more", sources.len() - 4))
                                .size(11.0)
                                .color(p.text_muted),
                        );
                    }
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "Destination: {}",
                            truncate_str(&dest_dir.to_string_lossy(), 54)
                        ))
                        .monospace()
                        .size(11.0)
                        .color(p.accent),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("Only continue if you trust this server.")
                            .size(11.5)
                            .color(p.text_muted),
                    );
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button("Continue").clicked() {
                            on_confirm_unc_transfer = Some((
                                *op,
                                sources.clone(),
                                dest_dir.clone(),
                                *from_os_cut,
                            ));
                            keep_open = false;
                        }
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                    });
                });
        }
        DialogKind::ConfirmExtensionChange {
            pane,
            path,
            new_name,
            old_ext,
            new_ext,
        } => {
            egui::Window::new("Change File Extension?")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.set_max_width(420.0);
                    ui.label(format!(
                        "Changing extension from '.{old_ext}' to '.{new_ext}' may make the file unusable or change how it opens."
                    ));
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button("Change").clicked() {
                            on_confirm_ext = Some((*pane, path.clone(), new_name.clone()));
                            keep_open = false;
                        }
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                    });
                });
        }
        DialogKind::Properties { entry, dir_size } => {
            egui::Window::new(format!(
                "{} Properties",
                truncate_str(&entry.safe_display_name(), 26)
            ))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::Grid::new("w11_props_grid")
                    .spacing([14.0, 8.0])
                    .show(ui, |ui| {
                        ui.label("Name:");
                        ui.label(entry.safe_display_name());
                        ui.end_row();

                        ui.label("Location:");
                        ui.label(entry.path.to_string_lossy().as_ref());
                        ui.end_row();

                        ui.label("Type:");
                        ui.label(entry.kind_label());
                        ui.end_row();

                        ui.label("Size:");
                        if entry.is_dir() {
                            if let Some(sz) = dir_size {
                                ui.label(format_size(*sz));
                            } else if ui.small_button("Calculate").clicked() {
                                on_calc_size = Some(entry.path.clone());
                            }
                        } else {
                            ui.label(entry.size.map(format_size).unwrap_or_else(|| "—".into()));
                        }
                        ui.end_row();

                        ui.label("Modified:");
                        ui.label(&entry.modified_label);
                        ui.end_row();

                        ui.label("Attributes:");
                        ui.label(if entry.readonly {
                            "Read-only"
                        } else {
                            "Normal"
                        });
                        ui.end_row();
                    });
                ui.add_space(12.0);
                if ui.button("OK").clicked() {
                    keep_open = false;
                }
            });
        }
        DialogKind::ResolveConflict {
            op,
            sources,
            dest_dir,
            conflicts,
            from_os_cut,
        } => {
            egui::Window::new("Replace or Skip Files")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label(format!(
                        "The destination already has {} item(s) with the same name:",
                        conflicts.len()
                    ));
                    ui.add_space(4.0);
                    for name in conflicts.iter().take(6) {
                        ui.label(
                            egui::RichText::new(format!("• {name}"))
                                .size(12.0)
                                .color(p.text_secondary),
                        );
                    }
                    if conflicts.len() > 6 {
                        ui.label(
                            egui::RichText::new(format!("... and {} more", conflicts.len() - 6))
                                .size(11.5)
                                .color(p.text_muted),
                        );
                    }
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button("Replace").clicked() {
                            on_conflict_choice = Some((
                                *op,
                                sources.clone(),
                                dest_dir.clone(),
                                rdir_core::ConflictPolicy::Overwrite,
                                *from_os_cut,
                            ));
                            keep_open = false;
                        }
                        if ui.button("Keep both").clicked() {
                            on_conflict_choice = Some((
                                *op,
                                sources.clone(),
                                dest_dir.clone(),
                                rdir_core::ConflictPolicy::AutoRename,
                                *from_os_cut,
                            ));
                            keep_open = false;
                        }
                        if ui.button("Skip").clicked() {
                            on_conflict_choice = Some((
                                *op,
                                sources.clone(),
                                dest_dir.clone(),
                                rdir_core::ConflictPolicy::Skip,
                                *from_os_cut,
                            ));
                            keep_open = false;
                        }
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                    });
                });
        }
        DialogKind::About => {
            egui::Window::new("About RDir")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.heading(concat!("RDir v", env!("CARGO_PKG_VERSION")));
                    ui.label(
                        egui::RichText::new("Created by Kings-Bilbil")
                            .strong()
                            .size(12.5)
                            .color(p.accent),
                    );
                    ui.add_space(4.0);
                    ui.label("Ultra-fast, lightweight, open-source file explorer in pure Rust.");
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(
                            "UI: Windows 11 Fluent style on eframe/egui (DirectX 12 wgpu, zero WebView)",
                        )
                        .size(11.5)
                        .color(p.text_secondary),
                    );
                    ui.label(
                        egui::RichText::new("License: MIT (free to use, modify, and distribute)")
                            .size(11.5)
                            .color(p.text_secondary),
                    );
                    ui.label(
                        egui::RichText::new("Repository: https://github.com/Kings-Bilbil/RDir")
                            .size(11.5)
                            .color(p.text_muted),
                    );
                    ui.add_space(10.0);
                    if ui.button("Close").clicked() {
                        keep_open = false;
                    }
                });
        }
    }

    if keep_open {
        app.dialog = Some(dialog);
        app.dialog_focus_pending = focus_next;
    }
    if let Some((parent, name)) = on_new_folder {
        app.run_new_folder(parent, name, ctx);
    }
    if let Some((parent, name)) = on_new_file {
        app.run_new_file(parent, name, ctx);
    }
    if let Some(paths) = on_trash {
        app.start_trash(paths, ctx);
    }
    if let Some(paths) = on_perm_del {
        app.start_permanent_delete(paths, ctx);
    }
    if let Some(dir) = on_calc_size {
        app.request_folder_size(app.active_pane, dir, ctx);
    }
    if on_confirm_close {
        for task in &app.active_tasks {
            task.cancel.store(true, Ordering::Relaxed);
        }
        app.allow_close_now = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    if let Some((pane, path, new_tab)) = on_confirm_unc {
        if new_tab {
            app.open_in_new_tab_confirmed_unc(pane, path, ctx);
        } else {
            app.navigate_to_confirmed_unc(pane, path, ctx);
        }
    }
    if let Some((op, sources, dest_dir, from_os_cut)) = on_confirm_unc_transfer {
        app.continue_transfer_after_unc_confirm(op, sources, dest_dir, from_os_cut, ctx);
    }
    if let Some((pane, path, new_name)) = on_confirm_ext {
        app.execute_rename_confirmed(pane, path, new_name, ctx);
    }
    if let Some((op, sources, dest_dir, policy, from_os_cut)) = on_conflict_choice {
        match op {
            PendingConflictOp::Copy => app.execute_copy(sources, dest_dir, policy, ctx),
            PendingConflictOp::Move => {
                app.execute_move_internal(sources, dest_dir, policy, from_os_cut, ctx)
            }
        }
    }
}

pub fn render_progress_toast(app: &mut RDirApp, ctx: &egui::Context, p: &Palette) {
    if app.active_tasks.is_empty() {
        return;
    }
    egui::Area::new(Id::unique("w11_progress_toast"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-16.0, -34.0))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(p.bg_menu)
                .stroke(Stroke::new(1.0, p.accent))
                .corner_radius(CornerRadius::same(8))
                .shadow(ctx.global_style().visuals.popup_shadow)
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_min_width(300.0);
                    for task in &app.active_tasks {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(&task.label)
                                    .size(12.5)
                                    .color(p.text_primary),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("Cancel").clicked() {
                                    task.cancel.store(true, Ordering::Relaxed);
                                }
                            });
                        });
                        if let Some(prog) = &task.progress {
                            let frac = if prog.total_bytes > 0 {
                                (prog.done_bytes as f32 / prog.total_bytes as f32).clamp(0.0, 1.0)
                            } else {
                                (prog.done_items as f32 / prog.total_items.max(1) as f32)
                                    .clamp(0.0, 1.0)
                            };
                            ui.add(egui::ProgressBar::new(frac).show_percentage());
                            ui.label(
                                egui::RichText::new(truncate_str(&prog.current_name, 38))
                                    .size(11.0)
                                    .color(p.text_muted),
                            );
                        } else {
                            ui.spinner();
                        }
                    }
                });
        });
}
