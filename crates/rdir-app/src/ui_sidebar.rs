use std::path::PathBuf;

use rdir_core::FileCategory;

use crate::app::{ActiveDrag, HitTarget, RDirApp, ScrollTarget};
use crate::d2d::D2dRenderer;
use crate::geom::{Pt, Rect, TextAlign, TextStyle};
use crate::icons::{
    paint_drive_icon, paint_entry_icon, paint_home_icon, paint_pin_icon, paint_quick_access_icon,
    paint_star_icon, paint_this_pc_icon, paint_ui_icon, UiIcon,
};
use crate::state::TabLocation;
use crate::theme::Palette;

enum SidebarRow {
    Home,
    Divider,
    QuickAccess {
        label: String,
        path: PathBuf,
    },
    Bookmark {
        name: String,
        path: PathBuf,
    },
    ThisPc {
        expanded: bool,
    },
    Drive {
        label: String,
        path: PathBuf,
        is_sys: bool,
        expanded: bool,
    },
    Folder {
        name: String,
        path: PathBuf,
        depth: usize,
        expanded: bool,
    },
    Loading {
        depth: usize,
    },
}

pub fn render_sidebar(app: &mut RDirApp, d2d: &mut D2dRenderer, rect: Rect, p: &Palette) {
    d2d.fill_rect(rect, p.bg_sidebar);
    d2d.line(
        Pt::new(rect.r - 0.5, rect.t),
        Pt::new(rect.r - 0.5, rect.b),
        p.border_subtle,
        1.0,
    );

    app.layout.sidebar_rect = rect;
    let active_pane = app.active_pane;
    let current_loc = app.pane(active_pane).tab().location.clone();

    let mut rows = Vec::with_capacity(64);
    rows.push(SidebarRow::Home);
    rows.push(SidebarRow::Divider);

    for item in &app.quick_access {
        if item.label == "Home" {
            continue;
        }
        rows.push(SidebarRow::QuickAccess {
            label: rdir_core::sanitize_display_name(&item.label),
            path: item.path.clone(),
        });
    }

    if !app.config.bookmarks.is_empty() {
        rows.push(SidebarRow::Divider);
        for bm in &app.config.bookmarks {
            let name = bm
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| bm.to_string_lossy().into_owned());
            rows.push(SidebarRow::Bookmark {
                name: rdir_core::sanitize_display_name(&name),
                path: bm.clone(),
            });
        }
    }

    rows.push(SidebarRow::Divider);
    rows.push(SidebarRow::ThisPc {
        expanded: app.nav_tree.this_pc_open,
    });

    if app.nav_tree.this_pc_open {
        for drv in &app.drives {
            let is_sys = drv
                .root
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("C:");
            let expanded = app.nav_tree.expanded.contains(&drv.root);
            rows.push(SidebarRow::Drive {
                label: rdir_core::sanitize_display_name(&drv.display_name()),
                path: drv.root.clone(),
                is_sys,
                expanded,
            });
            if expanded {
                collect_tree_children(app, &drv.root, 2, &mut rows);
            }
        }
    }

    let pad_x = 6.0;
    let pad_y = 8.0;
    let row_h = 28.0;
    let div_h = 9.0;

    let mut content_h = pad_y * 2.0;
    for r in &rows {
        content_h += match r {
            SidebarRow::Divider => div_h,
            _ => row_h + 1.0,
        };
    }
    app.layout.sidebar_content_h = content_h;
    let max_scroll = (content_h - rect.height()).max(0.0);
    app.sidebar_scroll_y = app.sidebar_scroll_y.clamp(0.0, max_scroll);

    let clip = rect.shrink2(0.0, 2.0);
    d2d.push_clip(clip);

    let mut y = rect.t + pad_y - app.sidebar_scroll_y;
    let inner_w = rect.width() - pad_x * 2.0 - if max_scroll > 0.0 { 6.0 } else { 0.0 };

    for row in rows {
        let ih = match row {
            SidebarRow::Divider => div_h,
            _ => row_h + 1.0,
        };
        if y + ih < clip.t {
            y += ih;
            continue;
        }
        if y > clip.b {
            break;
        }

        match row {
            SidebarRow::Divider => {
                let sy = y + div_h * 0.5;
                d2d.line(
                    Pt::new(rect.l + 14.0, sy),
                    Pt::new(rect.r - 14.0, sy),
                    p.border_subtle,
                    1.0,
                );
            }
            SidebarRow::Home => {
                let rr = Rect::from_min_size(rect.l + pad_x, y, inner_w, row_h);
                let active = current_loc == TabLocation::Home;
                draw_nav_row(
                    app,
                    d2d,
                    rr,
                    clip,
                    0,
                    false,
                    false,
                    active,
                    false,
                    "Home",
                    false,
                    p,
                    |d, ir| paint_home_icon(d, ir, p),
                );
                app.push_hit(
                    rr.intersect(clip),
                    HitTarget::SidebarNav(TabLocation::Home),
                    None,
                );
            }
            SidebarRow::QuickAccess { label, path } => {
                let rr = Rect::from_min_size(rect.l + pad_x, y, inner_w, row_h);
                let active = matches!(&current_loc, TabLocation::Dir(d) if d == &path);
                let lbl = label.clone();
                draw_nav_row(
                    app,
                    d2d,
                    rr,
                    clip,
                    0,
                    false,
                    false,
                    active,
                    true,
                    &lbl,
                    true,
                    p,
                    |d, ir| paint_quick_access_icon(d, ir, &lbl, p),
                );
                app.push_hit(
                    rr.intersect(clip),
                    HitTarget::SidebarNav(TabLocation::Dir(path)),
                    None,
                );
            }
            SidebarRow::Bookmark { name, path } => {
                let rr = Rect::from_min_size(rect.l + pad_x, y, inner_w, row_h);
                let active = matches!(&current_loc, TabLocation::Dir(d) if d == &path);
                let hov = app.is_hovered(rr.intersect(clip));
                let drop_hi = hov && matches!(app.active_drag, ActiveDrag::ItemDrag(_));
                if drop_hi {
                    d2d.fill_rounded_rect(rr, 4.0, p.bg_row_selected);
                    d2d.stroke_rounded_rect(rr, 4.0, p.accent, 1.0);
                } else if active {
                    d2d.fill_rounded_rect(rr, 4.0, p.bg_row_selected);
                } else if hov {
                    d2d.fill_rounded_rect(rr, 4.0, p.bg_row_hover);
                }
                if active {
                    paint_accent_pill(d2d, rr, p);
                }
                let ir = Rect::from_min_size(rr.l + 22.0, rr.center().y - 8.0, 16.0, 16.0);
                paint_star_icon(d2d, ir.shrink(1.0), true, p.folder_front);
                let tr =
                    Rect::from_min_max(ir.r + 7.0, rr.t, rr.r - if hov { 24.0 } else { 8.0 }, rr.b);
                d2d.draw_text(tr, &name, TextStyle::Body, TextAlign::Left, p.text_primary);
                app.push_hit(
                    rr.intersect(clip),
                    HitTarget::SidebarNav(TabLocation::Dir(path.clone())),
                    None,
                );
                if hov {
                    let xr =
                        Rect::from_center_size(Pt::new(rr.r - 13.0, rr.center().y), 18.0, 18.0);
                    if app.is_hovered(xr) {
                        d2d.fill_rounded_rect(xr, 3.0, p.bg_pill_hover);
                    }
                    paint_ui_icon(d2d, xr.shrink(4.0), UiIcon::Close, p.text_muted);
                    app.push_hit(
                        xr.intersect(clip),
                        HitTarget::SidebarRemoveBookmark(path),
                        Some("Unpin folder"),
                    );
                }
            }
            SidebarRow::ThisPc { expanded } => {
                let rr = Rect::from_min_size(rect.l + pad_x, y, inner_w, row_h);
                let active = current_loc == TabLocation::ThisPc;
                let chev = draw_nav_row(
                    app,
                    d2d,
                    rr,
                    clip,
                    0,
                    true,
                    expanded,
                    active,
                    false,
                    "This PC",
                    false,
                    p,
                    |d, ir| paint_this_pc_icon(d, ir, p),
                );
                app.push_hit(
                    rr.intersect(clip),
                    HitTarget::SidebarNav(TabLocation::ThisPc),
                    None,
                );
                if let Some(cr) = chev {
                    app.push_hit(cr.intersect(clip), HitTarget::SidebarToggleThisPc, None);
                }
            }
            SidebarRow::Drive {
                label,
                path,
                is_sys,
                expanded,
            } => {
                let rr = Rect::from_min_size(rect.l + pad_x, y, inner_w, row_h);
                let active = matches!(&current_loc, TabLocation::Dir(d) if d == &path);
                let chev = draw_nav_row(
                    app,
                    d2d,
                    rr,
                    clip,
                    1,
                    true,
                    expanded,
                    active,
                    true,
                    &label,
                    false,
                    p,
                    |d, ir| paint_drive_icon(d, ir, is_sys, p),
                );
                app.push_hit(
                    rr.intersect(clip),
                    HitTarget::SidebarNav(TabLocation::Dir(path.clone())),
                    None,
                );
                if let Some(cr) = chev {
                    app.push_hit(cr.intersect(clip), HitTarget::SidebarToggleDir(path), None);
                }
            }
            SidebarRow::Folder {
                name,
                path,
                depth,
                expanded,
            } => {
                let rr = Rect::from_min_size(rect.l + pad_x, y, inner_w, row_h);
                let active = matches!(&current_loc, TabLocation::Dir(d) if d == &path);
                let has_chev = depth < 8;
                let chev = draw_nav_row(
                    app,
                    d2d,
                    rr,
                    clip,
                    depth,
                    has_chev,
                    expanded,
                    active,
                    true,
                    &name,
                    false,
                    p,
                    |d, ir| paint_entry_icon(d, ir, FileCategory::Folder, p),
                );
                app.push_hit(
                    rr.intersect(clip),
                    HitTarget::SidebarNav(TabLocation::Dir(path.clone())),
                    None,
                );
                if let Some(cr) = chev {
                    app.push_hit(cr.intersect(clip), HitTarget::SidebarToggleDir(path), None);
                }
            }
            SidebarRow::Loading { depth } => {
                let indent = 26.0 + depth as f32 * 14.0;
                let lr = Rect::from_min_size(
                    rect.l + pad_x + indent,
                    y,
                    (inner_w - indent).max(40.0),
                    row_h,
                );
                d2d.draw_text(
                    lr,
                    "Loading...",
                    TextStyle::Small,
                    TextAlign::Left,
                    p.text_muted,
                );
            }
        }
        y += ih;
    }

    d2d.pop_clip();

    if max_scroll > 0.0 {
        draw_scrollbar(
            app,
            d2d,
            rect,
            content_h,
            app.sidebar_scroll_y,
            ScrollTarget::Sidebar,
            p,
        );
    }
}

fn collect_tree_children(app: &RDirApp, parent: &PathBuf, depth: usize, out: &mut Vec<SidebarRow>) {
    if depth > 8 {
        return;
    }
    if app.nav_tree.loading.contains(parent) {
        out.push(SidebarRow::Loading { depth });
        return;
    }
    let Some(children) = app.nav_tree.children.get(parent) else {
        return;
    };
    for (name, path) in children {
        let expanded = app.nav_tree.expanded.contains(path);
        out.push(SidebarRow::Folder {
            name: rdir_core::sanitize_display_name(name),
            path: path.clone(),
            depth,
            expanded,
        });
        if expanded {
            collect_tree_children(app, path, depth + 1, out);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_nav_row(
    app: &RDirApp,
    d2d: &D2dRenderer,
    rr: Rect,
    clip: Rect,
    depth: usize,
    has_chev: bool,
    expanded: bool,
    active: bool,
    accepts_drop: bool,
    label: &str,
    show_pin: bool,
    p: &Palette,
    paint_icon: impl FnOnce(&D2dRenderer, Rect),
) -> Option<Rect> {
    let hov = app.is_hovered(rr.intersect(clip));
    let drop_hi = accepts_drop && hov && matches!(app.active_drag, ActiveDrag::ItemDrag(_));
    if drop_hi {
        d2d.fill_rounded_rect(rr, 4.0, p.bg_row_selected);
        d2d.stroke_rounded_rect(rr, 4.0, p.accent, 1.0);
    } else if active {
        d2d.fill_rounded_rect(rr, 4.0, p.bg_row_selected);
    } else if hov {
        d2d.fill_rounded_rect(rr, 4.0, p.bg_row_hover);
    }
    if active {
        paint_accent_pill(d2d, rr, p);
    }
    let indent = depth as f32 * 14.0;
    let chev_rect = if has_chev {
        let cr = Rect::from_min_size(rr.l + 4.0 + indent, rr.center().y - 8.0, 16.0, 16.0);
        let chov = app.is_hovered(cr.intersect(clip));
        paint_ui_icon(
            d2d,
            cr.shrink(3.5),
            if expanded {
                UiIcon::ChevronDown
            } else {
                UiIcon::ChevronRight
            },
            if chov { p.text_primary } else { p.text_muted },
        );
        Some(cr)
    } else {
        None
    };

    let ir = Rect::from_min_size(rr.l + 22.0 + indent, rr.center().y - 8.0, 16.0, 16.0);
    paint_icon(d2d, ir);

    let right_pad = if show_pin { 24.0 } else { 8.0 };
    let tr = Rect::from_min_max(ir.r + 7.0, rr.t, (rr.r - right_pad).max(ir.r + 12.0), rr.b);
    d2d.draw_text(
        tr,
        label,
        TextStyle::Body,
        TextAlign::Left,
        if active {
            p.text_primary
        } else {
            p.text_secondary
        },
    );

    if show_pin {
        let pr = Rect::from_min_size(rr.r - 18.0, rr.center().y - 5.5, 11.0, 11.0);
        paint_pin_icon(d2d, pr, p.text_muted);
    }

    chev_rect
}

fn paint_accent_pill(d2d: &D2dRenderer, row_rect: Rect, p: &Palette) {
    let pill = Rect::from_min_size(row_rect.l + 1.0, row_rect.center().y - 8.0, 3.0, 16.0);
    d2d.fill_rounded_rect(pill, 2.0, p.accent);
}

pub fn draw_scrollbar(
    app: &mut RDirApp,
    d2d: &D2dRenderer,
    view_rect: Rect,
    content_h: f32,
    scroll_y: f32,
    target: ScrollTarget,
    p: &Palette,
) {
    let vh = view_rect.height();
    if content_h <= vh || vh <= 24.0 {
        return;
    }
    let track = Rect::from_min_max(
        view_rect.r - 8.0,
        view_rect.t + 2.0,
        view_rect.r - 2.0,
        view_rect.b - 2.0,
    );
    let track_h = track.height();
    let thumb_h = ((vh / content_h) * track_h).clamp(24.0, track_h);
    let max_scroll = (content_h - vh).max(1.0);
    let ratio = (scroll_y / max_scroll).clamp(0.0, 1.0);
    let thumb_t = track.t + ratio * (track_h - thumb_h);
    let thumb = Rect::from_min_size(track.l, thumb_t, track.width(), thumb_h);
    let hov = app.is_hovered(track);
    d2d.fill_rounded_rect(
        thumb,
        3.0,
        if hov {
            p.text_muted
        } else {
            p.text_disabled.with_alpha(160)
        },
    );
    app.push_hit(
        track,
        HitTarget::Scrollbar(target, track, thumb_h, content_h),
        None,
    );
}
