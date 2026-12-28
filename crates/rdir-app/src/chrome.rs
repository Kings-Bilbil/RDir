use std::path::{Path, PathBuf};

use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, Layout, Margin, Pos2, Rect, ResizeDirection,
    ScrollArea, Sense, Stroke, StrokeKind, Vec2, ViewportCommand,
};
use rdir_core::{format_size, FileCategory, SortKey, SortOrder, ViewMode};

use crate::app::RDirApp;
use crate::icons::{
    paint_drive_icon, paint_entry_icon, paint_home_icon, paint_star_icon, paint_this_pc_icon,
    paint_ui_icon, UiIcon,
};
use crate::state::{ClipboardMode, DialogKind, TabLocation};
use crate::theme::Palette;

/// Invisible 5px resize grip along all 4 edges & corners for the borderless Win11 window.
pub fn handle_window_resize_edges(ctx: &egui::Context, is_maximized: bool) {
    if is_maximized || ctx.any_popup_open() {
        return;
    }
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let screen = ctx.viewport_rect();
    let m = 5.0;
    let left = pos.x <= screen.left() + m;
    let right = pos.x >= screen.right() - m;
    let top = pos.y <= screen.top() + m;
    let bottom = pos.y >= screen.bottom() - m;

    let hit = match (left, right, top, bottom) {
        (true, false, true, false) => Some((ResizeDirection::NorthWest, CursorIcon::ResizeNwSe)),
        (false, true, true, false) => Some((ResizeDirection::NorthEast, CursorIcon::ResizeNeSw)),
        (true, false, false, true) => Some((ResizeDirection::SouthWest, CursorIcon::ResizeNeSw)),
        (false, true, false, true) => Some((ResizeDirection::SouthEast, CursorIcon::ResizeNwSe)),
        (true, false, false, false) => Some((ResizeDirection::West, CursorIcon::ResizeHorizontal)),
        (false, true, false, false) => Some((ResizeDirection::East, CursorIcon::ResizeHorizontal)),
        (false, false, true, false) => Some((ResizeDirection::North, CursorIcon::ResizeVertical)),
        (false, false, false, true) => Some((ResizeDirection::South, CursorIcon::ResizeVertical)),
        _ => None,
    };

    if let Some((dir, cursor)) = hit {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
    }
}

/// Zone 1: Windows 11 integrated tab strip + window caption controls (38px high).
pub fn render_title_tab_bar(
    app: &mut RDirApp,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &Palette,
) {
    let active_pane = app.active_pane;
    let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    let bar_h = 38.0;

    let (full_rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), bar_h), Sense::hover());
    let caption_w = 46.0 * 3.0;
    let tabs_max_x = (full_rect.right() - caption_w - 8.0).max(full_rect.left() + 120.0);

    // Draw tabs from left to right, seated flush at the bottom of the titlebar.
    let tab_count = app.pane(active_pane).tabs.len();
    let active_idx = app.pane(active_pane).active_tab;
    let mut x = full_rect.left() + 8.0;
    let avail_for_tabs = (tabs_max_x - x - 34.0).max(96.0);
    let tab_w = (avail_for_tabs / tab_count.max(1) as f32).clamp(56.0, 224.0);
    let tab_h = 32.0;
    let tab_top = full_rect.bottom() - tab_h;

    let mut switch_to = None;
    let mut close_idx = None;
    let mut reorder_to: Option<(usize, usize)> = None;
    let mut tab_ctx_action: Option<(usize, &'static str)> = None;

    for idx in 0..tab_count {
        let loc = app.pane(active_pane).tabs[idx].location.clone();
        let title = rdir_core::sanitize_display_name(&loc.title());
        let is_active = idx == active_idx;
        // Keep tab rendering strictly inside tabs_max_x so it never overlaps caption buttons.
        if x + 28.0 > tabs_max_x {
            break;
        }
        let clipped_tab_w = tab_w.min((tabs_max_x - x).max(28.0));
        let rect = Rect::from_min_size(Pos2::new(x, tab_top), Vec2::new(clipped_tab_w, tab_h));
        let resp = ui.interact(
            rect,
            ui.scope_id().with(("w11_tab", idx)),
            Sense::click_and_drag(),
        );

        if resp.drag_started() {
            app.dragging_tab = Some(idx);
        }
        if app.dragging_tab == Some(idx) && ctx.input(|i| i.pointer.any_down()) {
            if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
                let rel = ((pos.x - (full_rect.left() + 8.0)) / tab_w).floor() as isize;
                let target = rel.clamp(0, (tab_count.saturating_sub(1)) as isize) as usize;
                if target != idx {
                    reorder_to = Some((idx, target));
                }
            }
        }

        // Close button rect inside tab (shown on active tab, or on hover for inactive tabs)
        let tab_hovered = resp.hovered() || ui.rect_contains_pointer(rect);
        let show_close = tab_count > 1 && (is_active || tab_hovered);
        let close_rect = Rect::from_center_size(
            Pos2::new(rect.right() - 16.0, rect.center().y),
            Vec2::new(20.0, 20.0),
        );
        let close_resp = if show_close {
            Some(ui.interact(
                close_rect,
                ui.scope_id().with(("w11_tab_x", idx)),
                Sense::click(),
            ))
        } else {
            None
        };

        let bg = if is_active {
            p.bg_tab_active
        } else if tab_hovered {
            p.bg_tab_hover
        } else {
            Color32::TRANSPARENT
        };

        if is_active {
            let radius = CornerRadius {
                nw: 8,
                ne: 8,
                sw: 0,
                se: 0,
            };
            ui.painter().rect_filled(rect, radius, bg);
            // Subtle top & side border matching Win11 active tab merge
            ui.painter().line_segment(
                [
                    Pos2::new(rect.left() + 8.0, rect.top()),
                    Pos2::new(rect.right() - 8.0, rect.top()),
                ],
                Stroke::new(1.0, p.border),
            );
            ui.painter().line_segment(
                [
                    Pos2::new(rect.left(), rect.top() + 8.0),
                    Pos2::new(rect.left(), rect.bottom()),
                ],
                Stroke::new(1.0, p.border),
            );
            ui.painter().line_segment(
                [
                    Pos2::new(rect.right(), rect.top() + 8.0),
                    Pos2::new(rect.right(), rect.bottom()),
                ],
                Stroke::new(1.0, p.border),
            );
        } else if bg != Color32::TRANSPARENT {
            ui.painter()
                .rect_filled(rect.shrink2(Vec2::new(2.0, 3.0)), CornerRadius::same(6), bg);
        } else if idx + 1 != active_idx && idx + 1 < tab_count {
            // Thin vertical separator between adjacent inactive tabs
            ui.painter().line_segment(
                [
                    Pos2::new(rect.right(), rect.center().y - 7.0),
                    Pos2::new(rect.right(), rect.center().y + 7.0),
                ],
                Stroke::new(1.0, p.border),
            );
        }

        // Tiny location icon
        let icon_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 10.0, rect.center().y - 7.0),
            Vec2::new(14.0, 14.0),
        );
        paint_location_icon(ui.painter(), icon_rect, &loc, p);

        // Tab title
        let text_max = if show_close {
            tab_w - 58.0
        } else {
            tab_w - 38.0
        };
        let max_chars = (text_max / 6.7).max(6.0) as usize;
        ui.painter().text(
            Pos2::new(rect.left() + 30.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            truncate_str(&title, max_chars),
            egui::FontId::proportional(12.2),
            if is_active {
                p.text_primary
            } else {
                p.text_secondary
            },
        );

        // Close glyph
        if let Some(cr) = close_resp {
            if cr.hovered() {
                ui.painter()
                    .rect_filled(close_rect, CornerRadius::same(4), p.bg_pill_hover);
            }
            paint_ui_icon(
                ui.painter(),
                close_rect.shrink(5.0),
                UiIcon::Close,
                if cr.hovered() {
                    p.text_primary
                } else {
                    p.text_muted
                },
            );
            if cr.clicked() {
                close_idx = Some(idx);
            } else if resp.clicked() {
                switch_to = Some(idx);
            }
        } else if resp.clicked() {
            switch_to = Some(idx);
        }

        if resp.middle_clicked() && tab_count > 1 {
            close_idx = Some(idx);
        }

        let has_closed = !app.closed_tabs.is_empty();
        resp.context_menu(|ui| {
            ui.set_min_width(195.0);
            if menu_item(ui, "New tab", "Ctrl+T", false, p) {
                tab_ctx_action = Some((idx, "new"));
                ui.close();
            }
            if menu_item(ui, "Duplicate tab", "", false, p) {
                tab_ctx_action = Some((idx, "dup"));
                ui.close();
            }
            if has_closed && menu_item(ui, "Reopen closed tab", "Ctrl+Shift+T", false, p) {
                tab_ctx_action = Some((idx, "reopen"));
                ui.close();
            }
            ui.separator();
            if tab_count > 1 && menu_item(ui, "Close tab", "Ctrl+W", false, p) {
                tab_ctx_action = Some((idx, "close"));
                ui.close();
            }
            if tab_count > 1 && menu_item(ui, "Close other tabs", "", false, p) {
                tab_ctx_action = Some((idx, "close_others"));
                ui.close();
            }
        });

        x += tab_w;
    }

    if app.dragging_tab.is_some() && !ctx.input(|i| i.pointer.any_down()) {
        app.dragging_tab = None;
    }
    if let Some((from, to)) = reorder_to {
        app.move_tab(active_pane, from, to);
        app.dragging_tab = Some(to);
    }
    if let Some((idx, act)) = tab_ctx_action {
        match act {
            "new" => app.new_tab(active_pane, ctx),
            "dup" => app.duplicate_tab(active_pane, idx, ctx),
            "reopen" => app.reopen_closed_tab(ctx),
            "close" => app.close_tab(active_pane, idx, ctx),
            "close_others" => app.close_other_tabs(active_pane, idx, ctx),
            _ => {}
        }
    }

    // New tab (+) button right next to the last tab
    let plus_rect = Rect::from_min_size(
        Pos2::new(x + 4.0, full_rect.bottom() - 29.0),
        Vec2::new(28.0, 26.0),
    );
    let plus_resp = ui
        .interact(plus_rect, ui.scope_id().with("w11_new_tab"), Sense::click())
        .on_hover_text("New tab (Ctrl+T)");
    if plus_resp.hovered() {
        ui.painter()
            .rect_filled(plus_rect, CornerRadius::same(5), p.bg_tab_hover);
    }
    paint_ui_icon(
        ui.painter(),
        plus_rect.shrink(7.0),
        UiIcon::Plus,
        if plus_resp.hovered() {
            p.text_primary
        } else {
            p.text_secondary
        },
    );
    if plus_resp.clicked() {
        app.new_tab(active_pane, ctx);
    }

    // Draggable empty titlebar area between (+) and caption buttons
    let drag_left = plus_rect.right() + 4.0;
    let drag_right = full_rect.right() - caption_w;
    if drag_right > drag_left {
        let drag_rect = Rect::from_min_max(
            Pos2::new(drag_left, full_rect.top()),
            Pos2::new(drag_right, full_rect.bottom()),
        );
        let drag_resp = ui.interact(
            drag_rect,
            ui.scope_id().with("w11_drag"),
            Sense::click_and_drag(),
        );
        if drag_resp.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if drag_resp.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_maximized));
        }
    }

    // Windows 11 caption buttons: Minimize, Maximize/Restore, Close (46×38 each)
    let cap_icons = [
        (UiIcon::Minimize, "Minimize", false),
        (
            if is_maximized {
                UiIcon::Restore
            } else {
                UiIcon::Maximize
            },
            if is_maximized { "Restore" } else { "Maximize" },
            false,
        ),
        (UiIcon::Close, "Close", true),
    ];

    let mut cx = full_rect.right() - caption_w;
    for (i, (icon, tip, is_close)) in cap_icons.iter().enumerate() {
        let r = Rect::from_min_size(Pos2::new(cx, full_rect.top()), Vec2::new(46.0, bar_h));
        let resp = ui
            .interact(r, ui.scope_id().with(("w11_cap", i)), Sense::click())
            .on_hover_text(*tip);
        if resp.hovered() {
            let hover_bg = if *is_close {
                p.close_hover
            } else {
                p.bg_pill_hover
            };
            ui.painter().rect_filled(r, CornerRadius::ZERO, hover_bg);
        }
        let fg = if *is_close && resp.hovered() {
            Color32::WHITE
        } else {
            p.text_primary
        };
        paint_ui_icon(
            ui.painter(),
            Rect::from_center_size(r.center(), Vec2::splat(13.0)),
            *icon,
            fg,
        );
        if resp.clicked() {
            match i {
                0 => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
                1 => ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_maximized)),
                _ => ctx.send_viewport_cmd(ViewportCommand::Close),
            }
        }
        cx += 46.0;
    }

    if let Some(idx) = switch_to {
        app.switch_tab(active_pane, idx, ctx);
    }
    if let Some(idx) = close_idx {
        app.close_tab(active_pane, idx, ctx);
    }
}

/// Zone 2: Windows 11 navigation buttons + address breadcrumb pill + search box (44px high).
pub fn render_nav_address_bar(
    app: &mut RDirApp,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &Palette,
) {
    let active_pane = app.active_pane;
    let can_back = app.pane(active_pane).tab().can_go_back();
    let can_fwd = app.pane(active_pane).tab().can_go_forward();
    let can_up = app.pane(active_pane).tab().can_go_up();

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;

        if nav_icon_btn(ui, UiIcon::Back, can_back, "Back (Alt+Left)", p) {
            app.go_back(active_pane, ctx);
        }
        if nav_icon_btn(ui, UiIcon::Forward, can_fwd, "Forward (Alt+Right)", p) {
            app.go_forward(active_pane, ctx);
        }
        if nav_icon_btn(ui, UiIcon::Up, can_up, "Up (Backspace)", p) {
            app.go_up(active_pane, ctx);
        }
        if nav_icon_btn(ui, UiIcon::Refresh, true, "Refresh (F5)", p) {
            app.refresh_pane(active_pane, ctx);
        }

        ui.add_space(6.0);

        let search_w = 232.0;
        let addr_w = (ui.available_width() - search_w - 8.0).max(180.0);
        let loc = app.pane(active_pane).tab().location.clone();
        let edit_mode = app.pane(active_pane).tab().edit_path_mode;
        let mut nav_target: Option<TabLocation> = None;

        // Address bar pill
        egui::Frame::new()
            .fill(p.bg_address_box)
            .stroke(Stroke::new(
                1.0,
                if edit_mode { p.accent } else { p.border },
            ))
            .corner_radius(CornerRadius::same(4))
            .inner_margin(Margin::symmetric(8, 0))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(addr_w - 16.0, 30.0));
                ui.set_max_size(Vec2::new(addr_w - 16.0, 30.0));
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    paint_location_icon(ui.painter(), icon_rect, &loc, p);

                    if edit_mode {
                        let want_focus = app.focus_path_bar;
                        if want_focus {
                            app.focus_path_bar = false;
                        }
                        let tab = app.pane_mut(active_pane).tab_mut();
                        let edit = ui.add_sized(
                            [addr_w - 50.0, 22.0],
                            egui::TextEdit::singleline(&mut tab.path_input)
                                .frame(egui::Frame::NONE)
                                .hint_text("Type a path, Home, or This PC..."),
                        );
                        if want_focus {
                            edit.request_focus();
                        }
                        if edit.lost_focus() {
                            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                let raw = tab.path_input.trim();
                                tab.edit_path_mode = false;
                                if raw.eq_ignore_ascii_case("home") {
                                    nav_target = Some(TabLocation::Home);
                                } else if raw.eq_ignore_ascii_case("this pc") {
                                    nav_target = Some(TabLocation::ThisPc);
                                } else if !raw.is_empty() {
                                    nav_target = Some(TabLocation::Dir(PathBuf::from(raw)));
                                }
                            } else {
                                tab.edit_path_mode = false;
                            }
                        }
                    } else {
                        let star_space = if matches!(loc, TabLocation::Dir(_)) {
                            28.0
                        } else {
                            6.0
                        };
                        let bc_max_w = (addr_w - 44.0 - star_space).max(80.0);
                        ui.allocate_ui(Vec2::new(bc_max_w, 26.0), |ui| {
                            ScrollArea::horizontal()
                                .id_salt("w11_breadcrumbs")
                                .scroll_bar_visibility(
                                    egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                                )
                                .show(ui, |ui| {
                                    ui.horizontal_centered(|ui| {
                                        ui.spacing_mut().item_spacing.x = 2.0;
                                        match &loc {
                                            TabLocation::Home => {
                                                ui.label(
                                                    egui::RichText::new("Home")
                                                        .color(p.text_primary)
                                                        .size(12.5),
                                                );
                                            }
                                            TabLocation::ThisPc => {
                                                ui.label(
                                                    egui::RichText::new("This PC")
                                                        .color(p.text_primary)
                                                        .size(12.5),
                                                );
                                            }
                                            TabLocation::Dir(dir) => {
                                                let pc_resp =
                                                    breadcrumb_btn(ui, "This PC", false, p);
                                                if pc_resp.clicked() {
                                                    nav_target = Some(TabLocation::ThisPc);
                                                }

                                                let segments = build_breadcrumbs(dir, &app.drives);
                                                for (idx, (label, seg_path)) in
                                                    segments.iter().enumerate()
                                                {
                                                    let (ch_rect, _) = ui.allocate_exact_size(
                                                        Vec2::splat(11.0),
                                                        Sense::hover(),
                                                    );
                                                    paint_ui_icon(
                                                        ui.painter(),
                                                        ch_rect.shrink(1.5),
                                                        UiIcon::ChevronRight,
                                                        p.text_muted,
                                                    );
                                                    let is_last = idx + 1 == segments.len();
                                                    let display =
                                                        rdir_core::sanitize_display_name(label);
                                                    let r =
                                                        breadcrumb_btn(ui, &display, is_last, p);
                                                    if r.clicked() {
                                                        nav_target = Some(TabLocation::Dir(
                                                            seg_path.clone(),
                                                        ));
                                                    }
                                                }
                                            }
                                        }
                                        let rest_w = ui.available_width().max(24.0);
                                        let (_, blank) = ui.allocate_space(Vec2::new(rest_w, 24.0));
                                        if ui
                                            .interact(
                                                blank,
                                                ui.scope_id().with("w11_addr_edit"),
                                                Sense::click(),
                                            )
                                            .clicked()
                                        {
                                            let tab = app.pane_mut(active_pane).tab_mut();
                                            tab.edit_path_mode = true;
                                            tab.path_input = loc.display_path();
                                            app.focus_path_bar = true;
                                        }
                                    });
                                });
                        });

                        if let TabLocation::Dir(ref dir) = loc {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let is_bm = app.config.bookmarks.contains(dir);
                                let (sr, sresp) =
                                    ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                                if sresp.hovered() {
                                    ui.painter().rect_filled(
                                        sr,
                                        CornerRadius::same(3),
                                        p.bg_address_hover,
                                    );
                                }
                                paint_star_icon(
                                    ui.painter(),
                                    sr.shrink(4.0),
                                    is_bm,
                                    if is_bm { p.folder_front } else { p.text_muted },
                                );
                                if sresp.on_hover_text("Bookmark folder (Ctrl+D)").clicked() {
                                    app.toggle_bookmark(dir.clone());
                                }
                            });
                        }
                    }
                });
            });

        if let Some(target) = nav_target {
            app.navigate_to_location(active_pane, target, ctx);
        }

        ui.add_space(6.0);

        // Windows 11 Search Box (instant live recursive search as you type across subfolders/drives)
        let tab_title = app.pane(active_pane).tab().title();
        let mut launch_immediate: Option<bool> = None;
        let mut filter_changed = false;
        let mut clear_filter = false;

        egui::Frame::new()
            .fill(p.bg_address_box)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(4))
            .inner_margin(Margin::symmetric(8, 0))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(search_w - 16.0, 30.0));
                ui.set_max_size(Vec2::new(search_w - 16.0, 30.0));
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let want_focus = app.focus_filter_bar;
                    if want_focus {
                        app.focus_filter_bar = false;
                    }
                    let has_text = !app.pane(active_pane).tab().filter_text.is_empty();
                    let edit_w = if has_text {
                        search_w - 64.0
                    } else {
                        search_w - 44.0
                    };
                    let tab = app.pane_mut(active_pane).tab_mut();
                    let edit = ui.add_sized(
                        [edit_w, 22.0],
                        egui::TextEdit::singleline(&mut tab.filter_text)
                            .frame(egui::Frame::NONE)
                            .hint_text(format!("Search {}", truncate_str(&tab_title, 18))),
                    );
                    if want_focus {
                        edit.request_focus();
                    }
                    if edit.changed() {
                        filter_changed = true;
                    }
                    if (edit.has_focus() || edit.lost_focus())
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && !tab.filter_text.trim().is_empty()
                    {
                        launch_immediate = Some(true);
                    }

                    if has_text {
                        let (xr, xresp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                        if xresp.hovered() {
                            ui.painter()
                                .rect_filled(xr, CornerRadius::same(3), p.bg_address_hover);
                        }
                        paint_ui_icon(ui.painter(), xr.shrink(4.0), UiIcon::Close, p.text_muted);
                        if xresp.on_hover_text("Clear search (Esc)").clicked() {
                            clear_filter = true;
                        }
                    }

                    let (mr, mresp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
                    let mresp =
                        mresp.on_hover_text("Search in this location and subfolders (Ctrl+F)");
                    if mresp.hovered() {
                        ui.painter()
                            .rect_filled(mr, CornerRadius::same(3), p.bg_address_hover);
                    }
                    paint_ui_icon(
                        ui.painter(),
                        mr.shrink(3.5),
                        UiIcon::Search,
                        p.text_secondary,
                    );
                    if mresp.clicked() {
                        if app.pane(active_pane).tab().filter_text.trim().is_empty() {
                            app.focus_filter_bar = true;
                        } else {
                            launch_immediate = Some(true);
                        }
                    }
                });
            });

        if clear_filter {
            app.clear_tab_search(active_pane);
        } else if launch_immediate == Some(true) {
            app.schedule_tab_search(active_pane, true, ctx);
        } else if filter_changed {
            app.schedule_tab_search(active_pane, false, ctx);
        }
    });
}

/// Zone 3: Windows 11 Command Bar (42px high).
pub fn render_command_bar(app: &mut RDirApp, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
    let active_pane = app.active_pane;
    let in_dir = app.pane(active_pane).tab().current_dir().is_some();
    let active_dir = app
        .pane(active_pane)
        .tab()
        .current_dir()
        .map(|d| d.to_path_buf());
    let has_sel = in_dir
        && app
            .pane(active_pane)
            .tab()
            .primary_selected_entry()
            .is_some();
    let has_clip = in_dir && app.can_paste();

    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;

        // + New dropdown
        let new_resp = cmd_label_btn(ui, UiIcon::NewCircle, "New", true, in_dir, p);
        egui::Popup::menu(&new_resp).show(|ui| {
            ui.set_min_width(190.0);
            if let Some(ref parent) = active_dir {
                if menu_item(ui, "Folder", "Ctrl+Shift+N", false, p) {
                    app.open_dialog(DialogKind::NewFolder {
                        parent: parent.clone(),
                        name: String::from("New Folder"),
                    });
                    ui.close();
                }
                if menu_item(ui, "Text Document", "", false, p) {
                    app.open_dialog(DialogKind::NewFile {
                        parent: parent.clone(),
                        name: String::from("New Text Document.txt"),
                    });
                    ui.close();
                }
                ui.separator();
                if menu_item(ui, "Open Terminal Here", "", false, p) {
                    app.open_terminal_active();
                    ui.close();
                }
            }
        });

        cmd_divider(ui, p);

        // Quick icon actions matching Windows 11 command bar
        if cmd_icon_btn(ui, UiIcon::Cut, has_sel, "Cut (Ctrl+X)", p) {
            app.copy_to_clipboard(ClipboardMode::Cut);
        }
        if cmd_icon_btn(ui, UiIcon::Copy, has_sel, "Copy (Ctrl+C)", p) {
            app.copy_to_clipboard(ClipboardMode::Copy);
        }
        if cmd_icon_btn(ui, UiIcon::Paste, has_clip, "Paste (Ctrl+V)", p) {
            if let Some(ref dir) = active_dir {
                app.paste_clipboard(dir.clone(), ctx);
            }
        }
        if cmd_icon_btn(ui, UiIcon::Rename, has_sel, "Rename (F2)", p) {
            app.start_inline_rename(active_pane);
        }
        if cmd_icon_btn(ui, UiIcon::CopyPath, has_sel, "Copy path", p) {
            if let Some(entry) = app.pane(active_pane).tab().primary_selected_entry() {
                ctx.copy_text(entry.path.to_string_lossy().into_owned());
                app.notify("Path copied to clipboard", false);
            }
        }
        if cmd_icon_btn(ui, UiIcon::Trash, has_sel, "Delete (Recycle Bin)", p) {
            let paths = app.pane(active_pane).tab().selected_paths_ordered();
            if !paths.is_empty() {
                app.request_trash_dialog(paths);
            }
        }

        cmd_divider(ui, p);

        // Sort dropdown
        let sort_resp = cmd_label_btn(ui, UiIcon::Sort, "Sort", true, true, p);
        let (cur_key, cur_order) = {
            let t = app.pane(active_pane).tab();
            (t.sort_key, t.sort_order)
        };
        egui::Popup::menu(&sort_resp).show(|ui| {
            ui.set_min_width(175.0);
            for (lbl, key) in [
                ("Name", SortKey::Name),
                ("Date modified", SortKey::Modified),
                ("Type", SortKey::Kind),
                ("Size", SortKey::Size),
            ] {
                if menu_item(ui, lbl, "", cur_key == key, p) {
                    app.set_sort(active_pane, key);
                    ui.close();
                }
            }
            ui.separator();
            if menu_item(ui, "Ascending", "", cur_order == SortOrder::Asc, p) {
                app.set_sort_order(active_pane, SortOrder::Asc);
                ui.close();
            }
            if menu_item(ui, "Descending", "", cur_order == SortOrder::Desc, p) {
                app.set_sort_order(active_pane, SortOrder::Desc);
                ui.close();
            }
        });

        // View dropdown
        let view_icon = match app.config.view_mode {
            ViewMode::Details | ViewMode::Compact => UiIcon::ViewDetails,
            _ => UiIcon::ViewGrid,
        };
        let view_resp = cmd_label_btn(ui, view_icon, "View", true, true, p);
        let cur_mode = app.config.view_mode;
        egui::Popup::menu(&view_resp).show(|ui| {
            ui.set_min_width(210.0);
            for (lbl, mode) in [
                ("Extra large icons", ViewMode::ExtraLargeIcons),
                ("Large icons", ViewMode::LargeIcons),
                ("Medium icons", ViewMode::MediumIcons),
                ("Details", ViewMode::Details),
                ("Compact view", ViewMode::Compact),
            ] {
                if menu_item(ui, lbl, "", cur_mode == mode, p) {
                    app.set_view_mode(mode);
                    ui.close();
                }
            }
            ui.separator();
            if menu_item(ui, "Hidden items", "Ctrl+H", app.config.show_hidden, p) {
                app.toggle_hidden(ctx);
                ui.close();
            }
            ui.separator();
            if menu_item(ui, "Dual-Pane split", "F3", app.config.dual_pane, p) {
                app.toggle_dual_pane(ctx);
                ui.close();
            }
            if menu_item(ui, "Preview pane", "Alt+P", app.config.show_preview, p) {
                app.toggle_preview(ctx);
                ui.close();
            }
        });

        // Overflow (•••) menu
        let more_resp = cmd_icon_btn_resp(ui, UiIcon::MoreDots, true, "See more", p);
        let undo_lbl = app.undo_stack.undo_label();
        let redo_lbl = app.undo_stack.redo_label();
        egui::Popup::menu(&more_resp).show(|ui| {
            ui.set_min_width(225.0);
            if let Some(u) = undo_lbl {
                if menu_item(ui, &format!("Undo {u}"), "Ctrl+Z", false, p) {
                    app.undo(ctx);
                    ui.close();
                }
            }
            if let Some(r) = redo_lbl {
                if menu_item(ui, &format!("Redo {r}"), "Ctrl+Y", false, p) {
                    app.redo(ctx);
                    ui.close();
                }
            }
            if undo_lbl.is_some() || redo_lbl.is_some() {
                ui.separator();
            }
            if menu_item(ui, "Command Palette", "Ctrl+K", false, p) {
                app.command_palette_open = true;
                app.command_palette_query.clear();
                app.command_palette_selected = 0;
                app.command_palette_focus = true;
                ui.close();
            }
            if menu_item(ui, "Recursive Search", "Ctrl+Shift+F", false, p) {
                app.open_recursive_search();
                ui.close();
            }
            if in_dir && menu_item(ui, "Select all", "Ctrl+A", false, p) {
                app.select_all(active_pane);
                ui.close();
            }
            if has_sel && menu_item(ui, "Properties", "Alt+Enter", false, p) {
                app.open_properties_selected(active_pane);
                ui.close();
            }
            if in_dir && menu_item(ui, "Open Terminal Here", "", false, p) {
                app.open_terminal_active();
                ui.close();
            }
            ui.separator();
            let theme_lbl = if app.config.dark_mode {
                "Switch to Light theme"
            } else {
                "Switch to Dark theme"
            };
            if menu_item(ui, theme_lbl, "", false, p) {
                app.toggle_theme(ctx);
                ui.close();
            }
            if menu_item(ui, "About RDir", "", false, p) {
                app.open_dialog(DialogKind::About);
                ui.close();
            }
        });

        // Far-right quick toggles matching Windows 11 Details/Preview corner
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if cmd_icon_btn(
                ui,
                UiIcon::CommandPalette,
                true,
                "Command Palette (Ctrl+K)",
                p,
            ) {
                app.command_palette_open = true;
                app.command_palette_query.clear();
                app.command_palette_selected = 0;
                app.command_palette_focus = true;
            }
            if cmd_toggle_btn(
                ui,
                UiIcon::PreviewPane,
                "Preview",
                app.config.show_preview,
                "Preview pane (Alt+P)",
                p,
            ) {
                app.toggle_preview(ctx);
            }
            if cmd_toggle_btn(
                ui,
                UiIcon::DualPane,
                "Dual",
                app.config.dual_pane,
                "Dual-Pane split (F3)",
                p,
            ) {
                app.toggle_dual_pane(ctx);
            }
            let theme_icon = if app.config.dark_mode {
                UiIcon::Sun
            } else {
                UiIcon::Moon
            };
            if cmd_icon_btn(ui, theme_icon, true, "Toggle Dark / Light theme", p) {
                app.toggle_theme(ctx);
            }
        });
    });
}

/// Zone 7: Slim Windows 11 status bar (26px high) with right-side view mode toggles.
pub fn render_status_bar(app: &mut RDirApp, ui: &mut egui::Ui, p: &Palette) {
    let tab = app.pane(app.active_pane).tab();
    let searching_active = tab.is_search_active();
    let count_text = if searching_active {
        if tab.search_searching {
            String::from("Searching...")
        } else {
            let total = tab.search_hits.len();
            let folders = tab.search_hits.iter().filter(|h| h.entry.is_dir()).count();
            let files = total.saturating_sub(folders);
            format!("{total} result(s) ({folders} folder(s), {files} file(s))")
        }
    } else {
        match &tab.location {
            TabLocation::Home => format!("{} items", app.quick_access.len() + app.drives.len()),
            TabLocation::ThisPc => format!("{} items", app.drives.len()),
            TabLocation::Dir(_) => format!("{} items", tab.visible.len()),
        }
    };
    let selected = tab.selected.len();
    let sel_bytes = tab.selected_file_bytes();
    let load_ms = tab.last_load_ms;
    let in_dir = matches!(tab.location, TabLocation::Dir(_));

    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.label(
            egui::RichText::new(count_text)
                .size(11.5)
                .color(p.text_secondary),
        );

        if (in_dir || searching_active) && selected > 0 {
            status_sep(ui, p);
            let sel_label = if sel_bytes > 0 {
                format!("{selected} item(s) selected  {}", format_size(sel_bytes))
            } else {
                format!("{selected} item(s) selected")
            };
            ui.label(
                egui::RichText::new(sel_label)
                    .size(11.5)
                    .color(p.text_primary),
            );
        }

        if in_dir {
            if let Some(free) = app.active_drive_free_bytes() {
                status_sep(ui, p);
                ui.label(
                    egui::RichText::new(format!("Free: {}", format_size(free)))
                        .size(11.0)
                        .color(p.text_muted),
                );
            }
            if let Some(ms) = load_ms {
                status_sep(ui, p);
                ui.label(
                    egui::RichText::new(format!("{ms:.1} ms"))
                        .size(11.0)
                        .color(p.text_muted),
                );
            }
        }

        if let Some(toast) = &app.toast {
            status_sep(ui, p);
            ui.label(
                egui::RichText::new(&toast.message)
                    .size(11.5)
                    .color(if toast.is_error {
                        p.danger
                    } else {
                        p.text_primary
                    }),
            );
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let is_grid = matches!(
                app.config.view_mode,
                ViewMode::MediumIcons | ViewMode::LargeIcons | ViewMode::ExtraLargeIcons
            );
            let mut next_mode = None;
            if status_view_btn(ui, UiIcon::ViewGrid, is_grid, "Large icons", p) {
                next_mode = Some(ViewMode::LargeIcons);
            }
            if status_view_btn(ui, UiIcon::ViewDetails, !is_grid, "Details", p) {
                next_mode = Some(ViewMode::Details);
            }
            if let Some(m) = next_mode {
                app.set_view_mode(m);
            }
            if !app.active_tasks.is_empty() {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(format!("{} task(s) running", app.active_tasks.len()))
                        .size(11.0)
                        .color(p.accent),
                );
            }
        });
    });
}

pub fn paint_location_icon(painter: &egui::Painter, rect: Rect, loc: &TabLocation, p: &Palette) {
    match loc {
        TabLocation::Home => paint_home_icon(painter, rect, p),
        TabLocation::ThisPc => paint_this_pc_icon(painter, rect, p),
        TabLocation::Dir(dir) => {
            if is_drive_root(dir) {
                let is_sys = dir.to_string_lossy().to_ascii_uppercase().starts_with("C:");
                paint_drive_icon(painter, rect, is_sys, p);
            } else {
                paint_entry_icon(painter, rect, FileCategory::Folder, p);
            }
        }
    }
}

pub fn is_drive_root(path: &Path) -> bool {
    let s = path.to_string_lossy();
    let b = s.as_bytes();
    (b.len() == 3 && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')) || s == "/"
}

fn nav_icon_btn(
    ui: &mut egui::Ui,
    icon: UiIcon,
    enabled: bool,
    tooltip: &str,
    p: &Palette,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    if enabled && resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), p.bg_pill_hover);
    }
    let fg = if enabled {
        p.text_primary
    } else {
        p.text_disabled
    };
    paint_ui_icon(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(14.0)),
        icon,
        fg,
    );
    resp.on_hover_text(tooltip).clicked() && enabled
}

fn cmd_icon_btn(
    ui: &mut egui::Ui,
    icon: UiIcon,
    enabled: bool,
    tooltip: &str,
    p: &Palette,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(32.0, 30.0), Sense::click());
    if enabled && resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), p.bg_pill_hover);
    }
    let fg = if enabled {
        p.text_primary
    } else {
        p.text_disabled
    };
    paint_ui_icon(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(15.0)),
        icon,
        fg,
    );
    resp.on_hover_text(tooltip).clicked() && enabled
}

fn cmd_icon_btn_resp(
    ui: &mut egui::Ui,
    icon: UiIcon,
    enabled: bool,
    tooltip: &str,
    p: &Palette,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(32.0, 30.0), Sense::click());
    if enabled && resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), p.bg_pill_hover);
    }
    paint_ui_icon(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(15.0)),
        icon,
        if enabled {
            p.text_primary
        } else {
            p.text_disabled
        },
    );
    resp.on_hover_text(tooltip)
}

fn cmd_label_btn(
    ui: &mut egui::Ui,
    icon: UiIcon,
    label: &str,
    dropdown: bool,
    enabled: bool,
    p: &Palette,
) -> egui::Response {
    let fg = if enabled {
        p.text_primary
    } else {
        p.text_disabled
    };
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_owned(), egui::FontId::proportional(12.5), fg);
    let text_w = galley.size().x;
    let w = 28.0 + text_w + if dropdown { 24.0 } else { 10.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
    if enabled && resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), p.bg_pill_hover);
    }
    let icon_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 8.0, rect.center().y - 7.5),
        Vec2::splat(15.0),
    );
    paint_ui_icon(ui.painter(), icon_rect, icon, fg);
    let text_pos = Pos2::new(rect.left() + 28.0, rect.center().y - galley.size().y * 0.5);
    ui.painter().galley(text_pos, galley, fg);
    if dropdown {
        let ch = Rect::from_min_size(
            Pos2::new(rect.right() - 18.0, rect.center().y - 5.0),
            Vec2::splat(10.0),
        );
        paint_ui_icon(ui.painter(), ch, UiIcon::ChevronDown, p.text_muted);
    }
    resp
}

fn cmd_toggle_btn(
    ui: &mut egui::Ui,
    icon: UiIcon,
    label: &str,
    active: bool,
    tooltip: &str,
    p: &Palette,
) -> bool {
    let fg = if active { p.accent } else { p.text_primary };
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_owned(), egui::FontId::proportional(12.5), fg);
    let w = 28.0 + galley.size().x + 11.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
    if active {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), p.accent_soft);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(4),
            Stroke::new(1.0, p.accent),
            StrokeKind::Inside,
        );
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), p.bg_pill_hover);
    }
    let icon_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 8.0, rect.center().y - 7.5),
        Vec2::splat(15.0),
    );
    paint_ui_icon(ui.painter(), icon_rect, icon, fg);
    let text_pos = Pos2::new(rect.left() + 28.0, rect.center().y - galley.size().y * 0.5);
    ui.painter().galley(text_pos, galley, fg);
    resp.on_hover_text(tooltip).clicked()
}

fn cmd_divider(ui: &mut egui::Ui, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(9.0, 20.0), Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(r.center().x, r.top() + 1.0),
            Pos2::new(r.center().x, r.bottom() - 1.0),
        ],
        Stroke::new(1.0, p.border),
    );
}

fn status_sep(ui: &mut egui::Ui, p: &Palette) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(4.0, 12.0), Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(r.center().x, r.top()),
            Pos2::new(r.center().x, r.bottom()),
        ],
        Stroke::new(1.0, p.border),
    );
}

fn status_view_btn(
    ui: &mut egui::Ui,
    icon: UiIcon,
    active: bool,
    tooltip: &str,
    p: &Palette,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(22.0, 20.0), Sense::click());
    if active {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(3), p.accent_soft);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(3),
            Stroke::new(1.0, p.accent),
            StrokeKind::Inside,
        );
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(3), p.bg_pill_hover);
    }
    paint_ui_icon(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(12.0)),
        icon,
        if active { p.accent } else { p.text_secondary },
    );
    resp.on_hover_text(tooltip).clicked()
}

pub fn menu_item(
    ui: &mut egui::Ui,
    label: &str,
    shortcut: &str,
    checked: bool,
    p: &Palette,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(150.0), 26.0),
        Sense::click(),
    );
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), p.bg_pill_hover);
    }
    if checked {
        let cr = Rect::from_min_size(
            Pos2::new(rect.left() + 6.0, rect.center().y - 6.0),
            Vec2::splat(12.0),
        );
        paint_ui_icon(ui.painter(), cr, UiIcon::Check, p.accent);
    }
    ui.painter().text(
        Pos2::new(rect.left() + 26.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(12.5),
        p.text_primary,
    );
    if !shortcut.is_empty() {
        ui.painter().text(
            Pos2::new(rect.right() - 8.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            shortcut,
            egui::FontId::proportional(11.0),
            p.text_muted,
        );
    }
    resp.clicked()
}

fn breadcrumb_btn(ui: &mut egui::Ui, label: &str, is_current: bool, p: &Palette) -> egui::Response {
    let font = egui::FontId::proportional(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), p.text_primary);
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(galley.size().x + 12.0, 22.0), Sense::click());
    let hovered = resp.hovered();
    let pressed = resp.is_pointer_button_down_on();
    let resp = if hovered {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    };

    // Paint background pill FIRST so the text stays crisp and unblurred on top.
    if pressed {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), p.bg_row_selected);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(4),
            Stroke::new(1.0, p.bg_row_selected_border),
            StrokeKind::Inside,
        );
    } else if hovered {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), p.bg_address_hover);
        let hairline = if p.bg_content.r() < 128 {
            Color32::from_rgba_unmultiplied(255, 255, 255, 26)
        } else {
            Color32::from_rgba_unmultiplied(0, 0, 0, 24)
        };
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(4),
            Stroke::new(1.0, hairline),
            StrokeKind::Inside,
        );
    }

    let fg = if is_current || hovered || pressed {
        p.text_primary
    } else {
        p.text_secondary
    };
    ui.painter().text(
        Pos2::new(rect.left() + 6.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        fg,
    );
    resp
}

fn build_breadcrumbs(path: &Path, drives: &[rdir_core::DriveInfo]) -> Vec<(String, PathBuf)> {
    let mut parts = Vec::new();
    let mut acc = PathBuf::new();
    for comp in path.components() {
        acc.push(comp.as_os_str());
        let label = comp.as_os_str().to_string_lossy().into_owned();
        if label == "\\" || label == "/" {
            continue;
        }
        let b = label.as_bytes();
        let is_drive_prefix = b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
        if is_drive_prefix {
            let root_path = PathBuf::from(format!("{label}\\"));
            let display = drives
                .iter()
                .find(|d| {
                    let dr = d.root.to_string_lossy();
                    dr.len() >= 2
                        && dr.as_bytes()[0].eq_ignore_ascii_case(&b[0])
                        && dr.as_bytes()[1] == b':'
                })
                .map(|d| d.display_name())
                .unwrap_or_else(|| label.clone());
            parts.push((display, root_path));
        } else {
            parts.push((label, acc.clone()));
        }
    }
    if parts.is_empty() {
        parts.push((path.to_string_lossy().into_owned(), path.to_path_buf()));
    }
    parts
}

pub fn truncate_str(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars || max_chars <= 3 {
        return s.to_string();
    }
    let head: String = s.chars().take(max_chars - 1).collect();
    format!("{head}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breadcrumbs_use_drive_root_backslash_and_drive_label() {
        let drives = vec![rdir_core::DriveInfo {
            root: PathBuf::from(r"E:\"),
            label: String::from("Data"),
            fs_name: String::from("NTFS"),
            total_bytes: 0,
            free_bytes: 0,
            kind: rdir_core::DriveKind::Fixed,
        }];
        let crumbs = build_breadcrumbs(Path::new(r"E:\Nabil"), &drives);
        assert_eq!(
            crumbs,
            vec![
                (String::from("Data (E:)"), PathBuf::from(r"E:\")),
                (String::from("Nabil"), PathBuf::from(r"E:\Nabil")),
            ]
        );
    }
}
