use std::path::{Path, PathBuf};

use rdir_core::{
    format_size, is_fast_image_thumb_ext, is_shell_thumbnail_ext, is_thumbnail_ext, FileCategory,
    FileEntry, PreviewData, SearchMatchKind, SortKey, SortOrder, ViewMode,
};

use crate::app::{ActiveDrag, HitTarget, RDirApp, ScrollTarget};
use crate::d2d::{D2dBitmap, D2dRenderer};
use crate::geom::{Color, Pt, Rect, TextAlign, TextStyle};
use crate::icons::{
    paint_drive_icon, paint_entry_icon, paint_pin_icon, paint_quick_access_icon,
    paint_shortcut_badge, paint_ui_icon, paint_video_play_badge, UiIcon,
};
use crate::menu::{MenuAction, MenuItem, PopupMenuState};
use crate::state::{shell_icon_cache_key, DialogKind, PaneId, PendingConflictOp, TabLocation};
use crate::text_input::{paint_text_input, TextInputId};
use crate::theme::Palette;
use crate::ui_chrome::truncate_str;
use crate::ui_sidebar::draw_scrollbar;

pub fn render_panes(app: &mut RDirApp, d2d: &mut D2dRenderer, rect: Rect, p: &Palette) {
    d2d.fill_rect(rect, p.bg_content);

    if !app.config.dual_pane {
        app.layout.dual_splitter_rect = Rect::ZERO;
        app.layout.pane_rects = [rect, Rect::ZERO];
        app.layout.list_rects[1] = Rect::ZERO;
        app.layout.row_hit_rects[1].clear();
        render_single_pane(app, d2d, PaneId::Left, rect, p, false);
    } else {
        let splitter_w = 6.0;
        let ratio = app.config.dual_split_ratio.clamp(0.25, 0.75);
        let max_left = (rect.width() - splitter_w - 180.0).max(180.0);
        let left_w = ((rect.width() - splitter_w) * ratio).clamp(180.0, max_left);
        let left_rect = Rect::from_min_size(rect.l, rect.t, left_w, rect.height());
        let split_rect = Rect::from_min_size(left_rect.r, rect.t, splitter_w, rect.height());
        let right_rect = Rect::from_min_max(split_rect.r, rect.t, rect.r, rect.b);

        app.layout.dual_splitter_rect = split_rect;
        app.layout.pane_rects = [left_rect, right_rect];

        let split_hov =
            app.is_hovered(split_rect) || matches!(app.active_drag, ActiveDrag::DualSplitter);
        d2d.line(
            Pt::new(split_rect.center().x, split_rect.t + 4.0),
            Pt::new(split_rect.center().x, split_rect.b - 4.0),
            if split_hov { p.accent } else { p.border_subtle },
            if split_hov { 2.0 } else { 1.0 },
        );
        app.push_hit(split_rect, HitTarget::DualSplitter, None);

        render_single_pane(app, d2d, PaneId::Left, left_rect, p, true);
        render_single_pane(app, d2d, PaneId::Right, right_rect, p, true);
    }
}

fn render_single_pane(
    app: &mut RDirApp,
    d2d: &mut D2dRenderer,
    pane: PaneId,
    pane_rect: Rect,
    p: &Palette,
    show_dual_chrome: bool,
) {
    d2d.push_clip(pane_rect);
    let is_active = app.active_pane == pane;
    app.layout.row_hit_rects[pane.idx()].clear();

    let mut content_rect = pane_rect;
    if show_dual_chrome {
        let header_h = 28.0;
        let hr = Rect::from_min_size(pane_rect.l, pane_rect.t, pane_rect.width(), header_h);
        d2d.fill_rect(
            hr,
            if is_active {
                p.bg_nav_bar
            } else {
                p.bg_sidebar
            },
        );
        d2d.line(
            Pt::new(hr.l, hr.b - 0.5),
            Pt::new(hr.r, hr.b - 0.5),
            if is_active { p.accent } else { p.border_subtle },
            if is_active { 1.5 } else { 1.0 },
        );

        let title = rdir_core::sanitize_display_name(&app.pane(pane).tab().location.display_path());
        let tr = Rect::from_min_max(hr.l + 10.0, hr.t, hr.r - 58.0, hr.b);
        d2d.draw_text(
            tr,
            &title,
            TextStyle::Small,
            TextAlign::Left,
            if is_active {
                p.text_primary
            } else {
                p.text_secondary
            },
        );
        app.push_hit(hr, HitTarget::ActivatePane(pane), None);

        let sync_r = Rect::from_center_size(Pt::new(hr.r - 16.0, hr.center().y), 22.0, 22.0);
        let up_r = Rect::from_center_size(Pt::new(sync_r.l - 14.0, hr.center().y), 22.0, 22.0);
        if app.is_hovered(up_r) {
            d2d.fill_rounded_rect(up_r, 3.0, p.bg_pill_hover);
        }
        paint_ui_icon(d2d, up_r.shrink(5.0), UiIcon::Up, p.text_secondary);
        app.push_hit(up_r, HitTarget::PaneUp(pane), Some("Up one folder"));

        if app.is_hovered(sync_r) {
            d2d.fill_rounded_rect(sync_r, 3.0, p.bg_pill_hover);
        }
        paint_ui_icon(d2d, sync_r.shrink(5.0), UiIcon::Sync, p.text_secondary);
        app.push_hit(
            sync_r,
            HitTarget::PaneSync(pane),
            Some("Sync other pane here"),
        );

        content_rect.t = hr.b;
    }

    // Highlight border when dragging items over an inactive pane in Dual-Pane mode
    if show_dual_chrome
        && matches!(app.active_drag, ActiveDrag::ItemDrag(_))
        && app.is_hovered(content_rect)
        && !is_active
    {
        d2d.stroke_rect(content_rect.shrink(1.0), p.accent, 1.5);
    }

    app.layout.list_rects[pane.idx()] = content_rect;
    app.push_hit(content_rect, HitTarget::PaneBackground(pane), None);

    let searching = app.pane(pane).tab().is_search_active();
    let loc = app.pane(pane).tab().location.clone();
    let mut rename_rect: Option<Rect> = None;

    if searching {
        rename_rect = render_inline_search_view(app, d2d, pane, content_rect, p);
    } else {
        match loc {
            TabLocation::Home => render_home_view(app, d2d, pane, content_rect, p),
            TabLocation::ThisPc => render_this_pc_view(app, d2d, pane, content_rect, p),
            TabLocation::Dir(dir) => {
                let err = app.pane(pane).tab().error.clone();
                let loading = app.pane(pane).tab().loading;
                let empty = app.pane(pane).tab().visible.is_empty();
                if let Some(msg) = err {
                    let tr = Rect::from_min_size(
                        content_rect.l + 20.0,
                        content_rect.t + 24.0,
                        (content_rect.width() - 40.0).max(80.0),
                        60.0,
                    );
                    d2d.draw_text_wrapped(
                        tr,
                        &format!("Cannot open folder: {msg}"),
                        TextStyle::Body,
                        TextAlign::Left,
                        p.danger,
                    );
                } else if loading && empty {
                    d2d.draw_text(
                        Rect::from_min_size(
                            content_rect.l + 20.0,
                            content_rect.t + 24.0,
                            200.0,
                            24.0,
                        ),
                        "Loading folder...",
                        TextStyle::Body,
                        TextAlign::Left,
                        p.text_muted,
                    );
                } else if empty {
                    d2d.draw_text(
                        Rect::from_min_size(
                            content_rect.l,
                            content_rect.t + 44.0,
                            content_rect.width(),
                            24.0,
                        ),
                        "This folder is empty.",
                        TextStyle::Body,
                        TextAlign::Center,
                        p.text_muted,
                    );
                } else {
                    match app.config.view_mode {
                        ViewMode::Details => {
                            rename_rect =
                                render_details_view(app, d2d, pane, content_rect, &dir, false, p);
                        }
                        ViewMode::Compact => {
                            rename_rect =
                                render_details_view(app, d2d, pane, content_rect, &dir, true, p);
                        }
                        ViewMode::MediumIcons => {
                            rename_rect = render_icon_grid_view(
                                app,
                                d2d,
                                pane,
                                content_rect,
                                &dir,
                                104.0,
                                108.0,
                                48.0,
                                p,
                            );
                        }
                        ViewMode::LargeIcons => {
                            rename_rect = render_icon_grid_view(
                                app,
                                d2d,
                                pane,
                                content_rect,
                                &dir,
                                136.0,
                                146.0,
                                84.0,
                                p,
                            );
                        }
                        ViewMode::ExtraLargeIcons => {
                            rename_rect = render_icon_grid_view(
                                app,
                                d2d,
                                pane,
                                content_rect,
                                &dir,
                                184.0,
                                198.0,
                                128.0,
                                p,
                            );
                        }
                    }
                }
            }
        }
    }

    // Inline rename overlay (F2)
    if app.pane(pane).tab().inline_rename.is_some() {
        if let Some(rr) = rename_rect {
            if rr.b <= app.layout.list_rects[pane.idx()].t
                || rr.t >= app.layout.list_rects[pane.idx()].b
            {
                app.cancel_inline_rename(pane);
            } else {
                d2d.fill_rounded_rect(rr, 3.0, p.bg_address_box);
                d2d.stroke_rounded_rect(rr, 3.0, p.accent, 1.0);
                let focused = app.focused_input == TextInputId::InlineRename;
                if focused {
                    app.layout.focused_input_rect = Some(rr);
                }
                paint_text_input(
                    d2d,
                    rr,
                    &mut app.rename_input,
                    "",
                    focused,
                    TextStyle::Body,
                    p,
                );
                app.push_hit(
                    rr,
                    HitTarget::TextInput(TextInputId::InlineRename, rr),
                    None,
                );
            }
        } else {
            app.cancel_inline_rename(pane);
        }
    }

    // Marquee selection lasso (scroll-aware)
    if let Some(m) = app.pane(pane).tab().marquee {
        let cur_scroll = app.pane(pane).tab().scroll_y;
        let orig_y = m.origin.y + (m.origin_scroll_y - cur_scroll);
        let mr = Rect::from_min_max(
            m.origin.x.min(m.current.x),
            orig_y.min(m.current.y),
            m.origin.x.max(m.current.x),
            orig_y.max(m.current.y),
        )
        .intersect(content_rect);
        d2d.fill_rect(mr, p.accent_soft);
        d2d.stroke_rect(mr, p.accent, 1.0);
    }

    d2d.pop_clip();
}

fn render_home_view(
    app: &mut RDirApp,
    d2d: &mut D2dRenderer,
    pane: PaneId,
    rect: Rect,
    p: &Palette,
) {
    let pad = 20.0;
    let mut y = rect.t + 16.0 - app.pane(pane).tab().scroll_y;
    let content_w = (rect.width() - pad * 2.0 - 8.0).max(200.0);

    // Quick access section
    d2d.draw_text(
        Rect::from_min_size(rect.l + pad, y, content_w, 24.0),
        "Quick access",
        TextStyle::Heading,
        TextAlign::Left,
        p.text_primary,
    );
    y += 32.0;

    let tile_w = 188.0f32.min(content_w);
    let tile_h = 56.0;
    let gap = 10.0;
    let cols = ((content_w + gap) / (tile_w + gap)).floor().max(1.0) as usize;

    let qa: Vec<_> = app
        .quick_access
        .iter()
        .filter(|q| q.label != "Home")
        .cloned()
        .collect();
    for (idx, item) in qa.iter().enumerate() {
        let col = idx % cols;
        let row = idx / cols;
        let tx = rect.l + pad + col as f32 * (tile_w + gap);
        let ty = y + row as f32 * (tile_h + gap);
        let tr = Rect::from_min_size(tx, ty, tile_w, tile_h);
        if tr.b >= rect.t && tr.t <= rect.b {
            let hov = app.is_hovered(tr);
            d2d.fill_rounded_rect(tr, 6.0, if hov { p.bg_card_hover } else { p.bg_card });
            if hov {
                d2d.stroke_rounded_rect(tr, 6.0, p.border, 1.0);
            }
            let ir = Rect::from_min_size(tr.l + 12.0, tr.center().y - 16.0, 32.0, 32.0);
            paint_quick_access_icon(d2d, ir, &item.label, p);
            let lbl_r =
                Rect::from_min_max(ir.r + 12.0, tr.t + 10.0, tr.r - 24.0, tr.center().y + 2.0);
            d2d.draw_text(
                lbl_r,
                &item.label,
                TextStyle::BodyBold,
                TextAlign::Left,
                p.text_primary,
            );
            let sub_r = Rect::from_min_max(ir.r + 12.0, tr.center().y, tr.r - 12.0, tr.b - 8.0);
            d2d.draw_text(
                sub_r,
                "Pinned",
                TextStyle::Tiny,
                TextAlign::Left,
                p.text_muted,
            );
            paint_pin_icon(
                d2d,
                Rect::from_min_size(tr.r - 18.0, tr.t + 10.0, 10.0, 10.0),
                p.text_muted,
            );
            app.push_hit(
                tr.intersect(rect),
                HitTarget::CardNav(pane, TabLocation::Dir(item.path.clone())),
                Some(&item.path.to_string_lossy()),
            );
        }
    }
    let qa_rows = qa.len().div_ceil(cols);
    y += qa_rows as f32 * (tile_h + gap) + 18.0;

    // Bookmarks section (if any)
    if !app.config.bookmarks.is_empty() {
        d2d.draw_text(
            Rect::from_min_size(rect.l + pad, y, content_w, 24.0),
            "Bookmarks",
            TextStyle::Heading,
            TextAlign::Left,
            p.text_primary,
        );
        y += 32.0;
        let bms = app.config.bookmarks.clone();
        for (idx, bm) in bms.iter().enumerate() {
            let col = idx % cols;
            let row = idx / cols;
            let tx = rect.l + pad + col as f32 * (tile_w + gap);
            let ty = y + row as f32 * (tile_h + gap);
            let tr = Rect::from_min_size(tx, ty, tile_w, tile_h);
            if tr.b >= rect.t && tr.t <= rect.b {
                let hov = app.is_hovered(tr);
                d2d.fill_rounded_rect(tr, 6.0, if hov { p.bg_card_hover } else { p.bg_card });
                if hov {
                    d2d.stroke_rounded_rect(tr, 6.0, p.border, 1.0);
                }
                let ir = Rect::from_min_size(tr.l + 12.0, tr.center().y - 16.0, 32.0, 32.0);
                paint_entry_icon(d2d, ir, FileCategory::Folder, p);
                let name = bm
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| bm.to_string_lossy().into_owned());
                let lbl_r =
                    Rect::from_min_max(ir.r + 12.0, tr.t + 10.0, tr.r - 12.0, tr.center().y + 2.0);
                d2d.draw_text(
                    lbl_r,
                    &rdir_core::sanitize_display_name(&name),
                    TextStyle::BodyBold,
                    TextAlign::Left,
                    p.text_primary,
                );
                let sub_r = Rect::from_min_max(ir.r + 12.0, tr.center().y, tr.r - 12.0, tr.b - 8.0);
                let bm_safe = rdir_core::sanitize_display_name(&bm.to_string_lossy());
                d2d.draw_text(
                    sub_r,
                    &bm_safe,
                    TextStyle::Tiny,
                    TextAlign::Left,
                    p.text_muted,
                );
                app.push_hit(
                    tr.intersect(rect),
                    HitTarget::CardNav(pane, TabLocation::Dir(bm.clone())),
                    Some(&bm_safe),
                );
            }
        }
        let bm_rows = bms.len().div_ceil(cols);
        y += bm_rows as f32 * (tile_h + gap) + 18.0;
    }

    y = render_drive_cards(app, d2d, pane, rect, pad, y, content_w, p);
    let content_h = (y + app.pane(pane).tab().scroll_y - rect.t) + 20.0;
    app.layout.list_content_heights[pane.idx()] = content_h;
    let max_scroll = (content_h - rect.height()).max(0.0);
    app.pane_mut(pane).tab_mut().scroll_y = app.pane(pane).tab().scroll_y.clamp(0.0, max_scroll);
    draw_scrollbar(
        app,
        d2d,
        rect,
        content_h,
        app.pane(pane).tab().scroll_y,
        ScrollTarget::Pane(pane),
        p,
    );
}

fn render_this_pc_view(
    app: &mut RDirApp,
    d2d: &mut D2dRenderer,
    pane: PaneId,
    rect: Rect,
    p: &Palette,
) {
    let pad = 20.0;
    let y = rect.t + 16.0 - app.pane(pane).tab().scroll_y;
    let content_w = (rect.width() - pad * 2.0 - 8.0).max(200.0);
    let end_y = render_drive_cards(app, d2d, pane, rect, pad, y, content_w, p);
    let content_h = (end_y + app.pane(pane).tab().scroll_y - rect.t) + 20.0;
    app.layout.list_content_heights[pane.idx()] = content_h;
    let max_scroll = (content_h - rect.height()).max(0.0);
    app.pane_mut(pane).tab_mut().scroll_y = app.pane(pane).tab().scroll_y.clamp(0.0, max_scroll);
    draw_scrollbar(
        app,
        d2d,
        rect,
        content_h,
        app.pane(pane).tab().scroll_y,
        ScrollTarget::Pane(pane),
        p,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_drive_cards(
    app: &mut RDirApp,
    d2d: &D2dRenderer,
    pane: PaneId,
    clip: Rect,
    pad: f32,
    mut y: f32,
    content_w: f32,
    p: &Palette,
) -> f32 {
    d2d.draw_text(
        Rect::from_min_size(clip.l + pad, y, content_w, 24.0),
        "Devices and drives",
        TextStyle::Heading,
        TextAlign::Left,
        p.text_primary,
    );
    y += 32.0;

    let card_w = 248.0f32.min(content_w);
    let card_h = 68.0;
    let gap = 12.0;
    let cols = ((content_w + gap) / (card_w + gap)).floor().max(1.0) as usize;
    let drives = app.drives.clone();

    if drives.is_empty() {
        d2d.draw_text(
            Rect::from_min_size(clip.l + pad, y, content_w, 24.0),
            "Scanning drives...",
            TextStyle::Body,
            TextAlign::Left,
            p.text_muted,
        );
        return y + 36.0;
    }

    for (idx, drv) in drives.iter().enumerate() {
        let col = idx % cols;
        let row = idx / cols;
        let dx = clip.l + pad + col as f32 * (card_w + gap);
        let dy = y + row as f32 * (card_h + gap);
        let dr = Rect::from_min_size(dx, dy, card_w, card_h);
        if dr.b >= clip.t && dr.t <= clip.b {
            let hov = app.is_hovered(dr);
            d2d.fill_rounded_rect(dr, 6.0, if hov { p.bg_card_hover } else { p.bg_card });
            if hov {
                d2d.stroke_rounded_rect(dr, 6.0, p.border, 1.0);
            }
            let is_sys = drv
                .root
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("C:");
            let ir = Rect::from_min_size(dr.l + 12.0, dr.center().y - 20.0, 40.0, 40.0);
            paint_drive_icon(d2d, ir, is_sys, p);

            let tx = ir.r + 12.0;
            let tw = (dr.r - 12.0 - tx).max(40.0);
            d2d.draw_text(
                Rect::from_min_size(tx, dr.t + 10.0, tw, 18.0),
                &rdir_core::sanitize_display_name(&drv.display_name()),
                TextStyle::BodyBold,
                TextAlign::Left,
                p.text_primary,
            );

            let bar_r = Rect::from_min_size(tx, dr.t + 32.0, tw, 8.0);
            d2d.fill_rounded_rect(bar_r, 3.0, p.bar_track);
            let frac = drv.used_fraction().clamp(0.0, 1.0);
            if frac > 0.0 {
                let fill_w = (bar_r.width() * frac).max(4.0);
                d2d.fill_rounded_rect(
                    Rect::from_min_size(bar_r.l, bar_r.t, fill_w, bar_r.height()),
                    3.0,
                    if frac >= 0.90 {
                        p.drive_bar_full
                    } else {
                        p.drive_bar_ok
                    },
                );
            }

            let cap = if drv.total_bytes > 0 {
                format!(
                    "{} free of {}",
                    format_size(drv.free_bytes),
                    format_size(drv.total_bytes)
                )
            } else {
                drv.fs_name.clone()
            };
            d2d.draw_text(
                Rect::from_min_size(tx, dr.t + 44.0, tw, 16.0),
                &cap,
                TextStyle::Tiny,
                TextAlign::Left,
                p.text_secondary,
            );

            app.push_hit(
                dr.intersect(clip),
                HitTarget::CardNav(pane, TabLocation::Dir(drv.root.clone())),
                None,
            );
        }
    }
    let rows = drives.len().div_ceil(cols);
    y + rows as f32 * (card_h + gap)
}

#[allow(clippy::too_many_arguments)]
fn render_details_view(
    app: &mut RDirApp,
    d2d: &mut D2dRenderer,
    pane: PaneId,
    rect: Rect,
    _dir: &Path,
    compact: bool,
    p: &Palette,
) -> Option<Rect> {
    let header_h = if compact { 0.0 } else { 28.0 };
    let row_h = if compact { 24.0 } else { 30.0 };

    let col_name = app.config.col_name_width.clamp(140.0, 900.0);
    let col_mod = app.config.col_mod_width.clamp(90.0, 280.0);
    let col_kind = app.config.col_kind_width.clamp(65.0, 220.0);
    let col_size = app.config.col_size_width.clamp(65.0, 200.0);

    let x_name = rect.l + 10.0;
    let x_mod = x_name + col_name;
    let x_kind = x_mod + col_mod;
    let x_size = x_kind + col_kind;

    if !compact {
        let hr = Rect::from_min_size(rect.l, rect.t, rect.width(), header_h);
        d2d.fill_rect(hr, p.bg_content);
        d2d.line(
            Pt::new(hr.l, hr.b - 0.5),
            Pt::new(hr.r, hr.b - 0.5),
            p.border_subtle,
            1.0,
        );
        let (sk, so) = {
            let t = app.pane(pane).tab();
            (t.sort_key, t.sort_order)
        };
        let cols = [
            ("Name", SortKey::Name, x_name, col_name, 0usize),
            ("Date modified", SortKey::Modified, x_mod, col_mod, 1usize),
            ("Type", SortKey::Kind, x_kind, col_kind, 2usize),
            ("Size", SortKey::Size, x_size, col_size, 3usize),
        ];
        for (lbl, key, cx, cw, split_idx) in cols {
            let cr = Rect::from_min_size(cx, hr.t, (cw - 6.0).max(20.0), header_h);
            let cr_clip = cr.intersect(hr);
            let hov = app.is_hovered(cr_clip);
            if hov {
                d2d.fill_rect(cr_clip, p.bg_row_hover);
            }
            let arrow = if sk == key {
                if so == SortOrder::Asc {
                    " ▲"
                } else {
                    " ▼"
                }
            } else {
                ""
            };
            d2d.draw_text(
                cr.shrink2(4.0, 0.0),
                &format!("{lbl}{arrow}"),
                TextStyle::Small,
                if key == SortKey::Size {
                    TextAlign::Right
                } else {
                    TextAlign::Left
                },
                if sk == key || hov {
                    p.text_primary
                } else {
                    p.text_secondary
                },
            );
            app.push_hit(cr_clip, HitTarget::ColSort(pane, key), None);

            let sr = Rect::from_min_size(cx + cw - 5.0, hr.t + 4.0, 6.0, header_h - 8.0);
            let sr_clip = sr.intersect(hr);
            if sr_clip.width() > 0.0 {
                d2d.line(
                    Pt::new(sr.center().x, sr.t),
                    Pt::new(sr.center().x, sr.b),
                    p.border_subtle,
                    1.0,
                );
                app.push_hit(sr_clip, HitTarget::ColSplitter(split_idx), None);
            }
        }
    }

    let list_rect = Rect::from_min_max(rect.l, rect.t + header_h, rect.r, rect.b);
    let count = app.pane(pane).tab().visible.len();
    let content_h = count as f32 * row_h + 12.0;
    app.layout.list_content_heights[pane.idx()] = content_h;
    app.layout.list_rects[pane.idx()] = list_rect;
    app.layout.grid_cols[pane.idx()] = 1;

    if let Some(target_row) = app.pane_mut(pane).tab_mut().scroll_to_row.take() {
        let top = target_row as f32 * row_h;
        let bot = top + row_h;
        let sy = app.pane(pane).tab().scroll_y;
        if top < sy {
            app.pane_mut(pane).tab_mut().scroll_y = top;
        } else if bot > sy + list_rect.height() {
            app.pane_mut(pane).tab_mut().scroll_y = (bot - list_rect.height()).max(0.0);
        }
    }

    let max_scroll = (content_h - list_rect.height()).max(0.0);
    let scroll_y = app.pane(pane).tab().scroll_y.clamp(0.0, max_scroll);
    app.pane_mut(pane).tab_mut().scroll_y = scroll_y;

    let first = (scroll_y / row_h).floor().max(0.0) as usize;
    let vis_count = ((list_rect.height() / row_h).ceil() as usize) + 2;
    let last = (first + vis_count).min(count);

    let rename_path = app
        .pane(pane)
        .tab()
        .inline_rename
        .as_ref()
        .map(|r| r.path.clone());
    let mut rename_rect_out: Option<Rect> = None;
    let active_drag = matches!(app.active_drag, ActiveDrag::ItemDrag(_));
    let mut icon_requests: Vec<(String, PathBuf, bool)> = Vec::new();

    d2d.push_clip(list_rect);

    for row in first..last {
        let entry_opt = app
            .pane(pane)
            .tab()
            .visible
            .get(row)
            .and_then(|&i| app.pane(pane).tab().entries.get(i))
            .cloned();
        let Some(entry) = entry_opt else {
            continue;
        };
        let ry = list_rect.t + row as f32 * row_h - scroll_y;
        let rr = Rect::from_min_size(
            list_rect.l + 4.0,
            ry,
            (list_rect.width() - 14.0).max(80.0),
            row_h - 1.0,
        );
        let inter = rr.intersect(list_rect);

        let selected = app.pane(pane).tab().selected.contains(&entry.path);
        let focused = app.pane(pane).tab().focused_row == Some(row);
        let hov = app.is_hovered(inter);
        let drop_hi = active_drag && entry.is_dir() && hov;

        if selected || drop_hi {
            d2d.fill_rounded_rect(rr, 4.0, p.bg_row_selected);
            d2d.stroke_rounded_rect(
                rr,
                4.0,
                if drop_hi {
                    p.accent
                } else {
                    p.bg_row_selected_border
                },
                1.0,
            );
        } else if hov {
            d2d.fill_rounded_rect(rr, 4.0, p.bg_row_hover);
        } else if focused && app.active_pane == pane {
            d2d.stroke_rounded_rect(rr, 4.0, p.border, 1.0);
        }

        let icon_s = if compact { 16.0 } else { 18.0 };
        let ir = Rect::from_min_size(x_name + 2.0, rr.center().y - icon_s * 0.5, icon_s, icon_s);
        let dir_is_rem = app.pane(pane).tab().dir_is_removable_or_net;
        let mut drew_shell = false;
        if let Some(ckey) = shell_icon_cache_key(&entry, dir_is_rem) {
            if let Some(bmp) = app.shell_icons.get(&ckey, false).cloned() {
                let fit = fit_aspect_rect(ir, bmp.aspect());
                d2d.draw_bitmap(fit, &bmp, if entry.is_hidden { 0.55 } else { 1.0 });
                drew_shell = true;
            } else {
                icon_requests.push((ckey, entry.path.clone(), false));
            }
        }
        if !drew_shell {
            paint_entry_icon(d2d, ir, entry.category, p);
        } else if entry.category == FileCategory::Shortcut {
            paint_shortcut_badge(d2d, ir);
        }

        let name_l = ir.r + 8.0;
        let name_r = (if compact { rr.r - 8.0 } else { x_mod - 8.0 }).max(name_l + 40.0);
        if rename_path.as_deref() == Some(entry.path.as_path()) {
            rename_rect_out = Some(Rect::from_min_max(
                name_l - 2.0,
                rr.t + 2.0,
                name_r,
                rr.b - 2.0,
            ));
        } else {
            d2d.draw_text(
                Rect::from_min_max(name_l, rr.t, name_r, rr.b),
                &entry.safe_display_name(),
                TextStyle::Body,
                TextAlign::Left,
                if entry.is_hidden {
                    p.text_muted
                } else {
                    p.text_primary
                },
            );
        }

        if !compact {
            d2d.draw_text(
                Rect::from_min_size(x_mod, rr.t, (col_mod - 8.0).max(20.0), rr.height()),
                &entry.modified_label,
                TextStyle::Small,
                TextAlign::Left,
                p.text_secondary,
            );
            d2d.draw_text(
                Rect::from_min_size(x_kind, rr.t, (col_kind - 8.0).max(20.0), rr.height()),
                entry.kind_label(),
                TextStyle::Small,
                TextAlign::Left,
                p.text_secondary,
            );
            let sz_text = if entry.is_dir() {
                app.pane(pane)
                    .tab()
                    .folder_sizes
                    .get(&entry.path)
                    .map(|&b| format_size(b))
                    .unwrap_or_default()
            } else {
                entry.size.map(format_size).unwrap_or_default()
            };
            d2d.draw_text(
                Rect::from_min_size(x_size, rr.t, (col_size - 10.0).max(20.0), rr.height()),
                &sz_text,
                TextStyle::Small,
                TextAlign::Right,
                p.text_secondary,
            );
        }

        app.layout.row_hit_rects[pane.idx()].push((row, rr));
        app.push_hit(inter, HitTarget::EntryRow(pane, row), None);
    }

    d2d.pop_clip();

    for (k, path, large) in icon_requests {
        app.request_shell_icon(k, path, large);
    }
    draw_scrollbar(
        app,
        d2d,
        list_rect,
        content_h,
        scroll_y,
        ScrollTarget::Pane(pane),
        p,
    );
    rename_rect_out
}

#[allow(clippy::too_many_arguments)]
fn render_icon_grid_view(
    app: &mut RDirApp,
    d2d: &mut D2dRenderer,
    pane: PaneId,
    rect: Rect,
    _dir: &Path,
    tile_w: f32,
    tile_h: f32,
    icon_s: f32,
    p: &Palette,
) -> Option<Rect> {
    let pad = 12.0;
    let gap = 8.0;
    let usable_w = (rect.width() - pad * 2.0 - 8.0).max(tile_w);
    let cols = ((usable_w + gap) / (tile_w + gap)).floor().max(1.0) as usize;
    let count = app.pane(pane).tab().visible.len();
    let grid_rows = count.div_ceil(cols);
    let row_pitch = tile_h + gap;
    let content_h = pad * 2.0 + grid_rows as f32 * row_pitch;

    app.layout.list_content_heights[pane.idx()] = content_h;
    app.layout.list_rects[pane.idx()] = rect;
    app.layout.grid_cols[pane.idx()] = cols;

    if let Some(target_row) = app.pane_mut(pane).tab_mut().scroll_to_row.take() {
        let gr = target_row / cols;
        let top = pad + gr as f32 * row_pitch;
        let bot = top + tile_h;
        let sy = app.pane(pane).tab().scroll_y;
        if top < sy {
            app.pane_mut(pane).tab_mut().scroll_y = top;
        } else if bot > sy + rect.height() {
            app.pane_mut(pane).tab_mut().scroll_y = (bot - rect.height()).max(0.0);
        }
    }

    let max_scroll = (content_h - rect.height()).max(0.0);
    let scroll_y = app.pane(pane).tab().scroll_y.clamp(0.0, max_scroll);
    app.pane_mut(pane).tab_mut().scroll_y = scroll_y;

    let first_gr = ((scroll_y - pad) / row_pitch).floor().max(0.0) as usize;
    let vis_gr = ((rect.height() / row_pitch).ceil() as usize) + 2;
    let last_gr = (first_gr + vis_gr).min(grid_rows);

    let rename_path = app
        .pane(pane)
        .tab()
        .inline_rename
        .as_ref()
        .map(|r| r.path.clone());
    let mut rename_rect_out: Option<Rect> = None;
    let active_drag = matches!(app.active_drag, ActiveDrag::ItemDrag(_));
    let mut thumb_requests: Vec<PathBuf> = Vec::new();
    let mut icon_requests: Vec<(String, PathBuf, bool)> = Vec::new();

    d2d.push_clip(rect);

    for gr in first_gr..last_gr {
        for col in 0..cols {
            let row = gr * cols + col;
            if row >= count {
                break;
            }
            let entry_opt = app
                .pane(pane)
                .tab()
                .visible
                .get(row)
                .and_then(|&i| app.pane(pane).tab().entries.get(i))
                .cloned();
            let Some(entry) = entry_opt else {
                continue;
            };
            let tx = rect.l + pad + col as f32 * (tile_w + gap);
            let ty = rect.t + pad + gr as f32 * row_pitch - scroll_y;
            let tr = Rect::from_min_size(tx, ty, tile_w, tile_h);
            let inter = tr.intersect(rect);

            let selected = app.pane(pane).tab().selected.contains(&entry.path);
            let focused = app.pane(pane).tab().focused_row == Some(row);
            let hov = app.is_hovered(inter);
            let drop_hi = active_drag && entry.is_dir() && hov;

            if selected || drop_hi {
                d2d.fill_rounded_rect(tr, 6.0, p.bg_row_selected);
                d2d.stroke_rounded_rect(
                    tr,
                    6.0,
                    if drop_hi {
                        p.accent
                    } else {
                        p.bg_row_selected_border
                    },
                    1.0,
                );
            } else if hov {
                d2d.fill_rounded_rect(tr, 6.0, p.bg_row_hover);
            } else if focused && app.active_pane == pane {
                d2d.stroke_rounded_rect(tr, 6.0, p.border, 1.0);
            }

            let ir = Rect::from_min_size(tr.center().x - icon_s * 0.5, tr.t + 10.0, icon_s, icon_s);
            let mut drew_visual = false;

            if !entry.is_dir() && is_thumbnail_ext(&entry.ext) {
                if let Some(bmp) = app.thumbnails.get(&entry.path).cloned() {
                    let fit = fit_aspect_rect(ir, bmp.aspect());
                    d2d.draw_bitmap(fit, &bmp, if entry.is_hidden { 0.55 } else { 1.0 });
                    if entry.category == FileCategory::Video {
                        paint_video_play_badge(d2d, fit);
                    }
                    drew_visual = true;
                } else if !app.thumbnails.failed.contains(&entry.path)
                    && (is_fast_image_thumb_ext(&entry.ext) || is_shell_thumbnail_ext(&entry.ext))
                {
                    thumb_requests.push(entry.path.clone());
                }
            }

            if !drew_visual {
                let dir_is_rem = app.pane(pane).tab().dir_is_removable_or_net;
                if let Some(ckey) = shell_icon_cache_key(&entry, dir_is_rem) {
                    if let Some(bmp) = app.shell_icons.get(&ckey, true).cloned() {
                        let fit = fit_aspect_rect(ir, bmp.aspect());
                        d2d.draw_bitmap(fit, &bmp, if entry.is_hidden { 0.55 } else { 1.0 });
                        if entry.category == FileCategory::Shortcut {
                            paint_shortcut_badge(d2d, fit);
                        }
                        drew_visual = true;
                    } else {
                        icon_requests.push((ckey, entry.path.clone(), true));
                    }
                }
            }

            if !drew_visual {
                paint_entry_icon(d2d, ir, entry.category, p);
            }

            let label_r = Rect::from_min_max(tr.l + 4.0, ir.b + 5.0, tr.r - 4.0, tr.b - 4.0);
            if rename_path.as_deref() == Some(entry.path.as_path()) {
                rename_rect_out = Some(Rect::from_min_size(
                    label_r.l,
                    label_r.t,
                    label_r.width(),
                    24.0,
                ));
            } else {
                d2d.draw_text_wrapped(
                    label_r,
                    &entry.safe_display_name(),
                    TextStyle::Small,
                    TextAlign::Center,
                    if entry.is_hidden {
                        p.text_muted
                    } else {
                        p.text_primary
                    },
                );
            }

            app.layout.row_hit_rects[pane.idx()].push((row, tr));
            app.push_hit(inter, HitTarget::EntryRow(pane, row), None);
        }
    }

    d2d.pop_clip();

    for path in thumb_requests {
        app.request_thumbnail(path, 160);
    }
    for (k, path, large) in icon_requests {
        app.request_shell_icon(k, path, large);
    }
    draw_scrollbar(
        app,
        d2d,
        rect,
        content_h,
        scroll_y,
        ScrollTarget::Pane(pane),
        p,
    );
    rename_rect_out
}

fn fit_aspect_rect(bounds: Rect, aspect: f32) -> Rect {
    let bw = bounds.width();
    let bh = bounds.height();
    let a = if aspect.is_finite() && aspect > 0.05 {
        aspect
    } else {
        1.0
    };
    let (w, h) = if bw / bh > a {
        (bh * a, bh)
    } else {
        (bw, bw / a)
    };
    Rect::from_center_size(bounds.center(), w, h)
}

fn render_inline_search_view(
    app: &mut RDirApp,
    d2d: &mut D2dRenderer,
    pane: PaneId,
    rect: Rect,
    p: &Palette,
) -> Option<Rect> {
    let header_h = 34.0;
    let hr = Rect::from_min_size(rect.l, rect.t, rect.width(), header_h);
    d2d.fill_rect(hr, p.bg_sidebar);
    d2d.line(
        Pt::new(hr.l, hr.b - 0.5),
        Pt::new(hr.r, hr.b - 0.5),
        p.border_subtle,
        1.0,
    );

    let (searching, scope, total, folders) = {
        let t = app.pane(pane).tab();
        let tot = t.search_hits.len();
        let fld = t.search_hits.iter().filter(|h| h.entry.is_dir()).count();
        (t.search_searching, t.search_scope_label.clone(), tot, fld)
    };
    let safe_scope = rdir_core::sanitize_display_name(&scope);
    let status = if searching {
        format!("Searching in {safe_scope}... ({total} found)")
    } else {
        let files = total.saturating_sub(folders);
        let cap_note = if total >= 2_000 {
            " — capped at 2,000 results"
        } else {
            ""
        };
        format!(
            "{total} result(s) in {safe_scope} ({folders} folder(s), {files} file(s)){cap_note}"
        )
    };
    d2d.draw_text(
        Rect::from_min_max(hr.l + 12.0, hr.t, hr.r - 120.0, hr.b),
        &status,
        TextStyle::Small,
        TextAlign::Left,
        p.text_secondary,
    );

    let clear_r = Rect::from_min_size(hr.r - 58.0, hr.center().y - 11.0, 48.0, 22.0);
    if app.is_hovered(clear_r) {
        d2d.fill_rounded_rect(clear_r, 4.0, p.bg_pill_hover);
    }
    d2d.draw_text(
        clear_r,
        "Clear",
        TextStyle::Small,
        TextAlign::Center,
        p.text_primary,
    );
    app.push_hit(clear_r, HitTarget::SearchClear(pane), None);

    if searching {
        let stop_r = Rect::from_min_size(clear_r.l - 50.0, hr.center().y - 11.0, 44.0, 22.0);
        if app.is_hovered(stop_r) {
            d2d.fill_rounded_rect(stop_r, 4.0, p.bg_pill_hover);
        }
        d2d.draw_text(
            stop_r,
            "Stop",
            TextStyle::Small,
            TextAlign::Center,
            p.accent,
        );
        app.push_hit(stop_r, HitTarget::SearchStop(pane), None);
    }

    let list_rect = Rect::from_min_max(rect.l, hr.b, rect.r, rect.b);
    let row_h = 44.0;
    let content_h = total as f32 * row_h + 12.0;
    app.layout.list_content_heights[pane.idx()] = content_h;
    app.layout.list_rects[pane.idx()] = list_rect;
    app.layout.grid_cols[pane.idx()] = 1;

    if let Some(target_row) = app.pane_mut(pane).tab_mut().scroll_to_row.take() {
        let top = target_row as f32 * row_h;
        let bot = top + row_h;
        let sy = app.pane(pane).tab().scroll_y;
        if top < sy {
            app.pane_mut(pane).tab_mut().scroll_y = top;
        } else if bot > sy + list_rect.height() {
            app.pane_mut(pane).tab_mut().scroll_y = (bot - list_rect.height()).max(0.0);
        }
    }

    if total == 0 && !searching {
        d2d.draw_text(
            Rect::from_min_size(list_rect.l, list_rect.t + 40.0, list_rect.width(), 24.0),
            "No matching items found.",
            TextStyle::Body,
            TextAlign::Center,
            p.text_muted,
        );
        return None;
    }

    let max_scroll = (content_h - list_rect.height()).max(0.0);
    let scroll_y = app.pane(pane).tab().scroll_y.clamp(0.0, max_scroll);
    app.pane_mut(pane).tab_mut().scroll_y = scroll_y;

    let first = (scroll_y / row_h).floor().max(0.0) as usize;
    let vis = ((list_rect.height() / row_h).ceil() as usize) + 2;
    let last = (first + vis).min(total);
    let rename_path = app
        .pane(pane)
        .tab()
        .inline_rename
        .as_ref()
        .map(|r| r.path.clone());
    let mut rename_rect_out: Option<Rect> = None;
    let mut icon_requests = Vec::new();

    d2d.push_clip(list_rect);
    for row in first..last {
        let Some(hit) = app.pane(pane).tab().search_hits.get(row).cloned() else {
            continue;
        };
        let entry = &hit.entry;
        let ry = list_rect.t + row as f32 * row_h - scroll_y;
        let rr = Rect::from_min_size(
            list_rect.l + 6.0,
            ry + 2.0,
            (list_rect.width() - 18.0).max(100.0),
            row_h - 4.0,
        );
        let inter = rr.intersect(list_rect);
        let selected = app.pane(pane).tab().selected.contains(&entry.path);
        let focused = app.pane(pane).tab().focused_row == Some(row);
        let hov = app.is_hovered(inter);
        let drop_hi = matches!(app.active_drag, ActiveDrag::ItemDrag(_)) && entry.is_dir() && hov;
        if selected || drop_hi {
            d2d.fill_rounded_rect(rr, 4.0, p.bg_row_selected);
            d2d.stroke_rounded_rect(
                rr,
                4.0,
                if drop_hi {
                    p.accent
                } else {
                    p.bg_row_selected_border
                },
                1.0,
            );
        } else if hov {
            d2d.fill_rounded_rect(rr, 4.0, p.bg_row_hover);
        } else if focused && app.active_pane == pane {
            d2d.stroke_rounded_rect(rr, 4.0, p.border, 1.0);
        }

        let ir = Rect::from_min_size(rr.l + 10.0, rr.center().y - 11.0, 22.0, 22.0);
        let mut drew_shell = false;
        let hit_is_net = rdir_core::is_network_drive_path(&entry.path);
        if let Some(ckey) = shell_icon_cache_key(entry, hit_is_net) {
            if let Some(bmp) = app.shell_icons.get(&ckey, false).cloned() {
                let fit = fit_aspect_rect(ir, bmp.aspect());
                d2d.draw_bitmap(fit, &bmp, if entry.is_hidden { 0.55 } else { 1.0 });
                drew_shell = true;
            } else {
                icon_requests.push((ckey, entry.path.clone(), false));
            }
        }
        if !drew_shell {
            paint_entry_icon(d2d, ir, entry.category, p);
        } else if entry.category == FileCategory::Shortcut {
            paint_shortcut_badge(d2d, ir);
        }

        let badge = match hit.match_kind {
            SearchMatchKind::Name => "Name",
            SearchMatchKind::Metadata => "Meta",
            SearchMatchKind::Content => "Content",
        };
        let sz = entry.size.map(format_size).unwrap_or_default();
        let meta_r = Rect::from_min_max(
            (rr.r - 120.0).max(ir.r + 120.0),
            rr.t + 4.0,
            rr.r - 10.0,
            rr.center().y + 1.0,
        );
        d2d.draw_text(
            meta_r,
            &format!("{badge}  •  {sz}"),
            TextStyle::Tiny,
            TextAlign::Right,
            p.text_muted,
        );

        let name_r =
            Rect::from_min_max(ir.r + 10.0, rr.t + 4.0, meta_r.l - 8.0, rr.center().y + 1.0);
        if rename_path.as_deref() == Some(entry.path.as_path()) {
            rename_rect_out = Some(Rect::from_min_max(
                name_r.l - 2.0,
                rr.t + 2.0,
                name_r.r,
                rr.center().y + 4.0,
            ));
        } else {
            d2d.draw_text(
                name_r,
                &entry.safe_display_name(),
                TextStyle::BodyBold,
                TextAlign::Left,
                p.text_primary,
            );
        }

        let path_r = Rect::from_min_max(ir.r + 10.0, rr.center().y, rr.r - 10.0, rr.b - 4.0);
        d2d.draw_text(
            path_r,
            &rdir_core::sanitize_display_name(&hit.parent_display),
            TextStyle::Tiny,
            TextAlign::Left,
            p.text_muted,
        );

        app.layout.row_hit_rects[pane.idx()].push((row, rr));
        app.push_hit(inter, HitTarget::EntryRow(pane, row), None);
    }
    d2d.pop_clip();

    for (k, path, large) in icon_requests {
        app.request_shell_icon(k, path, large);
    }
    draw_scrollbar(
        app,
        d2d,
        list_rect,
        content_h,
        scroll_y,
        ScrollTarget::Pane(pane),
        p,
    );
    rename_rect_out
}

pub fn render_preview_pane(app: &mut RDirApp, d2d: &mut D2dRenderer, rect: Rect, p: &Palette) {
    app.layout.preview_rect = rect;
    d2d.push_clip(rect);
    d2d.fill_rect(rect, p.bg_sidebar);
    d2d.line(
        Pt::new(rect.l + 0.5, rect.t),
        Pt::new(rect.l + 0.5, rect.b),
        p.border_subtle,
        1.0,
    );

    let pad = 12.0;
    let hr = Rect::from_min_size(
        rect.l + pad,
        rect.t + 10.0,
        (rect.width() - pad * 2.0).max(40.0),
        24.0,
    );
    d2d.draw_text(
        hr,
        "Preview",
        TextStyle::Heading,
        TextAlign::Left,
        p.text_primary,
    );
    let close_r = Rect::from_center_size(Pt::new(hr.r - 11.0, hr.center().y), 22.0, 22.0);
    if app.is_hovered(close_r) {
        d2d.fill_rounded_rect(close_r, 4.0, p.bg_pill_hover);
    }
    paint_ui_icon(d2d, close_r.shrink(5.0), UiIcon::Close, p.text_secondary);
    app.push_hit(
        close_r,
        HitTarget::CmdPreview,
        Some("Close Preview (Alt+P)"),
    );
    d2d.line(
        Pt::new(rect.l + pad, hr.b + 6.0),
        Pt::new(rect.r - pad, hr.b + 6.0),
        p.border_subtle,
        1.0,
    );

    let body = Rect::from_min_max(rect.l + pad, hr.b + 14.0, rect.r - pad, rect.b - pad);
    let Some(entry) = app
        .pane(app.active_pane)
        .tab()
        .primary_selected_entry()
        .cloned()
    else {
        d2d.draw_text(
            Rect::from_min_size(body.l, body.t + 28.0, body.width(), 24.0),
            "Select a file to preview.",
            TextStyle::Body,
            TextAlign::Center,
            p.text_muted,
        );
        d2d.pop_clip();
        return;
    };

    let mut y = body.t;
    d2d.draw_text(
        Rect::from_min_size(body.l, y, body.width(), 20.0),
        &entry.safe_display_name(),
        TextStyle::Heading,
        TextAlign::Left,
        p.text_primary,
    );
    y += 22.0;
    d2d.draw_text(
        Rect::from_min_size(body.l, y, body.width(), 16.0),
        &format!("{}  •  {}", entry.kind_label(), entry.modified_label),
        TextStyle::Small,
        TextAlign::Left,
        p.text_secondary,
    );
    y += 26.0;

    if app.preview.loading {
        d2d.draw_text(
            Rect::from_min_size(body.l, y, body.width(), 20.0),
            "Loading preview...",
            TextStyle::Body,
            TextAlign::Left,
            p.text_muted,
        );
        d2d.pop_clip();
        return;
    }

    // Borrow preview metadata without cloning 64 KB text or 1 MiB image buffers every frame.
    let preview_kind = match &app.preview.data {
        PreviewData::None => 0,
        PreviewData::Directory => 1,
        PreviewData::Image { .. } => 2,
        PreviewData::Text { .. } => 3,
        PreviewData::Binary { .. } => 4,
        PreviewData::Error(_) => 5,
    };

    match preview_kind {
        1 => {
            let icon_rect = Rect::from_min_size(body.l, y, 56.0, 56.0);
            let dir_is_net = rdir_core::is_network_drive_path(&entry.path);
            let mut drew_shell = false;
            if let Some(ckey) = shell_icon_cache_key(&entry, dir_is_net) {
                if let Some(bmp) = app.shell_icons.get(&ckey, true).cloned() {
                    let fit = fit_aspect_rect(icon_rect, bmp.aspect());
                    d2d.draw_bitmap(fit, &bmp, if entry.is_hidden { 0.55 } else { 1.0 });
                    drew_shell = true;
                } else {
                    app.request_shell_icon(ckey, entry.path.clone(), true);
                }
            }
            if !drew_shell {
                paint_entry_icon(d2d, icon_rect, FileCategory::Folder, p);
            }
            y += 66.0;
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
                d2d.draw_text(
                    Rect::from_min_size(body.l, y, body.width(), 20.0),
                    &format!("Total size: {}", format_size(sz)),
                    TextStyle::Body,
                    TextAlign::Left,
                    p.text_primary,
                );
            } else if calc {
                d2d.draw_text(
                    Rect::from_min_size(body.l, y, body.width(), 20.0),
                    "Calculating folder size...",
                    TextStyle::Body,
                    TextAlign::Left,
                    p.text_muted,
                );
            } else {
                let br = Rect::from_min_size(body.l, y, 162.0, 28.0);
                draw_button(app, d2d, br, "Calculate folder size", false, p);
                app.push_hit(
                    br,
                    HitTarget::CalcFolderSize(app.active_pane, entry.path),
                    None,
                );
            }
        }
        2 => {
            if let PreviewData::Image {
                src_width,
                src_height,
                total_size,
                ..
            } = app.preview.data
            {
                let meta = if src_width > 0 && src_height > 0 {
                    format!("{src_width} × {src_height}  •  {}", format_size(total_size))
                } else {
                    format_size(total_size)
                };
                d2d.draw_text(
                    Rect::from_min_size(body.l, y, body.width(), 16.0),
                    &meta,
                    TextStyle::Small,
                    TextAlign::Left,
                    p.text_secondary,
                );
                y += 24.0;
                let img_bounds = Rect::from_min_max(body.l, y, body.r, body.b);
                if img_bounds.height() > 24.0 {
                    let bmp_opt: Option<D2dBitmap> =
                        app.preview.bitmap.as_ref().and_then(|(bp, b)| {
                            if bp == &entry.path {
                                Some(b.clone())
                            } else {
                                None
                            }
                        });
                    if let Some(bmp) = bmp_opt {
                        let fit = fit_aspect_rect(img_bounds, bmp.aspect());
                        d2d.draw_bitmap(fit, &bmp, 1.0);
                    }
                }
            }
        }
        3 => {
            let (meta, wrap_w, box_r, inner, cached_th) = {
                let PreviewData::Text {
                    ref content,
                    truncated,
                    total_size,
                } = app.preview.data
                else {
                    d2d.pop_clip();
                    return;
                };
                let meta = if truncated {
                    format!("{} (first 64 KB)", format_size(total_size))
                } else {
                    format_size(total_size)
                };
                let box_r = Rect::from_min_max(body.l, y + 22.0, body.r, body.b);
                let inner = box_r.shrink(8.0);
                let wrap_w = (inner.width() - 6.0).max(40.0);
                let th = match app.preview.text_measure_cache {
                    Some((cw, ch)) if (cw - wrap_w).abs() < 0.5 => ch,
                    _ => {
                        let (_, h) = d2d.measure_text(content, TextStyle::Mono, wrap_w);
                        h
                    }
                };
                (meta, wrap_w, box_r, inner, th)
            };
            app.preview.text_measure_cache = Some((wrap_w, cached_th));
            d2d.draw_text(
                Rect::from_min_size(body.l, y, body.width(), 16.0),
                &meta,
                TextStyle::Small,
                TextAlign::Left,
                p.text_muted,
            );
            if box_r.height() > 16.0 {
                d2d.fill_rounded_rect(box_r, 4.0, p.bg_content);
                d2d.stroke_rounded_rect(box_r, 4.0, p.border_subtle, 1.0);
                app.layout.preview_content_h = cached_th + 16.0;
                let max_s = (app.layout.preview_content_h - box_r.height()).max(0.0);
                app.preview_scroll_y = app.preview_scroll_y.clamp(0.0, max_s);
                let scroll_y = app.preview_scroll_y;
                if let PreviewData::Text { ref content, .. } = app.preview.data {
                    d2d.push_clip(inner);
                    d2d.draw_text_wrapped(
                        Rect::from_min_size(inner.l, inner.t - scroll_y, wrap_w, cached_th + 20.0),
                        content,
                        TextStyle::Mono,
                        TextAlign::Left,
                        p.text_primary,
                    );
                    d2d.pop_clip();
                }
                draw_scrollbar(
                    app,
                    d2d,
                    box_r,
                    app.layout.preview_content_h,
                    scroll_y,
                    ScrollTarget::Preview,
                    p,
                );
            }
        }
        4 => {
            let (total_size, ext) = match &app.preview.data {
                PreviewData::Binary { total_size, ext } => (*total_size, ext.clone()),
                _ => {
                    d2d.pop_clip();
                    return;
                }
            };
            let mut req_thumb = false;
            let mut req_icon: Option<(String, PathBuf)> = None;
            let mut drew_visual = false;
            if rdir_core::is_thumbnail_ext(&entry.ext) {
                if let Some(bmp) = app.thumbnails.get(&entry.path).cloned() {
                    let bounds = Rect::from_min_size(body.l, y, body.width().min(180.0), 120.0);
                    let fit = fit_aspect_rect(bounds, bmp.aspect());
                    d2d.draw_bitmap(fit, &bmp, if entry.is_hidden { 0.55 } else { 1.0 });
                    if entry.category == FileCategory::Video {
                        paint_video_play_badge(d2d, fit);
                    }
                    y += fit.height() + 12.0;
                    drew_visual = true;
                } else if !app.thumbnails.failed.contains(&entry.path) {
                    req_thumb = true;
                }
            }
            if !drew_visual {
                let icon_rect = Rect::from_min_size(body.l, y, 64.0, 64.0);
                let dir_is_net = rdir_core::is_network_drive_path(&entry.path);
                let mut drew_shell = false;
                if let Some(ckey) = shell_icon_cache_key(&entry, dir_is_net) {
                    if let Some(bmp) = app.shell_icons.get(&ckey, true).cloned() {
                        let fit = fit_aspect_rect(icon_rect, bmp.aspect());
                        d2d.draw_bitmap(fit, &bmp, if entry.is_hidden { 0.55 } else { 1.0 });
                        if entry.category == FileCategory::Shortcut {
                            paint_shortcut_badge(d2d, fit);
                        }
                        drew_shell = true;
                    } else {
                        req_icon = Some((ckey, entry.path.clone()));
                    }
                }
                if !drew_shell {
                    paint_entry_icon(d2d, icon_rect, entry.category, p);
                }
                y += 74.0;
            }
            if req_thumb {
                app.request_thumbnail(entry.path.clone(), 180);
            }
            if let Some((ckey, path)) = req_icon {
                app.request_shell_icon(ckey, path, true);
            }
            let lbl = format!(
                "Binary file ({})  •  {}",
                if ext.is_empty() { "unknown" } else { &ext },
                format_size(total_size)
            );
            d2d.draw_text_wrapped(
                Rect::from_min_size(body.l, y, body.width(), 40.0),
                &lbl,
                TextStyle::Body,
                TextAlign::Left,
                p.text_secondary,
            );
        }
        5 => {
            if let PreviewData::Error(ref err) = app.preview.data {
                d2d.draw_text_wrapped(
                    Rect::from_min_size(body.l, y, body.width(), 80.0),
                    &format!("Preview error: {}", rdir_core::sanitize_display_name(err)),
                    TextStyle::Body,
                    TextAlign::Left,
                    p.danger,
                );
            }
        }
        _ => {}
    }
    d2d.pop_clip();
}

pub fn render_command_palette(
    app: &mut RDirApp,
    d2d: &mut D2dRenderer,
    win_w: f32,
    win_h: f32,
    p: &Palette,
) {
    if !app.command_palette_open {
        return;
    }
    let screen = Rect::from_min_size(0.0, 0.0, win_w, win_h);
    d2d.fill_rect(screen, Color::rgba(0, 0, 0, 96));
    app.push_hit(screen, HitTarget::PaletteClose, None);

    let pw = 470.0f32.min((win_w - 32.0).max(260.0));
    let ph = 340.0f32.min((win_h - 120.0).max(200.0));
    let pr = Rect::from_min_size((win_w - pw) * 0.5, 92.0, pw, ph);
    d2d.fill_rounded_rect(pr.expand(3.0), 10.0, Color::rgba(0, 0, 0, 56));
    d2d.fill_rounded_rect(pr, 8.0, p.bg_menu);
    d2d.stroke_rounded_rect(pr, 8.0, p.accent, 1.0);
    app.push_hit(pr, HitTarget::ModalBackdrop, None);

    let input_r = Rect::from_min_size(pr.l + 12.0, pr.t + 12.0, pr.width() - 24.0, 30.0);
    d2d.fill_rounded_rect(input_r, 4.0, p.bg_address_box);
    d2d.stroke_rounded_rect(input_r, 4.0, p.accent, 1.0);
    let focused = app.focused_input == TextInputId::CommandPalette;
    if focused {
        app.layout.focused_input_rect = Some(input_r);
    }
    paint_text_input(
        d2d,
        input_r,
        &mut app.palette_input,
        "Type a command...",
        focused,
        TextStyle::Body,
        p,
    );
    app.push_hit(
        input_r,
        HitTarget::TextInput(TextInputId::CommandPalette, input_r),
        None,
    );

    let filtered = app.filtered_palette_actions();
    if !filtered.is_empty() && app.command_palette_selected >= filtered.len() {
        app.command_palette_selected = 0;
    }

    let list_r = Rect::from_min_max(pr.l + 12.0, input_r.b + 8.0, pr.r - 12.0, pr.b - 36.0);
    let item_h = 28.0;
    let content_h = filtered.len() as f32 * item_h;
    let max_s = (content_h - list_r.height()).max(0.0);
    app.palette_scroll_y = app.palette_scroll_y.clamp(0.0, max_s);

    d2d.push_clip(list_r);
    for (i, (id, label, shortcut)) in filtered.iter().enumerate() {
        let iy = list_r.t + i as f32 * item_h - app.palette_scroll_y;
        let ir = Rect::from_min_size(list_r.l, iy, list_r.width() - 8.0, item_h);
        if ir.b < list_r.t || ir.t > list_r.b {
            continue;
        }
        let is_sel = i == app.command_palette_selected;
        if is_sel {
            d2d.fill_rounded_rect(ir, 4.0, p.bg_row_selected);
        } else if app.is_hovered_overlay(ir.intersect(list_r)) {
            d2d.fill_rounded_rect(ir, 4.0, p.bg_row_hover);
        }
        d2d.draw_text(
            Rect::from_min_max(ir.l + 10.0, ir.t, ir.r - 86.0, ir.b),
            label,
            TextStyle::Body,
            TextAlign::Left,
            p.text_primary,
        );
        if !shortcut.is_empty() {
            d2d.draw_text(
                Rect::from_min_max(ir.r - 84.0, ir.t, ir.r - 10.0, ir.b),
                shortcut,
                TextStyle::Tiny,
                TextAlign::Right,
                p.text_muted,
            );
        }
        app.push_hit(ir.intersect(list_r), HitTarget::PaletteRun(id), None);
    }
    d2d.pop_clip();
    if max_s > 0.0 {
        let track = Rect::from_min_max(
            list_r.r - 6.0,
            list_r.t + 2.0,
            list_r.r - 2.0,
            list_r.b - 2.0,
        );
        let th = track.height();
        let thumb_h = ((list_r.height() / content_h) * th).clamp(24.0, th);
        let ratio = (app.palette_scroll_y / max_s).clamp(0.0, 1.0);
        let thumb_t = track.t + ratio * (th - thumb_h);
        d2d.fill_rounded_rect(
            Rect::from_min_size(track.l, thumb_t, track.width(), thumb_h),
            2.0,
            p.text_disabled.with_alpha(160),
        );
    }

    d2d.draw_text(
        Rect::from_min_size(pr.l + 14.0, pr.b - 28.0, pr.width() - 90.0, 20.0),
        "↑↓ Navigate  •  Enter Run  •  Esc Close",
        TextStyle::Tiny,
        TextAlign::Left,
        p.text_muted,
    );
    let close_r = Rect::from_min_size(pr.r - 68.0, pr.b - 30.0, 56.0, 24.0);
    draw_button(app, d2d, close_r, "Close", false, p);
    app.push_hit(close_r, HitTarget::PaletteClose, None);
}

pub fn render_dialogs(
    app: &mut RDirApp,
    d2d: &mut D2dRenderer,
    win_w: f32,
    win_h: f32,
    p: &Palette,
) {
    let Some(dialog) = app.dialog.clone() else {
        return;
    };
    let screen = Rect::from_min_size(0.0, 0.0, win_w, win_h);
    d2d.fill_rect(screen, Color::rgba(0, 0, 0, 128));
    app.push_hit(screen, HitTarget::ModalBackdrop, None);

    let (title, dw, dh): (&str, f32, f32) = match &dialog {
        DialogKind::NewFolder { .. } => ("New folder", 360.0, 140.0),
        DialogKind::NewFile { .. } => ("New file", 360.0, 140.0),
        DialogKind::ConfirmTrash { .. } => ("Delete File", 440.0, 260.0),
        DialogKind::ConfirmPermanentDelete { .. } => ("Delete Permanently", 440.0, 260.0),
        DialogKind::ConfirmCloseWithTasks => ("File Operation in Progress", 430.0, 160.0),
        DialogKind::OpErrorReport { .. } => ("Operation Completed With Errors", 490.0, 310.0),
        DialogKind::ConfirmUncNavigation { .. } => ("Open Network Location", 440.0, 190.0),
        DialogKind::ConfirmUncTransfer { .. } => ("Confirm Network Transfer", 460.0, 265.0),
        DialogKind::ConfirmUncArchive { is_extract, .. } => (
            if *is_extract {
                "Confirm Network Extraction"
            } else {
                "Confirm Network Archive"
            },
            460.0,
            210.0,
        ),
        DialogKind::ConfirmRemoteShortcut { .. } => ("Open Remote Shortcut?", 460.0, 200.0),
        DialogKind::ConfirmExtensionChange { .. } => ("Change File Extension?", 430.0, 160.0),
        DialogKind::ResolveConflict { .. } => ("Replace or Skip Files", 460.0, 240.0),
        DialogKind::Properties { entry, .. } => {
            let _ = entry;
            ("Properties", 450.0, 260.0)
        }
        DialogKind::About => ("About RDir", 440.0, 235.0),
    };

    let dr = Rect::from_center_size(
        Pt::new(win_w * 0.5, win_h * 0.5),
        dw.min(win_w - 32.0),
        dh.min(win_h - 32.0),
    );
    d2d.fill_rounded_rect(dr.expand(4.0), 10.0, Color::rgba(0, 0, 0, 70));
    d2d.fill_rounded_rect(dr, 8.0, p.bg_menu);
    d2d.stroke_rounded_rect(dr, 8.0, p.border, 1.0);
    d2d.push_clip(dr);

    let title_text = match &dialog {
        DialogKind::Properties { entry, .. } => format!(
            "{} Properties",
            truncate_str(&entry.safe_display_name(), 26)
        ),
        _ => title.to_string(),
    };
    d2d.draw_text(
        Rect::from_min_size(dr.l + 18.0, dr.t + 14.0, dr.width() - 36.0, 24.0),
        &title_text,
        TextStyle::Heading,
        TextAlign::Left,
        p.text_primary,
    );
    d2d.line(
        Pt::new(dr.l + 14.0, dr.t + 44.0),
        Pt::new(dr.r - 14.0, dr.t + 44.0),
        p.border_subtle,
        1.0,
    );

    let body = Rect::from_min_max(dr.l + 18.0, dr.t + 54.0, dr.r - 18.0, dr.b - 52.0);
    let btn_y = dr.b - 42.0;

    match dialog {
        DialogKind::NewFolder { parent, .. } | DialogKind::NewFile { parent, .. } => {
            let is_dir = matches!(app.dialog, Some(DialogKind::NewFolder { .. }));
            let ir = Rect::from_min_size(body.l, body.t + 6.0, body.width(), 30.0);
            d2d.fill_rounded_rect(ir, 4.0, p.bg_address_box);
            d2d.stroke_rounded_rect(ir, 4.0, p.accent, 1.0);
            let focused = app.focused_input == TextInputId::DialogInput;
            if focused {
                app.layout.focused_input_rect = Some(ir);
            }
            paint_text_input(
                d2d,
                ir,
                &mut app.dialog_input,
                "Name...",
                focused,
                TextStyle::Body,
                p,
            );
            app.push_hit(ir, HitTarget::TextInput(TextInputId::DialogInput, ir), None);

            let ok_r = Rect::from_min_size(dr.r - 178.0, btn_y, 76.0, 28.0);
            let cn_r = Rect::from_min_size(dr.r - 94.0, btn_y, 76.0, 28.0);
            draw_button(app, d2d, ok_r, "Create", true, p);
            draw_dialog_focus_ring(app, d2d, ok_r, 0, p);
            draw_button(app, d2d, cn_r, "Cancel", false, p);
            draw_dialog_focus_ring(app, d2d, cn_r, 1, p);
            app.push_hit(
                ok_r,
                HitTarget::DialogConfirmCreate { parent, is_dir },
                None,
            );
            app.push_hit(cn_r, HitTarget::DialogClose, None);
        }
        DialogKind::ConfirmTrash { paths } => {
            let has_sys = paths
                .iter()
                .any(|sp| rdir_core::is_protected_system_path(sp));
            let mut y = body.t;
            d2d.draw_text_wrapped(
                Rect::from_min_size(body.l, y, body.width(), 36.0),
                &format!(
                    "Are you sure you want to move {} item(s) to the Recycle Bin?",
                    paths.len()
                ),
                TextStyle::Body,
                TextAlign::Left,
                p.text_primary,
            );
            y += 30.0;
            if has_sys {
                d2d.draw_text(
                    Rect::from_min_size(body.l, y, body.width(), 18.0),
                    "Warning: Selection includes a protected Windows system folder!",
                    TextStyle::Small,
                    TextAlign::Left,
                    p.danger,
                );
                y += 22.0;
            }
            for sp in paths.iter().take(5) {
                let name = sp
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| sp.to_string_lossy().into_owned());
                d2d.draw_text(
                    Rect::from_min_size(body.l + 4.0, y, body.width() - 4.0, 17.0),
                    &format!("• {}", rdir_core::sanitize_display_name(&name)),
                    TextStyle::Small,
                    TextAlign::Left,
                    p.text_secondary,
                );
                y += 17.0;
            }
            if paths.len() > 5 {
                d2d.draw_text(
                    Rect::from_min_size(body.l + 4.0, y, body.width() - 4.0, 17.0),
                    &format!("... and {} more", paths.len() - 5),
                    TextStyle::Small,
                    TextAlign::Left,
                    p.text_muted,
                );
            }
            let ok_r = Rect::from_min_size(dr.r - 178.0, btn_y, 76.0, 28.0);
            let cn_r = Rect::from_min_size(dr.r - 94.0, btn_y, 76.0, 28.0);
            draw_button(app, d2d, ok_r, "Yes", true, p);
            draw_dialog_focus_ring(app, d2d, ok_r, 0, p);
            draw_button(app, d2d, cn_r, "No", false, p);
            draw_dialog_focus_ring(app, d2d, cn_r, 1, p);
            app.push_hit(ok_r, HitTarget::DialogConfirmTrash(paths), None);
            app.push_hit(cn_r, HitTarget::DialogClose, None);
        }
        DialogKind::ConfirmPermanentDelete { paths } => {
            let has_sys = paths
                .iter()
                .any(|sp| rdir_core::is_protected_system_path(sp));
            let mut y = body.t;
            d2d.draw_text_wrapped(
                Rect::from_min_size(body.l, y, body.width(), 36.0),
                &format!(
                    "Permanently delete {} item(s)? This cannot be undone!",
                    paths.len()
                ),
                TextStyle::Body,
                TextAlign::Left,
                p.danger,
            );
            y += 30.0;
            if has_sys {
                d2d.draw_text(
                    Rect::from_min_size(body.l, y, body.width(), 18.0),
                    "CRITICAL: Selection includes a protected Windows system folder!",
                    TextStyle::Small,
                    TextAlign::Left,
                    p.danger,
                );
                y += 22.0;
            }
            for sp in paths.iter().take(5) {
                let name = sp
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| sp.to_string_lossy().into_owned());
                d2d.draw_text(
                    Rect::from_min_size(body.l + 4.0, y, body.width() - 4.0, 17.0),
                    &format!("• {}", rdir_core::sanitize_display_name(&name)),
                    TextStyle::Small,
                    TextAlign::Left,
                    p.text_secondary,
                );
                y += 17.0;
            }
            if paths.len() > 5 {
                d2d.draw_text(
                    Rect::from_min_size(body.l + 4.0, y, body.width() - 4.0, 17.0),
                    &format!("... and {} more", paths.len() - 5),
                    TextStyle::Small,
                    TextAlign::Left,
                    p.text_muted,
                );
            }
            let ok_r = Rect::from_min_size(dr.r - 208.0, btn_y, 106.0, 28.0);
            let cn_r = Rect::from_min_size(dr.r - 94.0, btn_y, 76.0, 28.0);
            draw_danger_button(app, d2d, ok_r, "Delete forever", p);
            draw_dialog_focus_ring(app, d2d, ok_r, 0, p);
            draw_button(app, d2d, cn_r, "Cancel", false, p);
            draw_dialog_focus_ring(app, d2d, cn_r, 1, p);
            app.push_hit(ok_r, HitTarget::DialogConfirmPermDelete(paths), None);
            app.push_hit(cn_r, HitTarget::DialogClose, None);
        }
        DialogKind::ConfirmCloseWithTasks => {
            d2d.draw_text_wrapped(
                body,
                "One or more file operations are still running.\n\nClosing now will request cancellation and may leave partial files.",
                TextStyle::Body,
                TextAlign::Left,
                p.text_primary,
            );
            let keep_r = Rect::from_min_size(dr.r - 280.0, btn_y, 120.0, 28.0);
            let exit_r = Rect::from_min_size(dr.r - 152.0, btn_y, 134.0, 28.0);
            draw_button(app, d2d, keep_r, "Keep RDir open", false, p);
            draw_dialog_focus_ring(app, d2d, keep_r, 0, p);
            draw_danger_button(app, d2d, exit_r, "Cancel tasks & exit", p);
            draw_dialog_focus_ring(app, d2d, exit_r, 1, p);
            app.push_hit(keep_r, HitTarget::DialogClose, None);
            app.push_hit(exit_r, HitTarget::DialogConfirmForceClose, None);
        }
        DialogKind::OpErrorReport { label, errors } => {
            d2d.draw_text(
                Rect::from_min_size(body.l, body.t, body.width(), 20.0),
                &format!("{label}: {} error(s) occurred.", errors.len()),
                TextStyle::Body,
                TextAlign::Left,
                p.danger,
            );
            let list_r = Rect::from_min_max(body.l, body.t + 26.0, body.r, body.b);
            d2d.fill_rounded_rect(list_r, 4.0, p.bg_content);
            d2d.push_clip(list_r.shrink(6.0));
            let mut y = list_r.t + 6.0;
            for err in errors.iter().take(12) {
                d2d.draw_text(
                    Rect::from_min_size(list_r.l + 8.0, y, list_r.width() - 16.0, 18.0),
                    &format!("• {}", rdir_core::sanitize_display_name(err)),
                    TextStyle::Small,
                    TextAlign::Left,
                    p.text_secondary,
                );
                y += 18.0;
            }
            if errors.len() > 12 {
                d2d.draw_text(
                    Rect::from_min_size(list_r.l + 8.0, y, list_r.width() - 16.0, 18.0),
                    &format!("... and {} more", errors.len() - 12),
                    TextStyle::Small,
                    TextAlign::Left,
                    p.text_muted,
                );
            }
            d2d.pop_clip();
            let cn_r = Rect::from_min_size(dr.r - 94.0, btn_y, 76.0, 28.0);
            draw_button(app, d2d, cn_r, "Close", true, p);
            draw_dialog_focus_ring(app, d2d, cn_r, 0, p);
            app.push_hit(cn_r, HitTarget::DialogClose, None);
        }
        DialogKind::ConfirmUncNavigation {
            pane,
            path,
            new_tab,
        } => {
            d2d.draw_text_wrapped(
                Rect::from_min_size(body.l, body.t, body.width(), 36.0),
                "Connecting to a remote network path will authenticate with the server:",
                TextStyle::Body,
                TextAlign::Left,
                p.text_primary,
            );
            d2d.draw_text(
                Rect::from_min_size(body.l, body.t + 40.0, body.width(), 20.0),
                &rdir_core::sanitize_display_name(&path.to_string_lossy()),
                TextStyle::Mono,
                TextAlign::Left,
                p.accent,
            );
            d2d.draw_text(
                Rect::from_min_size(body.l, body.t + 64.0, body.width(), 18.0),
                "Only continue if you trust this server.",
                TextStyle::Small,
                TextAlign::Left,
                p.text_muted,
            );
            let ok_r = Rect::from_min_size(dr.r - 178.0, btn_y, 76.0, 28.0);
            let cn_r = Rect::from_min_size(dr.r - 94.0, btn_y, 76.0, 28.0);
            draw_button(app, d2d, ok_r, "Open", true, p);
            draw_dialog_focus_ring(app, d2d, ok_r, 0, p);
            draw_button(app, d2d, cn_r, "Cancel", false, p);
            draw_dialog_focus_ring(app, d2d, cn_r, 1, p);
            app.push_hit(
                ok_r,
                HitTarget::DialogConfirmUncNav {
                    pane,
                    path,
                    new_tab,
                },
                None,
            );
            app.push_hit(cn_r, HitTarget::DialogClose, None);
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
            d2d.draw_text_wrapped(
                Rect::from_min_size(body.l, body.t, body.width(), 34.0),
                &format!("{verb} {} item(s) involving a remote network path will authenticate with the server:", sources.len()),
                TextStyle::Body,
                TextAlign::Left,
                p.text_primary,
            );
            let mut y = body.t + 40.0;
            let mut prioritized: Vec<&std::path::PathBuf> = sources
                .iter()
                .filter(|s| rdir_core::is_unc_path(s))
                .collect();
            for s in &sources {
                if !rdir_core::is_unc_path(s) {
                    prioritized.push(s);
                }
            }
            for sp in prioritized.iter().take(3) {
                d2d.draw_text(
                    Rect::from_min_size(body.l, y, body.width(), 16.0),
                    &format!(
                        "• {}",
                        truncate_str(&rdir_core::sanitize_display_name(&sp.to_string_lossy()), 52)
                    ),
                    TextStyle::Mono,
                    TextAlign::Left,
                    p.text_secondary,
                );
                y += 17.0;
            }
            if sources.len() > 3 {
                d2d.draw_text(
                    Rect::from_min_size(body.l, y, body.width(), 16.0),
                    &format!("... and {} more", sources.len() - 3),
                    TextStyle::Small,
                    TextAlign::Left,
                    p.text_muted,
                );
                y += 17.0;
            }
            d2d.draw_text(
                Rect::from_min_size(body.l, y + 6.0, body.width(), 16.0),
                &format!(
                    "Destination: {}",
                    truncate_str(
                        &rdir_core::sanitize_display_name(&dest_dir.to_string_lossy()),
                        44
                    )
                ),
                TextStyle::Mono,
                TextAlign::Left,
                p.accent,
            );
            let ok_r = Rect::from_min_size(dr.r - 186.0, btn_y, 84.0, 28.0);
            let cn_r = Rect::from_min_size(dr.r - 94.0, btn_y, 76.0, 28.0);
            draw_button(app, d2d, ok_r, "Continue", true, p);
            draw_dialog_focus_ring(app, d2d, ok_r, 0, p);
            draw_button(app, d2d, cn_r, "Cancel", false, p);
            draw_dialog_focus_ring(app, d2d, cn_r, 1, p);
            app.push_hit(
                ok_r,
                HitTarget::DialogConfirmUncTransfer {
                    op,
                    sources,
                    dest_dir,
                    from_os_cut,
                },
                None,
            );
            app.push_hit(cn_r, HitTarget::DialogClose, None);
        }
        DialogKind::ConfirmUncArchive {
            is_extract,
            sources,
            dest_dir,
        } => {
            let msg = if is_extract {
                "Extracting an archive involving a remote network path will authenticate with the server:"
            } else {
                "Compressing items involving a remote network path will authenticate with the server:"
            };
            d2d.draw_text_wrapped(
                Rect::from_min_size(body.l, body.t, body.width(), 34.0),
                msg,
                TextStyle::Body,
                TextAlign::Left,
                p.text_primary,
            );
            let mut ay = body.t + 38.0;
            for sp in sources.iter().filter(|s| rdir_core::is_unc_path(s)).take(2) {
                d2d.draw_text(
                    Rect::from_min_size(body.l, ay, body.width(), 16.0),
                    &format!(
                        "• {}",
                        truncate_str(&rdir_core::sanitize_display_name(&sp.to_string_lossy()), 52)
                    ),
                    TextStyle::Mono,
                    TextAlign::Left,
                    p.text_secondary,
                );
                ay += 17.0;
            }
            d2d.draw_text(
                Rect::from_min_size(body.l, ay, body.width(), 18.0),
                &format!(
                    "Destination: {}",
                    truncate_str(
                        &rdir_core::sanitize_display_name(&dest_dir.to_string_lossy()),
                        42
                    )
                ),
                TextStyle::Mono,
                TextAlign::Left,
                p.accent,
            );
            d2d.draw_text(
                Rect::from_min_size(body.l, ay + 20.0, body.width(), 18.0),
                "Only continue if you trust this server.",
                TextStyle::Small,
                TextAlign::Left,
                p.text_muted,
            );
            let ok_r = Rect::from_min_size(dr.r - 186.0, btn_y, 84.0, 28.0);
            let cn_r = Rect::from_min_size(dr.r - 94.0, btn_y, 76.0, 28.0);
            draw_button(app, d2d, ok_r, "Continue", true, p);
            draw_dialog_focus_ring(app, d2d, ok_r, 0, p);
            draw_button(app, d2d, cn_r, "Cancel", false, p);
            draw_dialog_focus_ring(app, d2d, cn_r, 1, p);
            app.push_hit(
                ok_r,
                HitTarget::DialogConfirmUncArchive {
                    is_extract,
                    sources,
                    dest_dir,
                },
                None,
            );
            app.push_hit(cn_r, HitTarget::DialogClose, None);
        }
        DialogKind::ConfirmRemoteShortcut { path } => {
            d2d.draw_text_wrapped(
                Rect::from_min_size(body.l, body.t, body.width(), 38.0),
                "This shortcut contains a remote or network reference (URL/UNC/protocol handler). Opening it may contact an external server.",
                TextStyle::Body,
                TextAlign::Left,
                p.text_primary,
            );
            d2d.draw_text(
                Rect::from_min_size(body.l, body.t + 46.0, body.width(), 18.0),
                &truncate_str(
                    &rdir_core::sanitize_display_name(&path.to_string_lossy()),
                    54,
                ),
                TextStyle::Mono,
                TextAlign::Left,
                p.accent,
            );
            let ok_r = Rect::from_min_size(dr.r - 178.0, btn_y, 76.0, 28.0);
            let cn_r = Rect::from_min_size(dr.r - 94.0, btn_y, 76.0, 28.0);
            draw_button(app, d2d, ok_r, "Open", true, p);
            draw_dialog_focus_ring(app, d2d, ok_r, 0, p);
            draw_button(app, d2d, cn_r, "Cancel", false, p);
            draw_dialog_focus_ring(app, d2d, cn_r, 1, p);
            app.push_hit(ok_r, HitTarget::DialogConfirmRemoteShortcut(path), None);
            app.push_hit(cn_r, HitTarget::DialogClose, None);
        }
        DialogKind::ConfirmExtensionChange {
            pane,
            path,
            new_name,
            old_ext,
            new_ext,
        } => {
            let safe_old = rdir_core::sanitize_display_name(&old_ext);
            let safe_new = rdir_core::sanitize_display_name(&new_ext);
            d2d.draw_text_wrapped(
                body,
                &format!("Changing extension from '.{safe_old}' to '.{safe_new}' may make the file unusable or change how it opens."),
                TextStyle::Body,
                TextAlign::Left,
                p.text_primary,
            );
            let ok_r = Rect::from_min_size(dr.r - 178.0, btn_y, 76.0, 28.0);
            let cn_r = Rect::from_min_size(dr.r - 94.0, btn_y, 76.0, 28.0);
            draw_button(app, d2d, ok_r, "Change", true, p);
            draw_dialog_focus_ring(app, d2d, ok_r, 0, p);
            draw_button(app, d2d, cn_r, "Cancel", false, p);
            draw_dialog_focus_ring(app, d2d, cn_r, 1, p);
            app.push_hit(
                ok_r,
                HitTarget::DialogConfirmExtChange {
                    pane,
                    path,
                    new_name,
                },
                None,
            );
            app.push_hit(cn_r, HitTarget::DialogClose, None);
        }
        DialogKind::ResolveConflict {
            op,
            sources,
            dest_dir,
            conflicts,
            from_os_cut,
        } => {
            let mut y = body.t;
            d2d.draw_text(
                Rect::from_min_size(body.l, y, body.width(), 20.0),
                &format!(
                    "Destination already has {} item(s) with the same name:",
                    conflicts.len()
                ),
                TextStyle::Body,
                TextAlign::Left,
                p.text_primary,
            );
            y += 26.0;
            for name in conflicts.iter().take(5) {
                d2d.draw_text(
                    Rect::from_min_size(body.l + 4.0, y, body.width() - 4.0, 17.0),
                    &format!("• {}", rdir_core::sanitize_display_name(name)),
                    TextStyle::Small,
                    TextAlign::Left,
                    p.text_secondary,
                );
                y += 17.0;
            }
            let r_btn = Rect::from_min_size(dr.l + 18.0, btn_y, 82.0, 28.0);
            let k_btn = Rect::from_min_size(r_btn.r + 8.0, btn_y, 86.0, 28.0);
            let s_btn = Rect::from_min_size(k_btn.r + 8.0, btn_y, 72.0, 28.0);
            let c_btn = Rect::from_min_size(dr.r - 94.0, btn_y, 76.0, 28.0);
            draw_button(app, d2d, r_btn, "Replace", true, p);
            draw_dialog_focus_ring(app, d2d, r_btn, 0, p);
            draw_button(app, d2d, k_btn, "Keep both", false, p);
            draw_dialog_focus_ring(app, d2d, k_btn, 1, p);
            draw_button(app, d2d, s_btn, "Skip", false, p);
            draw_dialog_focus_ring(app, d2d, s_btn, 2, p);
            draw_button(app, d2d, c_btn, "Cancel", false, p);
            draw_dialog_focus_ring(app, d2d, c_btn, 3, p);
            app.push_hit(
                r_btn,
                HitTarget::DialogConflict {
                    op,
                    sources: sources.clone(),
                    dest_dir: dest_dir.clone(),
                    policy: rdir_core::ConflictPolicy::Overwrite,
                    from_os_cut,
                },
                None,
            );
            app.push_hit(
                k_btn,
                HitTarget::DialogConflict {
                    op,
                    sources: sources.clone(),
                    dest_dir: dest_dir.clone(),
                    policy: rdir_core::ConflictPolicy::AutoRename,
                    from_os_cut,
                },
                None,
            );
            app.push_hit(
                s_btn,
                HitTarget::DialogConflict {
                    op,
                    sources,
                    dest_dir,
                    policy: rdir_core::ConflictPolicy::Skip,
                    from_os_cut,
                },
                None,
            );
            app.push_hit(c_btn, HitTarget::DialogClose, None);
        }
        DialogKind::Properties { entry, dir_size } => {
            let rows = [
                ("Name:", entry.safe_display_name()),
                (
                    "Location:",
                    rdir_core::sanitize_display_name(&entry.path.to_string_lossy()),
                ),
                ("Type:", entry.kind_label().to_string()),
                ("Modified:", entry.modified_label.clone()),
                (
                    "Attributes:",
                    if entry.readonly {
                        "Read-only"
                    } else {
                        "Normal"
                    }
                    .to_string(),
                ),
            ];
            let mut y = body.t;
            for (i, (k, v)) in rows.into_iter().enumerate() {
                let is_loc = i == 1;
                d2d.draw_text(
                    Rect::from_min_size(body.l, y, 80.0, 20.0),
                    k,
                    TextStyle::BodyBold,
                    TextAlign::Left,
                    p.text_secondary,
                );
                let val_r = if is_loc {
                    body.width() - 140.0
                } else {
                    body.width() - 84.0
                };
                d2d.draw_text(
                    Rect::from_min_size(body.l + 84.0, y, val_r.max(60.0), 20.0),
                    &v,
                    TextStyle::Body,
                    TextAlign::Left,
                    p.text_primary,
                );
                if is_loc {
                    let cp_r = Rect::from_min_size(body.r - 52.0, y - 1.0, 52.0, 22.0);
                    draw_button(app, d2d, cp_r, "Copy", false, p);
                    app.push_hit(
                        cp_r,
                        HitTarget::CopyText(entry.path.to_string_lossy().into_owned()),
                        Some("Copy full path"),
                    );
                }
                y += 24.0;
            }
            d2d.draw_text(
                Rect::from_min_size(body.l, y, 80.0, 20.0),
                "Size:",
                TextStyle::BodyBold,
                TextAlign::Left,
                p.text_secondary,
            );
            if entry.is_dir() {
                if let Some(sz) = dir_size {
                    d2d.draw_text(
                        Rect::from_min_size(body.l + 84.0, y, 200.0, 20.0),
                        &format_size(sz),
                        TextStyle::Body,
                        TextAlign::Left,
                        p.text_primary,
                    );
                } else {
                    let cb = Rect::from_min_size(body.l + 84.0, y - 2.0, 96.0, 24.0);
                    draw_button(app, d2d, cb, "Calculate", false, p);
                    app.push_hit(
                        cb,
                        HitTarget::CalcFolderSize(app.active_pane, entry.path),
                        None,
                    );
                }
            } else {
                d2d.draw_text(
                    Rect::from_min_size(body.l + 84.0, y, 200.0, 20.0),
                    &entry.size.map(format_size).unwrap_or_else(|| "—".into()),
                    TextStyle::Body,
                    TextAlign::Left,
                    p.text_primary,
                );
            }
            let ok_r = Rect::from_min_size(dr.r - 94.0, btn_y, 76.0, 28.0);
            draw_button(app, d2d, ok_r, "OK", true, p);
            draw_dialog_focus_ring(app, d2d, ok_r, 0, p);
            app.push_hit(ok_r, HitTarget::DialogClose, None);
        }
        DialogKind::About => {
            let mut y = body.t;
            d2d.draw_text(
                Rect::from_min_size(body.l, y, body.width(), 24.0),
                concat!("RDir v", env!("CARGO_PKG_VERSION")),
                TextStyle::Title,
                TextAlign::Left,
                p.text_primary,
            );
            y += 28.0;
            d2d.draw_text(
                Rect::from_min_size(body.l, y, body.width(), 18.0),
                "Created by Kings-Bilbil",
                TextStyle::BodyBold,
                TextAlign::Left,
                p.accent,
            );
            y += 24.0;
            d2d.draw_text_wrapped(
                Rect::from_min_size(body.l, y, body.width(), 64.0),
                "Ultra-fast, lightweight, open-source file explorer in pure Rust.\n\nUI: Windows 11 Fluent on native Win32 + Direct2D/DirectWrite (Windows only, zero WebView, zero DX12)\nLicense: MIT\nhttps://github.com/Kings-Bilbil/RDir",
                TextStyle::Small,
                TextAlign::Left,
                p.text_secondary,
            );
            let ok_r = Rect::from_min_size(dr.r - 94.0, btn_y, 76.0, 28.0);
            draw_button(app, d2d, ok_r, "Close", true, p);
            draw_dialog_focus_ring(app, d2d, ok_r, 0, p);
            app.push_hit(ok_r, HitTarget::DialogClose, None);
        }
    }
    d2d.pop_clip();
}

pub fn render_progress_toast(
    app: &mut RDirApp,
    d2d: &mut D2dRenderer,
    win_w: f32,
    win_h: f32,
    p: &Palette,
) {
    if app.active_tasks.is_empty() {
        return;
    }
    let w = 310.0;
    let h = 20.0 + app.active_tasks.len() as f32 * 48.0;
    let tr = Rect::from_min_size(win_w - w - 16.0, win_h - h - 34.0, w, h);
    d2d.fill_rounded_rect(tr.expand(2.0), 10.0, Color::rgba(0, 0, 0, 56));
    d2d.fill_rounded_rect(tr, 8.0, p.bg_menu);
    d2d.stroke_rounded_rect(tr, 8.0, p.accent, 1.0);

    let mut y = tr.t + 10.0;
    let tasks: Vec<_> = app
        .active_tasks
        .iter()
        .map(|t| {
            let (frac, cur) = match &t.progress {
                Some(pr) => {
                    let f = if pr.total_bytes > 0 {
                        (pr.done_bytes as f32 / pr.total_bytes as f32).clamp(0.0, 1.0)
                    } else if pr.total_items > 0 {
                        (pr.done_items as f32 / pr.total_items as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    (f, pr.current_name.clone())
                }
                None => (0.0, String::new()),
            };
            (t.id, t.label.clone(), frac, cur)
        })
        .collect();

    for (id, label, frac, cur) in tasks {
        d2d.draw_text(
            Rect::from_min_size(tr.l + 12.0, y, w - 76.0, 18.0),
            &rdir_core::sanitize_display_name(&label),
            TextStyle::BodyBold,
            TextAlign::Left,
            p.text_primary,
        );
        let cancel_r = Rect::from_min_size(tr.r - 60.0, y - 1.0, 48.0, 20.0);
        draw_button(app, d2d, cancel_r, "Cancel", false, p);
        app.push_hit(cancel_r, HitTarget::CancelTask(id), None);

        let bar_r = Rect::from_min_size(tr.l + 12.0, y + 22.0, w - 24.0, 6.0);
        d2d.fill_rounded_rect(bar_r, 3.0, p.bar_track);
        if frac > 0.0 {
            d2d.fill_rounded_rect(
                Rect::from_min_size(bar_r.l, bar_r.t, (bar_r.width() * frac).max(4.0), 6.0),
                3.0,
                p.accent,
            );
        }
        if !cur.is_empty() {
            d2d.draw_text(
                Rect::from_min_size(tr.l + 12.0, y + 30.0, w - 24.0, 14.0),
                &rdir_core::sanitize_display_name(&cur),
                TextStyle::Tiny,
                TextAlign::Left,
                p.text_muted,
            );
        }
        y += 48.0;
    }
}

pub fn render_drag_ghost(app: &RDirApp, d2d: &D2dRenderer, p: &Palette) {
    let ActiveDrag::ItemDrag(ref srcs) = app.active_drag else {
        return;
    };
    let verb = if app.mods.ctrl {
        "Copy"
    } else if app.mods.shift {
        "Move"
    } else {
        "Drag"
    };
    let label = format!("{verb} {} item(s)", srcs.len());
    let tw = d2d.measure_single_line_width(&label, TextStyle::Small) + 18.0;
    let gr = Rect::from_min_size(app.mouse_pos.x + 14.0, app.mouse_pos.y + 14.0, tw, 24.0);
    d2d.fill_rounded_rect(gr, 6.0, p.bg_menu);
    d2d.stroke_rounded_rect(gr, 6.0, p.accent, 1.0);
    d2d.draw_text(
        gr,
        &label,
        TextStyle::Small,
        TextAlign::Center,
        p.text_primary,
    );
}

fn draw_dialog_focus_ring(
    app: &RDirApp,
    d2d: &D2dRenderer,
    rect: Rect,
    btn_idx: usize,
    p: &Palette,
) {
    if app.dialog_focus_used && app.dialog_focus_idx == btn_idx {
        d2d.stroke_rounded_rect(rect.expand(2.0), 5.0, p.accent, 2.0);
    }
}

fn draw_button(
    app: &RDirApp,
    d2d: &D2dRenderer,
    rect: Rect,
    label: &str,
    primary: bool,
    p: &Palette,
) {
    let hov = app.is_hovered_overlay(rect);
    let bg = if primary {
        if hov {
            p.accent
        } else {
            p.bg_row_selected
        }
    } else if hov {
        p.bg_pill_hover
    } else {
        p.bg_card
    };
    let border = if primary { p.accent } else { p.border };
    let fg = if primary && hov {
        if p.is_dark() {
            Color::rgb(12, 18, 26)
        } else {
            Color::WHITE
        }
    } else {
        p.text_primary
    };
    d2d.fill_rounded_rect(rect, 4.0, bg);
    d2d.stroke_rounded_rect(rect, 4.0, border, 1.0);
    d2d.draw_text(rect, label, TextStyle::Body, TextAlign::Center, fg);
}

fn draw_danger_button(app: &RDirApp, d2d: &D2dRenderer, rect: Rect, label: &str, p: &Palette) {
    let hov = app.is_hovered_overlay(rect);
    d2d.fill_rounded_rect(rect, 4.0, if hov { p.close_hover } else { p.bg_card });
    d2d.stroke_rounded_rect(rect, 4.0, p.danger, 1.0);
    d2d.draw_text(
        rect,
        label,
        TextStyle::Body,
        TextAlign::Center,
        if hov { Color::WHITE } else { p.danger },
    );
}

pub fn build_entry_context_menu(
    app: &RDirApp,
    anchor: Pt,
    pane: PaneId,
    entry: FileEntry,
    selected: bool,
    shift_held: bool,
) -> PopupMenuState {
    let tab = app.pane(pane).tab();
    let dir_sz = tab.folder_sizes.get(&entry.path).copied();
    let has_clip = app.can_paste();
    let sel_paths = if selected {
        tab.selected_paths_ordered()
    } else {
        vec![entry.path.clone()]
    };
    let current_dir = tab.current_dir().map(|d| d.to_path_buf());
    let is_zip = !entry.is_dir() && entry.ext == "zip";

    let mut items = vec![MenuItem::item(
        "Open",
        "Enter",
        false,
        MenuAction::OpenEntry(pane, entry.clone()),
    )];
    if entry.is_dir() {
        items.push(MenuItem::item(
            "Open in new tab",
            "",
            false,
            MenuAction::OpenInNewTab(pane, entry.path.clone()),
        ));
        items.push(MenuItem::item(
            "Calculate folder size",
            "",
            false,
            MenuAction::CalcFolderSize(pane, entry.path.clone()),
        ));
        items.push(MenuItem::item(
            if app.config.bookmarks.contains(&entry.path) {
                "Unpin from Quick access"
            } else {
                "Pin to Quick access"
            },
            "",
            false,
            MenuAction::ToggleBookmark(entry.path.clone()),
        ));
        items.push(MenuItem::item(
            "Open in Terminal",
            "",
            false,
            MenuAction::OpenTerminal(entry.path.clone()),
        ));
    } else {
        items.push(MenuItem::item(
            "Open with...",
            "",
            false,
            MenuAction::OpenWith(entry.path.clone()),
        ));
        if is_zip {
            items.push(MenuItem::item(
                "Extract All...",
                "",
                false,
                MenuAction::ExtractZip(entry.path.clone()),
            ));
        }
    }
    items.push(MenuItem::Separator);
    items.push(MenuItem::item(
        "Cut",
        "Ctrl+X",
        false,
        MenuAction::CutPaths(sel_paths.clone()),
    ));
    items.push(MenuItem::item(
        "Copy",
        "Ctrl+C",
        false,
        MenuAction::CopyPaths(sel_paths.clone()),
    ));
    if has_clip {
        if let Some(dest) = if entry.is_dir() {
            Some(entry.path.clone())
        } else {
            current_dir.clone()
        } {
            items.push(MenuItem::item(
                "Paste",
                "Ctrl+V",
                false,
                MenuAction::PasteInto(dest),
            ));
        }
    }
    let copy_paths_joined = sel_paths
        .iter()
        .map(|p| p.to_string_lossy())
        .collect::<Vec<_>>()
        .join("\r\n");
    items.push(MenuItem::item(
        "Copy as path",
        "",
        false,
        MenuAction::CopyText(copy_paths_joined),
    ));
    items.push(MenuItem::item(
        "Rename",
        "F2",
        false,
        MenuAction::StartRename(pane, entry.path.clone()),
    ));
    if let Some(dest) = current_dir {
        items.push(MenuItem::item(
            "Compress to ZIP file",
            "",
            false,
            MenuAction::CompressZip(sel_paths.clone(), dest),
        ));
    }
    items.push(MenuItem::Separator);
    items.push(MenuItem::item(
        "Delete (Recycle Bin)",
        "Del",
        false,
        MenuAction::TrashPaths(sel_paths.clone()),
    ));
    if shift_held {
        items.push(MenuItem::danger(
            "Delete permanently",
            "Shift+Del",
            MenuAction::PermDeletePaths(sel_paths),
        ));
    }
    items.push(MenuItem::Separator);
    items.push(MenuItem::item(
        "Properties",
        "Alt+Enter",
        false,
        MenuAction::OpenProperties(entry, dir_sz),
    ));
    PopupMenuState::new(anchor, 225.0, items)
}

pub fn build_background_context_menu(
    app: &RDirApp,
    anchor: Pt,
    pane: PaneId,
) -> Option<PopupMenuState> {
    let dir = app.pane(pane).tab().current_dir()?.to_path_buf();
    let mut items = vec![
        MenuItem::item("Refresh", "F5", false, MenuAction::RefreshPane(pane)),
        MenuItem::Separator,
        MenuItem::item(
            "New Folder",
            "Ctrl+Shift+N",
            false,
            MenuAction::NewFolder(dir.clone()),
        ),
        MenuItem::item(
            "New Text Document",
            "",
            false,
            MenuAction::NewFile(dir.clone()),
        ),
    ];
    if app.can_paste() {
        items.push(MenuItem::Separator);
        items.push(MenuItem::item(
            "Paste",
            "Ctrl+V",
            false,
            MenuAction::PasteInto(dir.clone()),
        ));
    }
    items.push(MenuItem::Separator);
    items.push(MenuItem::item(
        "Select all",
        "Ctrl+A",
        false,
        MenuAction::SelectAll(pane),
    ));
    items.push(MenuItem::item(
        "Open Terminal Here",
        "",
        false,
        MenuAction::OpenTerminal(dir),
    ));
    Some(PopupMenuState::new(anchor, 210.0, items))
}
