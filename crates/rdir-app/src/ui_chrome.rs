use std::path::{Path, PathBuf};

use rdir_core::{format_size, FileCategory, SortKey, SortOrder, ViewMode};

use crate::app::{HitTarget, RDirApp};
use crate::d2d::D2dRenderer;
use crate::geom::{Color, Pt, Rect, TextAlign, TextStyle};
use crate::icons::{
    paint_drive_icon, paint_entry_icon, paint_home_icon, paint_star_icon, paint_this_pc_icon,
    paint_ui_icon, UiIcon,
};
use crate::menu::{MenuAction, MenuItem, PopupMenuState};
use crate::state::TabLocation;
use crate::text_input::{paint_text_input, TextInputId};
use crate::theme::Palette;

pub const TITLEBAR_H: f32 = 38.0;
pub const NAVBAR_H: f32 = 44.0;
pub const CMDBAR_H: f32 = 42.0;
pub const STATUSBAR_H: f32 = 26.0;
pub const TOP_CHROME_H: f32 = TITLEBAR_H + NAVBAR_H + CMDBAR_H;

pub fn render_title_tab_bar(app: &mut RDirApp, d2d: &mut D2dRenderer, rect: Rect, p: &Palette) {
    d2d.fill_rect(rect, p.bg_titlebar);

    let active_pane = app.active_pane;
    let is_maximized = app.is_maximized;
    let caption_w = 46.0 * 3.0;
    let tabs_max_x = (rect.r - caption_w - 8.0).max(rect.l + 120.0);

    let tab_count = app.pane(active_pane).tabs.len();
    let active_idx = app
        .pane(active_pane)
        .active_tab
        .min(tab_count.saturating_sub(1));
    let mut x = rect.l + 8.0;
    let avail_for_tabs = (tabs_max_x - x - 34.0 - 48.0).max(80.0);
    let max_visible_tabs = ((avail_for_tabs / 56.0).floor() as usize).max(1);
    let win_start = if tab_count > max_visible_tabs {
        active_idx
            .saturating_sub(max_visible_tabs / 2)
            .min(tab_count - max_visible_tabs)
    } else {
        0
    };
    let win_end = (win_start + max_visible_tabs).min(tab_count);
    let shown_count = (win_end - win_start).max(1);
    let tab_w = (avail_for_tabs / shown_count as f32).clamp(56.0, 224.0);
    let tab_h = 32.0;
    let tab_top = rect.b - tab_h;

    app.layout.tab_bar_left = rect.l + 8.0;
    app.layout.tab_bar_start = win_start;
    app.layout.tab_width = tab_w;
    app.layout.tab_count = shown_count;

    for idx in win_start..win_end {
        if x + 28.0 > tabs_max_x {
            break;
        }
        let loc = app.pane(active_pane).tabs[idx].location.clone();
        let title = rdir_core::sanitize_display_name(&loc.title());
        let is_active = idx == active_idx;
        let clipped_w = tab_w.min((tabs_max_x - x).max(28.0));
        let tab_rect = Rect::from_min_size(x, tab_top, clipped_w, tab_h);
        let tab_hovered = app.is_hovered(tab_rect);
        let show_close = tab_count > 1 && clipped_w >= 48.0 && (is_active || tab_hovered);
        let close_rect =
            Rect::from_center_size(Pt::new(tab_rect.r - 16.0, tab_rect.center().y), 20.0, 20.0);

        if is_active {
            d2d.fill_top_rounded_rect(tab_rect, 8.0, p.bg_tab_active);
            d2d.line(
                Pt::new(tab_rect.l + 8.0, tab_rect.t + 0.5),
                Pt::new(tab_rect.r - 8.0, tab_rect.t + 0.5),
                p.border,
                1.0,
            );
            d2d.line(
                Pt::new(tab_rect.l + 0.5, tab_rect.t + 8.0),
                Pt::new(tab_rect.l + 0.5, tab_rect.b),
                p.border,
                1.0,
            );
            d2d.line(
                Pt::new(tab_rect.r - 0.5, tab_rect.t + 8.0),
                Pt::new(tab_rect.r - 0.5, tab_rect.b),
                p.border,
                1.0,
            );
        } else if tab_hovered {
            d2d.fill_rounded_rect(tab_rect.shrink2(2.0, 3.0), 6.0, p.bg_tab_hover);
        } else if idx + 1 != active_idx && idx + 1 < win_end {
            d2d.line(
                Pt::new(tab_rect.r, tab_rect.center().y - 7.0),
                Pt::new(tab_rect.r, tab_rect.center().y + 7.0),
                p.border,
                1.0,
            );
        }

        let icon_rect =
            Rect::from_min_size(tab_rect.l + 10.0, tab_rect.center().y - 7.0, 14.0, 14.0);
        paint_location_icon(d2d, icon_rect, &loc, p);

        let text_r = if show_close {
            close_rect.l - 4.0
        } else {
            tab_rect.r - 8.0
        };
        let text_rect = Rect::from_min_max(
            tab_rect.l + 30.0,
            tab_rect.t,
            text_r.max(tab_rect.l + 34.0),
            tab_rect.b,
        );
        d2d.draw_text(
            text_rect,
            &title,
            TextStyle::Body,
            TextAlign::Left,
            if is_active {
                p.text_primary
            } else {
                p.text_secondary
            },
        );

        app.push_hit(tab_rect, HitTarget::Tab(idx), None);

        if show_close {
            let cr_hover = app.is_hovered(close_rect);
            if cr_hover {
                d2d.fill_rounded_rect(close_rect, 4.0, p.bg_pill_hover);
            }
            paint_ui_icon(
                d2d,
                close_rect.shrink(5.0),
                UiIcon::Close,
                if cr_hover {
                    p.text_primary
                } else {
                    p.text_muted
                },
            );
            app.push_hit(
                close_rect,
                HitTarget::TabClose(idx),
                Some("Close tab (Ctrl+W)"),
            );
        }

        x += tab_w;
    }

    // New tab (+) button
    let plus_rect = Rect::from_min_size(x + 4.0, rect.b - 29.0, 28.0, 26.0);
    if plus_rect.r <= rect.r - caption_w {
        let ph = app.is_hovered(plus_rect);
        if ph {
            d2d.fill_rounded_rect(plus_rect, 5.0, p.bg_tab_hover);
        }
        paint_ui_icon(
            d2d,
            plus_rect.shrink(7.0),
            UiIcon::Plus,
            if ph { p.text_primary } else { p.text_secondary },
        );
        app.push_hit(plus_rect, HitTarget::NewTab, Some("New tab (Ctrl+T)"));
    }

    // Native HTCAPTION drag area between (+) and caption buttons
    let drag_l = plus_rect.r + 4.0;
    let drag_r = rect.r - caption_w;
    if drag_r > drag_l {
        app.layout.titlebar_drag_rect = Rect::from_min_max(drag_l, rect.t, drag_r, rect.b);
    } else {
        app.layout.titlebar_drag_rect = Rect::ZERO;
    }

    // Caption buttons (Minimize, Maximize/Restore, Close)
    let caps = [
        (UiIcon::Minimize, HitTarget::WinMinimize, "Minimize", false),
        (
            if is_maximized {
                UiIcon::Restore
            } else {
                UiIcon::Maximize
            },
            HitTarget::WinMaximize,
            if is_maximized { "Restore" } else { "Maximize" },
            false,
        ),
        (UiIcon::Close, HitTarget::WinClose, "Close", true),
    ];
    let mut cx = rect.r - caption_w;
    for (icon, target, tip, is_close) in caps {
        let cr = Rect::from_min_size(cx, rect.t, 46.0, rect.height());
        let hov = app.is_hovered(cr);
        if hov {
            d2d.fill_rect(
                cr,
                if is_close {
                    p.close_hover
                } else {
                    p.bg_pill_hover
                },
            );
        }
        let fg = if is_close && hov {
            Color::WHITE
        } else {
            p.text_primary
        };
        paint_ui_icon(
            d2d,
            Rect::from_center_size(cr.center(), 13.0, 13.0),
            icon,
            fg,
        );
        app.push_hit(cr, target, Some(tip));
        cx += 46.0;
    }
}

pub fn render_nav_address_bar(app: &mut RDirApp, d2d: &mut D2dRenderer, rect: Rect, p: &Palette) {
    d2d.fill_rect(rect, p.bg_nav_bar);

    let active_pane = app.active_pane;
    let can_back = app.pane(active_pane).tab().can_go_back();
    let can_fwd = app.pane(active_pane).tab().can_go_forward();
    let can_up = app.pane(active_pane).tab().can_go_up();
    let loc = app.pane(active_pane).tab().location.clone();
    let edit_mode = app.pane(active_pane).tab().edit_path_mode;

    let mut x = rect.l + 10.0;
    let cy = rect.center().y;
    let btn_s = 28.0;

    let nav_btns = [
        (
            UiIcon::Back,
            can_back,
            HitTarget::NavBack,
            "Back (Alt+Left)",
        ),
        (
            UiIcon::Forward,
            can_fwd,
            HitTarget::NavForward,
            "Forward (Alt+Right)",
        ),
        (UiIcon::Up, can_up, HitTarget::NavUp, "Up (Backspace)"),
        (UiIcon::Refresh, true, HitTarget::NavRefresh, "Refresh (F5)"),
    ];
    for (icon, enabled, target, tip) in nav_btns {
        let br = Rect::from_min_size(x, cy - btn_s * 0.5, btn_s, btn_s);
        let hov = enabled && app.is_hovered(br);
        if hov {
            d2d.fill_rounded_rect(br, 4.0, p.bg_pill_hover);
        }
        paint_ui_icon(
            d2d,
            br.shrink(6.5),
            icon,
            if enabled {
                p.text_primary
            } else {
                p.text_disabled
            },
        );
        if enabled {
            app.push_hit(br, target, Some(tip));
        }
        x += btn_s + 2.0;
    }

    x += 6.0;
    let search_w = 232.0f32.min((rect.r - x) * 0.36).max(150.0);
    let search_rect = Rect::from_min_size(rect.r - 10.0 - search_w, cy - 15.0, search_w, 30.0);
    let addr_rect = Rect::from_min_max(
        x,
        cy - 15.0,
        (search_rect.l - 8.0).max(x + 120.0),
        cy + 15.0,
    );

    // Address bar pill
    d2d.fill_rounded_rect(addr_rect, 4.0, p.bg_address_box);
    d2d.stroke_rounded_rect(
        addr_rect,
        4.0,
        if edit_mode { p.accent } else { p.border },
        1.0,
    );

    let loc_icon_r = Rect::from_min_size(addr_rect.l + 8.0, cy - 8.0, 16.0, 16.0);
    paint_location_icon(d2d, loc_icon_r, &loc, p);

    if edit_mode {
        let input_rect = Rect::from_min_max(
            loc_icon_r.r + 6.0,
            addr_rect.t + 3.0,
            addr_rect.r - 6.0,
            addr_rect.b - 3.0,
        );
        let focused = app.focused_input == TextInputId::AddressBar;
        if focused {
            app.layout.focused_input_rect = Some(input_rect);
        }
        paint_text_input(
            d2d,
            input_rect,
            &mut app.address_input,
            "Type a path, Home, or This PC...",
            focused,
            TextStyle::Body,
            p,
        );
        app.push_hit(
            input_rect,
            HitTarget::TextInput(TextInputId::AddressBar, input_rect),
            None,
        );
    } else {
        // Clicking empty address bar space activates edit mode.
        let star_w = if matches!(loc, TabLocation::Dir(_)) {
            28.0
        } else {
            4.0
        };
        let bc_clip = Rect::from_min_max(
            loc_icon_r.r + 4.0,
            addr_rect.t + 2.0,
            (addr_rect.r - star_w).max(loc_icon_r.r + 24.0),
            addr_rect.b - 2.0,
        );
        app.push_hit(
            bc_clip,
            HitTarget::AddressEditStart,
            Some("Click or press Ctrl+L to edit path"),
        );

        d2d.push_clip(bc_clip);
        let mut bx = bc_clip.l + 2.0;
        match &loc {
            TabLocation::Home => {
                let w = d2d.measure_single_line_width("Home", TextStyle::Body) + 8.0;
                d2d.draw_text(
                    Rect::from_min_size(bx, bc_clip.t, w, bc_clip.height()),
                    "Home",
                    TextStyle::Body,
                    TextAlign::Left,
                    p.text_primary,
                );
            }
            TabLocation::ThisPc => {
                let w = d2d.measure_single_line_width("This PC", TextStyle::Body) + 8.0;
                d2d.draw_text(
                    Rect::from_min_size(bx, bc_clip.t, w, bc_clip.height()),
                    "This PC",
                    TextStyle::Body,
                    TextAlign::Left,
                    p.text_primary,
                );
            }
            TabLocation::Dir(dir) => {
                let segments = build_breadcrumbs(dir, &app.drives);
                // Measure total width so long paths right-align to show the current folder!
                let chev_w = 13.0;
                let mut total_w = 0.0f32;
                let pc_w = d2d.measure_single_line_width("This PC", TextStyle::Body) + 12.0;
                total_w += pc_w;
                let mut seg_widths = Vec::with_capacity(segments.len());
                for (lbl, _) in &segments {
                    let display = rdir_core::sanitize_display_name(lbl);
                    let w = d2d.measure_single_line_width(&display, TextStyle::Body) + 12.0;
                    total_w += chev_w + w;
                    seg_widths.push((display, w));
                }
                let overflow = total_w > bc_clip.width() && segments.len() > 1;
                let mut draw_clip = bc_clip;
                if overflow {
                    let ov_r = Rect::from_min_size(
                        bc_clip.l,
                        bc_clip.t + 1.0,
                        20.0,
                        bc_clip.height() - 2.0,
                    );
                    let ov_hov = app.is_hovered(ov_r);
                    if ov_hov {
                        d2d.fill_rounded_rect(ov_r, 3.0, p.bg_address_hover);
                        d2d.stroke_rounded_rect(ov_r, 3.0, p.border, 1.0);
                    }
                    d2d.draw_text(
                        ov_r,
                        "«",
                        TextStyle::Body,
                        TextAlign::Center,
                        if ov_hov {
                            p.text_primary
                        } else {
                            p.text_secondary
                        },
                    );
                    let mut ov_items = vec![(String::from("This PC"), TabLocation::ThisPc)];
                    for (lbl, pth) in segments.iter().take(segments.len().saturating_sub(1)) {
                        ov_items.push((
                            rdir_core::sanitize_display_name(lbl),
                            TabLocation::Dir(pth.clone()),
                        ));
                    }
                    app.push_hit(
                        ov_r,
                        HitTarget::BreadcrumbOverflow(Pt::new(ov_r.l, ov_r.b + 2.0), ov_items),
                        Some("Show parent folders"),
                    );
                    draw_clip =
                        Rect::from_min_max(bc_clip.l + 22.0, bc_clip.t, bc_clip.r, bc_clip.b);
                    bx = draw_clip.r - total_w;
                }

                d2d.push_clip(draw_clip);

                // "This PC" pill
                let pc_rect =
                    Rect::from_min_size(bx, draw_clip.t + 1.0, pc_w, draw_clip.height() - 2.0);
                if pc_rect.r > draw_clip.l {
                    let hov = app.is_hovered(pc_rect.intersect(draw_clip));
                    if hov {
                        d2d.fill_rounded_rect(pc_rect, 3.0, p.bg_address_hover);
                        d2d.stroke_rounded_rect(pc_rect, 3.0, p.border, 1.0);
                    }
                    d2d.draw_text(
                        pc_rect,
                        "This PC",
                        TextStyle::Body,
                        TextAlign::Center,
                        if hov {
                            p.text_primary
                        } else {
                            p.text_secondary
                        },
                    );
                    app.push_hit(
                        pc_rect.intersect(draw_clip),
                        HitTarget::Breadcrumb(TabLocation::ThisPc),
                        None,
                    );
                }
                bx += pc_w;

                for (idx, ((display, sw), (_, seg_path))) in
                    seg_widths.into_iter().zip(segments.iter()).enumerate()
                {
                    let ch_rect = Rect::from_min_size(bx, cy - 5.5, chev_w, 11.0);
                    if ch_rect.r > draw_clip.l && ch_rect.l < draw_clip.r {
                        paint_ui_icon(d2d, ch_rect.shrink(1.5), UiIcon::ChevronRight, p.text_muted);
                    }
                    bx += chev_w;

                    let is_last = idx + 1 == segments.len();
                    let sr =
                        Rect::from_min_size(bx, draw_clip.t + 1.0, sw, draw_clip.height() - 2.0);
                    if sr.r > draw_clip.l && sr.l < draw_clip.r {
                        let inter = sr.intersect(draw_clip);
                        let hov = app.is_hovered(inter);
                        let drop_hi =
                            matches!(app.active_drag, crate::app::ActiveDrag::ItemDrag(_))
                                && !is_last
                                && hov;
                        if drop_hi {
                            d2d.fill_rounded_rect(sr, 3.0, p.bg_row_selected);
                            d2d.stroke_rounded_rect(sr, 3.0, p.accent, 1.0);
                        } else if hov {
                            d2d.fill_rounded_rect(sr, 3.0, p.bg_address_hover);
                            d2d.stroke_rounded_rect(sr, 3.0, p.border, 1.0);
                        }
                        d2d.draw_text(
                            sr,
                            &display,
                            TextStyle::Body,
                            TextAlign::Center,
                            if is_last || hov {
                                p.text_primary
                            } else {
                                p.text_secondary
                            },
                        );
                        app.push_hit(
                            inter,
                            HitTarget::Breadcrumb(TabLocation::Dir(seg_path.clone())),
                            None,
                        );
                    }
                    bx += sw;
                }
                d2d.pop_clip();
            }
        }
        d2d.pop_clip();

        if let TabLocation::Dir(ref dir) = loc {
            let is_bm = app.config.bookmarks.contains(dir);
            let sr = Rect::from_center_size(Pt::new(addr_rect.r - 15.0, cy), 22.0, 22.0);
            let hov = app.is_hovered(sr);
            if hov {
                d2d.fill_rounded_rect(sr, 3.0, p.bg_address_hover);
            }
            paint_star_icon(
                d2d,
                sr.shrink(4.0),
                is_bm,
                if is_bm { p.folder_front } else { p.text_muted },
            );
            app.push_hit(
                sr,
                HitTarget::BookmarkToggle(dir.clone()),
                Some("Bookmark folder (Ctrl+D)"),
            );
        }
    }

    // Search Box
    let search_focused = app.focused_input == TextInputId::SearchBox;
    d2d.fill_rounded_rect(search_rect, 4.0, p.bg_address_box);
    d2d.stroke_rounded_rect(
        search_rect,
        4.0,
        if search_focused { p.accent } else { p.border },
        1.0,
    );

    let has_text = !app.search_input.text.is_empty();
    let mag_r = Rect::from_center_size(Pt::new(search_rect.r - 15.0, cy), 20.0, 20.0);
    let clear_r = if has_text {
        Some(Rect::from_center_size(
            Pt::new(mag_r.l - 12.0, cy),
            18.0,
            18.0,
        ))
    } else {
        None
    };
    let s_right = clear_r.map(|r| r.l - 2.0).unwrap_or(mag_r.l - 2.0);
    let s_input_r = Rect::from_min_max(
        search_rect.l + 6.0,
        search_rect.t + 3.0,
        s_right.max(search_rect.l + 30.0),
        search_rect.b - 3.0,
    );
    if search_focused {
        app.layout.focused_input_rect = Some(s_input_r);
    }
    let placeholder = format!(
        "Search {}",
        truncate_str(
            &rdir_core::sanitize_display_name(&app.pane(active_pane).tab().title()),
            18
        )
    );
    paint_text_input(
        d2d,
        s_input_r,
        &mut app.search_input,
        &placeholder,
        search_focused,
        TextStyle::Body,
        p,
    );
    app.push_hit(
        s_input_r,
        HitTarget::TextInput(TextInputId::SearchBox, s_input_r),
        None,
    );

    if let Some(cr) = clear_r {
        let hov = app.is_hovered(cr);
        if hov {
            d2d.fill_rounded_rect(cr, 3.0, p.bg_address_hover);
        }
        paint_ui_icon(d2d, cr.shrink(4.0), UiIcon::Close, p.text_muted);
        app.push_hit(
            cr,
            HitTarget::SearchClear(active_pane),
            Some("Clear search (Esc)"),
        );
    }

    let mhov = app.is_hovered(mag_r);
    if mhov {
        d2d.fill_rounded_rect(mag_r, 3.0, p.bg_address_hover);
    }
    paint_ui_icon(d2d, mag_r.shrink(3.5), UiIcon::Search, p.text_secondary);
    app.push_hit(
        mag_r,
        HitTarget::SearchRun,
        Some("Search in this location and subfolders (Ctrl+F)"),
    );
}

pub fn render_command_bar(app: &mut RDirApp, d2d: &mut D2dRenderer, rect: Rect, p: &Palette) {
    d2d.fill_rect(rect, p.bg_command_bar);
    d2d.line(
        Pt::new(rect.l, rect.b - 0.5),
        Pt::new(rect.r, rect.b - 0.5),
        p.border_subtle,
        1.0,
    );

    let active_pane = app.active_pane;
    let tab = app.pane(active_pane).tab();
    let in_dir = tab.current_dir().is_some();
    let has_sel = tab.primary_selected_entry().is_some();
    let has_clip = in_dir && app.can_paste();
    let cy = rect.center().y;
    let mut x = rect.l + 10.0;

    // + New button
    let new_r = draw_label_btn(app, d2d, x, cy, UiIcon::NewCircle, "New", true, in_dir, p);
    if in_dir {
        app.push_hit(
            new_r,
            HitTarget::CmdNewMenu(Pt::new(new_r.l, new_r.b + 2.0)),
            Some("Create new item"),
        );
    }
    x = new_r.r + 5.0;
    x = draw_cmd_divider(d2d, x, cy, p);

    let actions = [
        (UiIcon::Cut, has_sel, HitTarget::CmdCut, "Cut (Ctrl+X)"),
        (UiIcon::Copy, has_sel, HitTarget::CmdCopy, "Copy (Ctrl+C)"),
        (
            UiIcon::Paste,
            has_clip,
            HitTarget::CmdPaste,
            "Paste (Ctrl+V)",
        ),
        (UiIcon::Rename, has_sel, HitTarget::CmdRename, "Rename (F2)"),
        (
            UiIcon::CopyPath,
            has_sel,
            HitTarget::CmdCopyPath,
            "Copy path",
        ),
        (
            UiIcon::Trash,
            has_sel,
            HitTarget::CmdTrash,
            "Delete (Recycle Bin)",
        ),
    ];
    for (icon, enabled, target, tip) in actions {
        let br = Rect::from_min_size(x, cy - 14.0, 28.0, 28.0);
        let hov = enabled && app.is_hovered(br);
        if hov {
            d2d.fill_rounded_rect(br, 4.0, p.bg_pill_hover);
        }
        paint_ui_icon(
            d2d,
            br.shrink(6.5),
            icon,
            if enabled {
                p.text_primary
            } else {
                p.text_disabled
            },
        );
        if enabled {
            app.push_hit(br, target, Some(tip));
        }
        x += 31.0;
    }

    x = draw_cmd_divider(d2d, x + 2.0, cy, p);

    let sort_r = draw_label_btn(app, d2d, x, cy, UiIcon::Sort, "Sort", true, true, p);
    app.push_hit(
        sort_r,
        HitTarget::CmdSortMenu(Pt::new(sort_r.l, sort_r.b + 2.0)),
        Some("Sort items"),
    );
    x = sort_r.r + 4.0;

    let view_icon = match app.config.view_mode {
        ViewMode::Details | ViewMode::Compact => UiIcon::ViewDetails,
        _ => UiIcon::ViewGrid,
    };
    let view_r = draw_label_btn(app, d2d, x, cy, view_icon, "View", true, true, p);
    app.push_hit(
        view_r,
        HitTarget::CmdViewMenu(Pt::new(view_r.l, view_r.b + 2.0)),
        Some("Change layout"),
    );
    x = view_r.r + 4.0;

    let more_r = Rect::from_min_size(x, cy - 14.0, 28.0, 28.0);
    let mhov = app.is_hovered(more_r);
    if mhov {
        d2d.fill_rounded_rect(more_r, 4.0, p.bg_pill_hover);
    }
    paint_ui_icon(d2d, more_r.shrink(6.5), UiIcon::MoreDots, p.text_primary);
    app.push_hit(
        more_r,
        HitTarget::CmdMoreMenu(Pt::new(more_r.l, more_r.b + 2.0)),
        Some("See more"),
    );

    // Right-side quick toggles
    let mut rx = rect.r - 10.0;

    let pal_r = Rect::from_min_size(rx - 28.0, cy - 14.0, 28.0, 28.0);
    let pal_hov = app.is_hovered(pal_r);
    if pal_hov {
        d2d.fill_rounded_rect(pal_r, 4.0, p.bg_pill_hover);
    }
    paint_ui_icon(
        d2d,
        pal_r.shrink(6.5),
        UiIcon::CommandPalette,
        p.text_primary,
    );
    app.push_hit(
        pal_r,
        HitTarget::CmdPalette,
        Some("Command Palette (Ctrl+K)"),
    );
    rx = pal_r.l - 4.0;

    let prev_r = draw_toggle_btn_right(
        app,
        d2d,
        rx,
        cy,
        UiIcon::PreviewPane,
        "Preview",
        app.config.show_preview,
        p,
    );
    app.push_hit(prev_r, HitTarget::CmdPreview, Some("Preview pane (Alt+P)"));
    rx = prev_r.l - 4.0;

    let dual_r = draw_toggle_btn_right(
        app,
        d2d,
        rx,
        cy,
        UiIcon::DualPane,
        "Dual",
        app.config.dual_pane,
        p,
    );
    app.push_hit(dual_r, HitTarget::CmdDual, Some("Dual-Pane split (F3)"));
    rx = dual_r.l - 4.0;

    let theme_r = Rect::from_min_size(rx - 28.0, cy - 14.0, 28.0, 28.0);
    let thov = app.is_hovered(theme_r);
    if thov {
        d2d.fill_rounded_rect(theme_r, 4.0, p.bg_pill_hover);
    }
    paint_ui_icon(
        d2d,
        theme_r.shrink(6.5),
        if app.config.dark_mode {
            UiIcon::Sun
        } else {
            UiIcon::Moon
        },
        p.text_primary,
    );
    app.push_hit(
        theme_r,
        HitTarget::CmdTheme,
        Some("Toggle Dark / Light theme"),
    );
}

pub fn render_status_bar(app: &mut RDirApp, d2d: &mut D2dRenderer, rect: Rect, p: &Palette) {
    d2d.fill_rect(rect, p.bg_status_bar);
    d2d.line(
        Pt::new(rect.l, rect.t + 0.5),
        Pt::new(rect.r, rect.t + 0.5),
        p.border_subtle,
        1.0,
    );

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
            TabLocation::Home => format!(
                "{} items",
                app.quick_access
                    .iter()
                    .filter(|q| q.label != "Home")
                    .count()
                    + app.config.bookmarks.len()
                    + app.drives.len()
            ),
            TabLocation::ThisPc => format!("{} items", app.drives.len()),
            TabLocation::Dir(_) => format!("{} items", tab.visible.len()),
        }
    };
    let selected = tab.selected.len();
    let sel_bytes = tab.selected_file_bytes();
    let load_ms = tab.last_load_ms;
    let in_dir = matches!(tab.location, TabLocation::Dir(_));
    let free_bytes = app.active_drive_free_bytes();
    let toast = app.toast.as_ref().map(|t| (t.message.clone(), t.is_error));

    let cy = rect.center().y;
    let mut x = rect.l + 12.0;
    let right_limit = rect.r - 68.0;

    let draw_seg = |d2d: &D2dRenderer, x: &mut f32, txt: &str, style: TextStyle, color: Color| {
        if *x >= right_limit {
            return;
        }
        let w = (d2d.measure_single_line_width(txt, style) + 2.0).min(right_limit - *x);
        d2d.draw_text(
            Rect::from_min_size(*x, rect.t, w, rect.height()),
            txt,
            style,
            TextAlign::Left,
            color,
        );
        *x += w;
    };
    let draw_sep = |d2d: &D2dRenderer, x: &mut f32| {
        if *x + 14.0 >= right_limit {
            return;
        }
        *x += 8.0;
        d2d.line(Pt::new(*x, cy - 6.0), Pt::new(*x, cy + 6.0), p.border, 1.0);
        *x += 9.0;
    };

    draw_seg(d2d, &mut x, &count_text, TextStyle::Small, p.text_secondary);

    if (in_dir || searching_active) && selected > 0 {
        draw_sep(d2d, &mut x);
        let sel_label = if sel_bytes > 0 {
            format!("{selected} item(s) selected  {}", format_size(sel_bytes))
        } else {
            format!("{selected} item(s) selected")
        };
        draw_seg(d2d, &mut x, &sel_label, TextStyle::Small, p.text_primary);
    }

    if in_dir {
        if let Some(free) = free_bytes {
            draw_sep(d2d, &mut x);
            draw_seg(
                d2d,
                &mut x,
                &format!("Free: {}", format_size(free)),
                TextStyle::Tiny,
                p.text_muted,
            );
        }
        if let Some(ms) = load_ms {
            draw_sep(d2d, &mut x);
            draw_seg(
                d2d,
                &mut x,
                &format!("{ms:.1} ms"),
                TextStyle::Tiny,
                p.text_muted,
            );
        }
    }

    if let Some((msg, is_err)) = toast {
        draw_sep(d2d, &mut x);
        draw_seg(
            d2d,
            &mut x,
            &rdir_core::sanitize_display_name(&msg),
            TextStyle::Small,
            if is_err { p.danger } else { p.accent },
        );
    }

    // Quick view buttons on right
    let large_r = Rect::from_min_size(rect.r - 30.0, cy - 10.0, 22.0, 20.0);
    let det_r = Rect::from_min_size(large_r.l - 24.0, cy - 10.0, 22.0, 20.0);
    let is_det = matches!(app.config.view_mode, ViewMode::Details | ViewMode::Compact);

    let dh = app.is_hovered(det_r);
    if is_det || dh {
        d2d.fill_rounded_rect(
            det_r,
            3.0,
            if is_det {
                p.bg_row_selected
            } else {
                p.bg_pill_hover
            },
        );
    }
    paint_ui_icon(
        d2d,
        det_r.shrink(4.5),
        UiIcon::ViewDetails,
        if is_det { p.accent } else { p.text_secondary },
    );
    app.push_hit(
        det_r,
        HitTarget::QuickView(ViewMode::Details),
        Some("Details view"),
    );

    let lh = app.is_hovered(large_r);
    if !is_det || lh {
        d2d.fill_rounded_rect(
            large_r,
            3.0,
            if !is_det {
                p.bg_row_selected
            } else {
                p.bg_pill_hover
            },
        );
    }
    paint_ui_icon(
        d2d,
        large_r.shrink(4.5),
        UiIcon::ViewGrid,
        if !is_det { p.accent } else { p.text_secondary },
    );
    app.push_hit(
        large_r,
        HitTarget::QuickView(ViewMode::LargeIcons),
        Some("Large icons view"),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_label_btn(
    app: &RDirApp,
    d2d: &D2dRenderer,
    x: f32,
    cy: f32,
    icon: UiIcon,
    label: &str,
    chevron: bool,
    enabled: bool,
    p: &Palette,
) -> Rect {
    let text_w = d2d.measure_single_line_width(label, TextStyle::Body);
    let w = 8.0 + 15.0 + 6.0 + text_w + if chevron { 15.0 } else { 0.0 } + 8.0;
    let r = Rect::from_min_size(x, cy - 14.0, w, 28.0);
    if enabled && app.is_hovered(r) {
        d2d.fill_rounded_rect(r, 4.0, p.bg_pill_hover);
    }
    let fg = if enabled {
        p.text_primary
    } else {
        p.text_disabled
    };
    let icon_r = Rect::from_min_size(r.l + 8.0, cy - 7.5, 15.0, 15.0);
    paint_ui_icon(d2d, icon_r, icon, fg);
    let text_r = Rect::from_min_size(icon_r.r + 6.0, r.t, text_w + 2.0, r.height());
    d2d.draw_text(text_r, label, TextStyle::Body, TextAlign::Left, fg);
    if chevron {
        let cr = Rect::from_min_size(r.r - 17.0, cy - 5.0, 10.0, 10.0);
        paint_ui_icon(d2d, cr, UiIcon::ChevronDown, p.text_muted);
    }
    r
}

#[allow(clippy::too_many_arguments)]
fn draw_toggle_btn_right(
    app: &RDirApp,
    d2d: &D2dRenderer,
    right_x: f32,
    cy: f32,
    icon: UiIcon,
    label: &str,
    active: bool,
    p: &Palette,
) -> Rect {
    let text_w = d2d.measure_single_line_width(label, TextStyle::Body);
    let w = 8.0 + 14.0 + 5.0 + text_w + 8.0;
    let r = Rect::from_min_size(right_x - w, cy - 14.0, w, 28.0);
    let hov = app.is_hovered(r);
    if active {
        d2d.fill_rounded_rect(r, 4.0, p.bg_row_selected);
        d2d.stroke_rounded_rect(r, 4.0, p.accent, 1.0);
    } else if hov {
        d2d.fill_rounded_rect(r, 4.0, p.bg_pill_hover);
    }
    let fg = if active { p.accent } else { p.text_secondary };
    paint_ui_icon(
        d2d,
        Rect::from_min_size(r.l + 8.0, cy - 7.0, 14.0, 14.0),
        icon,
        fg,
    );
    d2d.draw_text(
        Rect::from_min_size(r.l + 27.0, r.t, text_w + 2.0, r.height()),
        label,
        TextStyle::Body,
        TextAlign::Left,
        if active {
            p.text_primary
        } else {
            p.text_secondary
        },
    );
    r
}

fn draw_cmd_divider(d2d: &D2dRenderer, x: f32, cy: f32, p: &Palette) -> f32 {
    let sx = x + 3.0;
    d2d.line(Pt::new(sx, cy - 9.0), Pt::new(sx, cy + 9.0), p.border, 1.0);
    sx + 7.0
}

pub fn paint_location_icon(d2d: &D2dRenderer, rect: Rect, loc: &TabLocation, p: &Palette) {
    match loc {
        TabLocation::Home => paint_home_icon(d2d, rect, p),
        TabLocation::ThisPc => paint_this_pc_icon(d2d, rect, p),
        TabLocation::Dir(path) if is_drive_root(path) => {
            let is_sys = path
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("C:");
            paint_drive_icon(d2d, rect, is_sys, p);
        }
        TabLocation::Dir(_) => paint_entry_icon(d2d, rect, FileCategory::Folder, p),
    }
}

pub fn is_drive_root(path: &Path) -> bool {
    let s = path.to_string_lossy();
    let trimmed = s.trim_end_matches(['\\', '/']);
    trimmed.len() == 2 && trimmed.ends_with(':')
}

pub fn build_breadcrumbs(path: &Path, drives: &[rdir_core::DriveInfo]) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let raw_full = path.to_string_lossy();
    let is_unc_verbatim = raw_full.len() >= 8 && raw_full[..8].eq_ignore_ascii_case(r"\\?\UNC\");
    let raw: &str = if !is_unc_verbatim {
        raw_full.strip_prefix(r"\\?\").unwrap_or(&raw_full)
    } else {
        &raw_full
    };
    if is_unc_verbatim || raw.starts_with(r"\\") || raw.starts_with("//") {
        let rest = if is_unc_verbatim {
            &raw[8..]
        } else {
            &raw[2..]
        };
        let parts: Vec<&str> = rest.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
        if parts.is_empty() {
            return out;
        }
        let mut acc = if parts.len() >= 2 {
            let root = format!(r"\\{}\{}", parts[0], parts[1]);
            out.push((root.clone(), PathBuf::from(&root)));
            PathBuf::from(root)
        } else {
            let root = format!(r"\\{}", parts[0]);
            out.push((root.clone(), PathBuf::from(&root)));
            PathBuf::from(root)
        };
        for part in parts.iter().skip(2) {
            acc.push(part);
            out.push(((*part).to_string(), acc.clone()));
        }
        return out;
    }

    let parts: Vec<&str> = raw.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return out;
    }

    let mut acc = PathBuf::new();
    for (idx, part) in parts.iter().enumerate() {
        let is_win_drive = idx == 0 && part.len() == 2 && part.ends_with(':');
        if is_win_drive {
            acc.push(format!("{part}\\"));
            let upper = part.to_ascii_uppercase();
            let label = drives
                .iter()
                .find(|d| {
                    d.root
                        .to_string_lossy()
                        .trim_end_matches(['\\', '/'])
                        .eq_ignore_ascii_case(&upper)
                })
                .map(|d| d.display_name())
                .unwrap_or_else(|| part.to_string());
            out.push((label, acc.clone()));
        } else {
            acc.push(part);
            out.push(((*part).to_string(), acc.clone()));
        }
    }
    out
}

pub fn truncate_str(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let out: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{out}...")
    } else {
        out
    }
}

pub fn build_new_menu(anchor: Pt, parent: PathBuf) -> PopupMenuState {
    PopupMenuState::new(
        anchor,
        195.0,
        vec![
            MenuItem::item(
                "Folder",
                "Ctrl+Shift+N",
                false,
                MenuAction::NewFolder(parent.clone()),
            ),
            MenuItem::item(
                "Text Document",
                "",
                false,
                MenuAction::NewFile(parent.clone()),
            ),
            MenuItem::Separator,
            MenuItem::item(
                "Open Terminal Here",
                "",
                false,
                MenuAction::OpenTerminal(parent),
            ),
        ],
    )
}

pub fn build_sort_menu(anchor: Pt, key: SortKey, order: SortOrder) -> PopupMenuState {
    PopupMenuState::new(
        anchor,
        175.0,
        vec![
            MenuItem::item(
                "Name",
                "",
                key == SortKey::Name,
                MenuAction::SetSort(SortKey::Name),
            ),
            MenuItem::item(
                "Date modified",
                "",
                key == SortKey::Modified,
                MenuAction::SetSort(SortKey::Modified),
            ),
            MenuItem::item(
                "Type",
                "",
                key == SortKey::Kind,
                MenuAction::SetSort(SortKey::Kind),
            ),
            MenuItem::item(
                "Size",
                "",
                key == SortKey::Size,
                MenuAction::SetSort(SortKey::Size),
            ),
            MenuItem::Separator,
            MenuItem::item(
                "Ascending",
                "",
                order == SortOrder::Asc,
                MenuAction::SetSortOrder(SortOrder::Asc),
            ),
            MenuItem::item(
                "Descending",
                "",
                order == SortOrder::Desc,
                MenuAction::SetSortOrder(SortOrder::Desc),
            ),
        ],
    )
}

pub fn build_view_menu(
    anchor: Pt,
    mode: ViewMode,
    show_hidden: bool,
    dual: bool,
    preview: bool,
) -> PopupMenuState {
    PopupMenuState::new(
        anchor,
        210.0,
        vec![
            MenuItem::item(
                "Extra large icons",
                "",
                mode == ViewMode::ExtraLargeIcons,
                MenuAction::SetViewMode(ViewMode::ExtraLargeIcons),
            ),
            MenuItem::item(
                "Large icons",
                "",
                mode == ViewMode::LargeIcons,
                MenuAction::SetViewMode(ViewMode::LargeIcons),
            ),
            MenuItem::item(
                "Medium icons",
                "",
                mode == ViewMode::MediumIcons,
                MenuAction::SetViewMode(ViewMode::MediumIcons),
            ),
            MenuItem::item(
                "Details",
                "",
                mode == ViewMode::Details,
                MenuAction::SetViewMode(ViewMode::Details),
            ),
            MenuItem::item(
                "Compact view",
                "",
                mode == ViewMode::Compact,
                MenuAction::SetViewMode(ViewMode::Compact),
            ),
            MenuItem::Separator,
            MenuItem::item(
                "Hidden items",
                "Ctrl+H",
                show_hidden,
                MenuAction::ToggleHidden,
            ),
            MenuItem::Separator,
            MenuItem::item("Dual-Pane split", "F3", dual, MenuAction::ToggleDualPane),
            MenuItem::item("Preview pane", "Alt+P", preview, MenuAction::TogglePreview),
        ],
    )
}

pub fn build_more_menu(app: &RDirApp, anchor: Pt) -> PopupMenuState {
    let active_pane = app.active_pane;
    let in_dir = app.pane(active_pane).tab().current_dir().is_some();
    let has_sel = in_dir
        && app
            .pane(active_pane)
            .tab()
            .primary_selected_entry()
            .is_some();
    let mut items = Vec::new();
    if let Some(u) = app.undo_stack.undo_label() {
        items.push(MenuItem::item(
            format!("Undo {u}"),
            "Ctrl+Z",
            false,
            MenuAction::Undo,
        ));
    }
    if let Some(r) = app.undo_stack.redo_label() {
        items.push(MenuItem::item(
            format!("Redo {r}"),
            "Ctrl+Y",
            false,
            MenuAction::Redo,
        ));
    }
    if !items.is_empty() {
        items.push(MenuItem::Separator);
    }
    items.push(MenuItem::item(
        "Command Palette",
        "Ctrl+K",
        false,
        MenuAction::OpenPalette,
    ));
    items.push(MenuItem::item(
        "Recursive Search",
        "Ctrl+Shift+F",
        false,
        MenuAction::OpenRecursiveSearch,
    ));
    if in_dir {
        items.push(MenuItem::item(
            "Select all",
            "Ctrl+A",
            false,
            MenuAction::SelectAll(active_pane),
        ));
    }
    if has_sel {
        items.push(MenuItem::item(
            "Properties",
            "Alt+Enter",
            false,
            MenuAction::PropertiesSelected(active_pane),
        ));
    }
    if let Some(dir) = app.active_dir() {
        items.push(MenuItem::item(
            "Open Terminal Here",
            "",
            false,
            MenuAction::OpenTerminal(dir),
        ));
    }
    items.push(MenuItem::Separator);
    items.push(MenuItem::item(
        if app.config.dark_mode {
            "Switch to Light theme"
        } else {
            "Switch to Dark theme"
        },
        "",
        false,
        MenuAction::ToggleTheme,
    ));
    items.push(MenuItem::item(
        "About RDir",
        "",
        false,
        MenuAction::OpenAbout,
    ));
    PopupMenuState::new(anchor, 225.0, items)
}

pub fn build_tab_menu(
    anchor: Pt,
    tab_idx: usize,
    tab_count: usize,
    has_closed: bool,
) -> PopupMenuState {
    let mut items = vec![
        MenuItem::item("New tab", "Ctrl+T", false, MenuAction::TabNew),
        MenuItem::item(
            "Duplicate tab",
            "",
            false,
            MenuAction::TabDuplicate(tab_idx),
        ),
    ];
    if has_closed {
        items.push(MenuItem::item(
            "Reopen closed tab",
            "Ctrl+Shift+T",
            false,
            MenuAction::TabReopenClosed,
        ));
    }
    if tab_count > 1 {
        items.push(MenuItem::Separator);
        items.push(MenuItem::item(
            "Close tab",
            "Ctrl+W",
            false,
            MenuAction::TabClose(tab_idx),
        ));
        items.push(MenuItem::item(
            "Close other tabs",
            "",
            false,
            MenuAction::TabCloseOthers(tab_idx),
        ));
    }
    PopupMenuState::new(anchor, 195.0, items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breadcrumbs_use_drive_root_backslash_and_drive_label() {
        let drives = vec![rdir_core::DriveInfo {
            root: PathBuf::from(r"E:\"),
            label: String::from("Data"),
            total_bytes: 1,
            free_bytes: 1,
            fs_name: String::from("NTFS"),
            kind: rdir_core::DriveKind::Fixed,
        }];
        let crumbs = build_breadcrumbs(Path::new(r"E:\Demo\Project"), &drives);
        assert_eq!(crumbs.len(), 3);
        assert_eq!(crumbs[0].0, "Data (E:)");
        assert_eq!(crumbs[0].1, PathBuf::from(r"E:\"));
        assert_eq!(crumbs[1].0, "Demo");
        assert_eq!(crumbs[1].1, PathBuf::from(r"E:\Demo"));
        assert_eq!(crumbs[2].0, "Project");
        assert_eq!(crumbs[2].1, PathBuf::from(r"E:\Demo\Project"));
    }

    #[test]
    fn breadcrumbs_preserve_unc_prefix() {
        let crumbs = build_breadcrumbs(Path::new(r"\\fileserver\shared\docs\2026"), &[]);
        assert_eq!(crumbs.len(), 3);
        assert_eq!(crumbs[0].0, r"\\fileserver\shared");
        assert_eq!(crumbs[0].1, PathBuf::from(r"\\fileserver\shared"));
        assert_eq!(crumbs[1].0, "docs");
        assert_eq!(crumbs[1].1, PathBuf::from(r"\\fileserver\shared\docs"));
        assert_eq!(crumbs[2].0, "2026");
        assert_eq!(crumbs[2].1, PathBuf::from(r"\\fileserver\shared\docs\2026"));
    }
}
