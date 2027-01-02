use rdir_core::FileCategory;

use crate::d2d::D2dRenderer;
use crate::geom::{Color, Pt, Rect};
use crate::theme::Palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiIcon {
    Back,
    Forward,
    Up,
    Refresh,
    Plus,
    Close,
    Minimize,
    Maximize,
    Restore,
    ChevronRight,
    ChevronDown,
    Search,
    NewCircle,
    Cut,
    Copy,
    Paste,
    Rename,
    CopyPath,
    Trash,
    Sort,
    ViewDetails,
    ViewGrid,
    MoreDots,
    DualPane,
    PreviewPane,
    CommandPalette,
    Check,
    Sun,
    Moon,
    Sync,
}

/// Paints authentic Windows 11 Fluent-style layered folder & file vector icons.
/// DPI-independent, zero image assets, razor-sharp from 14px to 128px.
pub fn paint_entry_icon(d2d: &D2dRenderer, rect: Rect, category: FileCategory, p: &Palette) {
    let c = rect.center();
    let s = rect.width().min(rect.height());

    if category == FileCategory::Folder {
        let w = s * 0.90;
        let h = s * 0.72;
        let rad = (s * 0.10).clamp(1.5, 6.0);
        let top = c.y - h * 0.48;
        let left = c.x - w * 0.5;

        let back = Rect::from_min_size(left, top + h * 0.10, w, h * 0.86);
        let tab = Rect::from_min_size(left, top, w * 0.43, h * 0.28);
        d2d.fill_rounded_rect(tab, rad, p.folder_back);
        d2d.fill_rounded_rect(back, rad, p.folder_back);

        let front = Rect::from_min_size(left, top + h * 0.24, w, h * 0.72);
        d2d.fill_rounded_rect(front, rad, p.folder_front);

        let hi_h = (s * 0.06).clamp(1.0, 2.5);
        let hi = Rect::from_min_size(
            front.l + rad * 0.5,
            front.t + 0.5,
            (front.width() - rad).max(2.0),
            hi_h,
        );
        d2d.fill_rounded_rect(hi, 1.0, p.folder_highlight);

        let sh = Rect::from_min_size(
            front.l + rad * 0.4,
            front.b - hi_h,
            (front.width() - rad * 0.8).max(2.0),
            hi_h,
        );
        d2d.fill_rounded_rect(sh, 1.0, Color::rgba(150, 96, 12, 55));
        return;
    }

    let accent = match category {
        FileCategory::Code => Color::rgb(56, 152, 236),
        FileCategory::Text => Color::rgb(138, 152, 172),
        FileCategory::Image => Color::rgb(156, 108, 236),
        FileCategory::Audio => Color::rgb(232, 92, 148),
        FileCategory::Video => Color::rgb(232, 106, 72),
        FileCategory::Archive => Color::rgb(220, 158, 52),
        FileCategory::Document => Color::rgb(218, 68, 68),
        FileCategory::Shortcut => Color::rgb(56, 152, 236),
        FileCategory::Script => Color::rgb(232, 134, 48),
        FileCategory::Executable => Color::rgb(56, 178, 128),
        FileCategory::Other => Color::rgb(130, 142, 158),
        FileCategory::Folder => p.folder_front,
    };

    let doc = Rect::from_center_size(c, s * 0.72, s * 0.86);
    let fold = (s * 0.22).clamp(3.0, 18.0);
    let rad = (s * 0.06).clamp(1.0, 4.0);

    let paper = if p.is_dark() {
        Color::rgb(238, 241, 246)
    } else {
        Color::rgb(252, 253, 255)
    };
    let paper_edge = Color::rgb(168, 176, 188);

    let body_pts = [
        Pt::new(doc.l, doc.t),
        Pt::new(doc.r - fold, doc.t),
        Pt::new(doc.r, doc.t + fold),
        Pt::new(doc.r, doc.b),
        Pt::new(doc.l, doc.b),
    ];
    d2d.fill_polygon(&body_pts, paper);
    d2d.stroke_polygon(&body_pts, paper_edge, (s * 0.035).clamp(0.8, 1.4));

    let flap_pts = [
        Pt::new(doc.r - fold, doc.t),
        Pt::new(doc.r - fold, doc.t + fold),
        Pt::new(doc.r, doc.t + fold),
    ];
    d2d.fill_polygon(&flap_pts, Color::rgb(206, 214, 226));

    let em = Rect::from_center_size(
        Pt::new(doc.center().x, doc.t + doc.height() * 0.60),
        doc.width() * 0.66,
        doc.height() * 0.44,
    );
    match category {
        FileCategory::Image => {
            d2d.fill_rounded_rect(em, rad, Color::rgb(80, 176, 224));
            d2d.fill_circle(
                Pt::new(em.r - em.width() * 0.25, em.t + em.height() * 0.30),
                (em.height() * 0.14).max(1.2),
                Color::rgb(255, 228, 120),
            );
            let mtn = [
                Pt::new(em.l, em.b),
                Pt::new(em.l + em.width() * 0.36, em.t + em.height() * 0.45),
                Pt::new(em.l + em.width() * 0.62, em.b - em.height() * 0.22),
                Pt::new(em.r, em.t + em.height() * 0.55),
                Pt::new(em.r, em.b),
            ];
            d2d.fill_polygon(&mtn, Color::rgb(42, 132, 108));
        }
        FileCategory::Archive => {
            d2d.fill_rounded_rect(em, rad, Color::rgb(236, 182, 68));
            let sw = (s * 0.08).max(2.0);
            d2d.fill_rect(
                Rect::from_min_size(em.center().x - sw * 0.5, em.t, sw, em.height()),
                Color::rgb(138, 92, 22),
            );
        }
        FileCategory::Code => {
            let sw = (s * 0.06).clamp(1.1, 2.2);
            let cy = em.center().y;
            let dx = em.width() * 0.20;
            let dy = em.height() * 0.28;
            d2d.line(
                Pt::new(em.center().x - dx, cy - dy),
                Pt::new(em.l + em.width() * 0.12, cy),
                accent,
                sw,
            );
            d2d.line(
                Pt::new(em.l + em.width() * 0.12, cy),
                Pt::new(em.center().x - dx, cy + dy),
                accent,
                sw,
            );
            d2d.line(
                Pt::new(em.center().x + dx, cy - dy),
                Pt::new(em.r - em.width() * 0.12, cy),
                accent,
                sw,
            );
            d2d.line(
                Pt::new(em.r - em.width() * 0.12, cy),
                Pt::new(em.center().x + dx, cy + dy),
                accent,
                sw,
            );
        }
        FileCategory::Video => {
            d2d.fill_rounded_rect(em, rad, Color::rgb(122, 88, 224));
            let tc = em.center();
            let tr = em.height().min(em.width()) * 0.28;
            let tri = [
                Pt::new(tc.x - tr * 0.72, tc.y - tr * 0.90),
                Pt::new(tc.x + tr * 1.05, tc.y),
                Pt::new(tc.x - tr * 0.72, tc.y + tr * 0.90),
            ];
            d2d.fill_polygon(&tri, Color::rgb(248, 250, 255));
        }
        FileCategory::Audio => {
            let pink = Color::rgb(228, 86, 148);
            let sw = (s * 0.065).clamp(1.1, 2.4);
            let x1 = em.l + em.width() * 0.28;
            let x2 = em.r - em.width() * 0.20;
            let y_top = em.t + em.height() * 0.14;
            let y_bot = em.b - em.height() * 0.20;
            d2d.line(
                Pt::new(x1, y_top + em.height() * 0.14),
                Pt::new(x1, y_bot),
                pink,
                sw,
            );
            d2d.line(
                Pt::new(x2, y_top),
                Pt::new(x2, y_bot - em.height() * 0.14),
                pink,
                sw,
            );
            d2d.line(
                Pt::new(x1, y_top + em.height() * 0.14),
                Pt::new(x2, y_top),
                pink,
                sw,
            );
            let nr = (em.height() * 0.16).max(1.3);
            d2d.fill_circle(Pt::new(x1 - nr * 0.45, y_bot), nr, pink);
            d2d.fill_circle(
                Pt::new(x2 - nr * 0.45, y_bot - em.height() * 0.14),
                nr,
                pink,
            );
        }
        FileCategory::Document => {
            let bar_h = (s * 0.075).clamp(1.2, 3.0);
            let banner = Rect::from_min_size(em.l, em.t, em.width(), em.height() * 0.36);
            d2d.fill_rounded_rect(banner, rad.max(1.0), accent);
            let muted = Color::rgb(138, 148, 164);
            let l1 = Rect::from_min_size(em.l, banner.b + bar_h * 0.9, em.width(), bar_h);
            let l2 = Rect::from_min_size(em.l, l1.b + bar_h * 0.9, em.width() * 0.72, bar_h);
            d2d.fill_rounded_rect(l1, 1.0, muted);
            d2d.fill_rounded_rect(l2, 1.0, muted);
        }
        FileCategory::Script => {
            d2d.fill_rounded_rect(em, rad, Color::rgb(42, 48, 58));
            let sw = (s * 0.055).clamp(1.0, 2.0);
            let fg = Color::rgb(246, 178, 86);
            let cy = em.center().y;
            let px = em.l + em.width() * 0.20;
            let dy = em.height() * 0.22;
            d2d.line(
                Pt::new(px, cy - dy),
                Pt::new(px + em.width() * 0.20, cy),
                fg,
                sw,
            );
            d2d.line(
                Pt::new(px + em.width() * 0.20, cy),
                Pt::new(px, cy + dy),
                fg,
                sw,
            );
            d2d.line(
                Pt::new(em.l + em.width() * 0.50, cy + dy),
                Pt::new(em.r - em.width() * 0.16, cy + dy),
                fg,
                sw,
            );
        }
        FileCategory::Executable => {
            d2d.fill_rounded_rect(em, rad, Color::rgb(228, 236, 240));
            d2d.stroke_rounded_rect(
                em,
                rad,
                Color::rgb(92, 118, 112),
                (s * 0.03).clamp(0.8, 1.3),
            );
            let title_h = (em.height() * 0.30).max(2.5);
            let title = Rect::from_min_size(em.l, em.t, em.width(), title_h);
            d2d.fill_rounded_rect(title, rad, accent);
            d2d.fill_circle(
                Pt::new(title.r - title_h * 0.45, title.center().y),
                (title_h * 0.16).max(0.8),
                Color::WHITE,
            );
        }
        _ => {
            let bar_h = (s * 0.075).clamp(1.2, 3.0);
            let band = Rect::from_min_size(
                doc.l + doc.width() * 0.16,
                em.t,
                doc.width() * 0.68,
                bar_h * 1.4,
            );
            d2d.fill_rounded_rect(band, 1.0, accent);
            let muted = accent.with_alpha(140);
            let l1 = Rect::from_min_size(band.l, band.b + bar_h, band.width(), bar_h);
            let l2 = Rect::from_min_size(band.l, l1.b + bar_h, band.width() * 0.68, bar_h);
            d2d.fill_rounded_rect(l1, 1.0, muted);
            d2d.fill_rounded_rect(l2, 1.0, muted);
        }
    }

    if category == FileCategory::Shortcut {
        paint_shortcut_badge(d2d, rect);
    }
}

/// Paints a crisp Windows-style shortcut arrow badge in the bottom-left corner of `rect`.
pub fn paint_shortcut_badge(d2d: &D2dRenderer, rect: Rect) {
    let s = rect.width().min(rect.height());
    let b = (s * 0.34).clamp(7.0, 20.0);
    let badge = Rect::from_min_size(rect.l, rect.b - b, b, b);
    let rad = (b * 0.16).clamp(1.5, 3.0);
    d2d.fill_rounded_rect(badge, rad, Color::WHITE);
    d2d.stroke_rounded_rect(badge, rad, Color::rgb(130, 140, 156), 0.8);
    let sw = (b * 0.14).clamp(1.0, 2.2);
    let blue = Color::rgb(24, 118, 210);
    let p0 = Pt::new(badge.l + b * 0.24, badge.b - b * 0.24);
    let p1 = Pt::new(badge.r - b * 0.24, badge.t + b * 0.24);
    d2d.line(p0, p1, blue, sw);
    d2d.line(p1, Pt::new(p1.x - b * 0.34, p1.y), blue, sw);
    d2d.line(p1, Pt::new(p1.x, p1.y + b * 0.34), blue, sw);
}

/// Paints a translucent circular play badge over video thumbnails.
pub fn paint_video_play_badge(d2d: &D2dRenderer, thumb_rect: Rect) {
    let s = thumb_rect.width().min(thumb_rect.height());
    if s < 32.0 {
        return;
    }
    let rad = (s * 0.17).clamp(9.0, 18.0);
    let c = thumb_rect.center();
    d2d.fill_circle(c, rad, Color::rgba(16, 16, 20, 158));
    d2d.stroke_circle(c, rad, Color::rgba(255, 255, 255, 190), 1.2);
    let tri = [
        Pt::new(c.x - rad * 0.28, c.y - rad * 0.44),
        Pt::new(c.x + rad * 0.48, c.y),
        Pt::new(c.x - rad * 0.28, c.y + rad * 0.44),
    ];
    d2d.fill_polygon(&tri, Color::WHITE);
}

pub fn paint_home_icon(d2d: &D2dRenderer, rect: Rect, p: &Palette) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let wall = Rect::from_center_size(Pt::new(c.x, c.y + s * 0.16), s * 0.62, s * 0.48);
    d2d.fill_rounded_rect(wall, 2.0, Color::rgb(96, 178, 245));
    let roof = [
        Pt::new(c.x, rect.t + s * 0.08),
        Pt::new(rect.r - s * 0.06, c.y + s * 0.02),
        Pt::new(rect.l + s * 0.06, c.y + s * 0.02),
    ];
    d2d.fill_polygon(&roof, Color::rgb(24, 118, 210));
    let door = Rect::from_min_size(c.x - s * 0.10, wall.b - s * 0.24, s * 0.20, s * 0.24);
    d2d.fill_rounded_rect(door, 1.0, p.bg_sidebar);
}

pub fn paint_this_pc_icon(d2d: &D2dRenderer, rect: Rect, _p: &Palette) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let outer = Rect::from_center_size(Pt::new(c.x, c.y - s * 0.08), s * 0.88, s * 0.60);
    d2d.fill_rounded_rect(outer, 2.0, Color::rgb(76, 86, 102));
    d2d.fill_rounded_rect(
        outer.shrink((s * 0.08).max(1.2)),
        1.0,
        Color::rgb(38, 168, 242),
    );
    let stand = Rect::from_center_size(Pt::new(c.x, outer.b + s * 0.08), s * 0.18, s * 0.14);
    let base = Rect::from_center_size(
        Pt::new(c.x, outer.b + s * 0.16),
        s * 0.44,
        (s * 0.07).max(1.5),
    );
    d2d.fill_rect(stand, Color::rgb(138, 148, 164));
    d2d.fill_rounded_rect(base, 1.0, Color::rgb(168, 178, 194));
}

pub fn paint_quick_access_icon(d2d: &D2dRenderer, rect: Rect, label: &str, p: &Palette) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    match label {
        "Desktop" => paint_this_pc_icon(d2d, rect, p),
        "Home" => paint_home_icon(d2d, rect, p),
        "Downloads" => {
            let blue = Color::rgb(56, 168, 246);
            let sw = (s * 0.11).clamp(1.6, 3.0);
            d2d.line(
                Pt::new(c.x, rect.t + s * 0.12),
                Pt::new(c.x, c.y + s * 0.18),
                blue,
                sw,
            );
            d2d.line(
                Pt::new(c.x - s * 0.24, c.y - s * 0.04),
                Pt::new(c.x, c.y + s * 0.20),
                blue,
                sw,
            );
            d2d.line(
                Pt::new(c.x + s * 0.24, c.y - s * 0.04),
                Pt::new(c.x, c.y + s * 0.20),
                blue,
                sw,
            );
            d2d.line(
                Pt::new(rect.l + s * 0.16, rect.b - s * 0.14),
                Pt::new(rect.r - s * 0.16, rect.b - s * 0.14),
                Color::rgb(122, 138, 158),
                sw,
            );
        }
        "Documents" => paint_entry_icon(d2d, rect, FileCategory::Text, p),
        "Pictures" => {
            let frame = Rect::from_center_size(c, s * 0.84, s * 0.70);
            d2d.fill_rounded_rect(frame, 2.0, Color::rgb(64, 178, 224));
            d2d.fill_circle(
                Pt::new(
                    frame.r - frame.width() * 0.24,
                    frame.t + frame.height() * 0.30,
                ),
                (s * 0.09).max(1.4),
                Color::rgb(255, 228, 118),
            );
            let mtn = [
                Pt::new(frame.l, frame.b),
                Pt::new(
                    frame.l + frame.width() * 0.34,
                    frame.t + frame.height() * 0.44,
                ),
                Pt::new(
                    frame.l + frame.width() * 0.64,
                    frame.b - frame.height() * 0.16,
                ),
                Pt::new(frame.r, frame.t + frame.height() * 0.56),
                Pt::new(frame.r, frame.b),
            ];
            d2d.fill_polygon(&mtn, Color::rgb(38, 128, 112));
        }
        "Music" => {
            let pink = Color::rgb(228, 92, 156);
            let sw = (s * 0.10).clamp(1.5, 2.8);
            let x1 = c.x - s * 0.16;
            let x2 = c.x + s * 0.22;
            let y_top = rect.t + s * 0.18;
            let y_bot = rect.b - s * 0.22;
            d2d.line(Pt::new(x1, y_top + s * 0.06), Pt::new(x1, y_bot), pink, sw);
            d2d.line(Pt::new(x2, y_top), Pt::new(x2, y_bot - s * 0.06), pink, sw);
            d2d.line(Pt::new(x1, y_top + s * 0.06), Pt::new(x2, y_top), pink, sw);
            d2d.fill_circle(Pt::new(x1 - s * 0.06, y_bot), (s * 0.12).max(1.8), pink);
            d2d.fill_circle(
                Pt::new(x2 - s * 0.06, y_bot - s * 0.06),
                (s * 0.12).max(1.8),
                pink,
            );
        }
        "Videos" => {
            let body = Rect::from_center_size(c, s * 0.84, s * 0.62);
            d2d.fill_rounded_rect(body, 2.0, Color::rgb(132, 102, 232));
            let tri = [
                Pt::new(c.x - s * 0.10, c.y - s * 0.14),
                Pt::new(c.x + s * 0.18, c.y),
                Pt::new(c.x - s * 0.10, c.y + s * 0.14),
            ];
            d2d.fill_polygon(&tri, Color::rgb(245, 247, 255));
        }
        _ => paint_entry_icon(d2d, rect, FileCategory::Folder, p),
    }
}

pub fn paint_drive_icon(d2d: &D2dRenderer, rect: Rect, is_system_drive: bool, _p: &Palette) {
    let s = rect.width().min(rect.height());
    let c = rect.center();
    let rad = (s * 0.08).clamp(1.5, 4.0);
    let body = Rect::from_center_size(Pt::new(c.x, c.y + s * 0.06), s * 0.90, s * 0.56);
    let top = Rect::from_min_size(
        body.l + s * 0.04,
        body.t - s * 0.12,
        body.width() - s * 0.08,
        s * 0.18,
    );
    d2d.fill_rounded_rect(top, rad, Color::rgb(200, 206, 214));
    d2d.fill_rounded_rect(body, rad, Color::rgb(136, 144, 156));
    d2d.stroke_rounded_rect(body, rad, Color::rgb(98, 106, 118), 1.0);
    let slot = Rect::from_min_size(
        body.l + body.width() * 0.10,
        body.center().y - (s * 0.04).max(1.0),
        body.width() * 0.56,
        (s * 0.08).max(1.6),
    );
    d2d.fill_rounded_rect(slot, 1.0, Color::rgb(56, 62, 72));
    d2d.fill_circle(
        Pt::new(body.r - body.width() * 0.15, body.center().y),
        (s * 0.055).max(1.3),
        Color::rgb(108, 224, 140),
    );

    if is_system_drive {
        let bs = (s * 0.34).clamp(6.0, 14.0);
        let bl = (body.l - bs * 0.08).max(rect.l);
        let bt = (body.t - bs * 0.42).max(rect.t);
        let q = (bs - 1.5) * 0.5;
        let wb = Color::rgb(0, 158, 240);
        d2d.fill_rect(Rect::from_min_size(bl, bt, q, q), wb);
        d2d.fill_rect(Rect::from_min_size(bl + q + 1.5, bt, q, q), wb);
        d2d.fill_rect(Rect::from_min_size(bl, bt + q + 1.5, q, q), wb);
        d2d.fill_rect(Rect::from_min_size(bl + q + 1.5, bt + q + 1.5, q, q), wb);
    }
}

pub fn paint_star_icon(d2d: &D2dRenderer, rect: Rect, filled: bool, color: Color) {
    let c = rect.center();
    let outer = rect.width().min(rect.height()) * 0.44;
    let inner = outer * 0.44;
    let mut pts = Vec::with_capacity(10);
    for i in 0..10 {
        let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
        let r = if i % 2 == 0 { outer } else { inner };
        pts.push(Pt::new(c.x + angle.cos() * r, c.y + angle.sin() * r));
    }
    if filled {
        d2d.fill_polygon(&pts, color);
    } else {
        d2d.stroke_polygon(&pts, color, 1.2);
    }
}

pub fn paint_pin_icon(d2d: &D2dRenderer, rect: Rect, color: Color) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.40;
    d2d.line(
        Pt::new(c.x - s * 0.3, c.y - s * 0.7),
        Pt::new(c.x + s * 0.7, c.y + s * 0.3),
        color,
        1.1,
    );
    d2d.line(
        Pt::new(c.x - s * 0.7, c.y + s * 0.7),
        Pt::new(c.x + s * 0.15, c.y - s * 0.15),
        color,
        1.1,
    );
    d2d.fill_circle(
        Pt::new(c.x + s * 0.25, c.y - s * 0.25),
        (s * 0.34).max(1.8),
        color,
    );
}

pub fn paint_ui_icon(d2d: &D2dRenderer, rect: Rect, icon: UiIcon, color: Color) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.40;
    let sw = 1.25;
    let thin = 1.0;

    match icon {
        UiIcon::Back => {
            d2d.line(Pt::new(c.x - r, c.y), Pt::new(c.x + r, c.y), color, sw);
            d2d.line(
                Pt::new(c.x - r, c.y),
                Pt::new(c.x - r * 0.15, c.y - r * 0.75),
                color,
                sw,
            );
            d2d.line(
                Pt::new(c.x - r, c.y),
                Pt::new(c.x - r * 0.15, c.y + r * 0.75),
                color,
                sw,
            );
        }
        UiIcon::Forward => {
            d2d.line(Pt::new(c.x - r, c.y), Pt::new(c.x + r, c.y), color, sw);
            d2d.line(
                Pt::new(c.x + r, c.y),
                Pt::new(c.x + r * 0.15, c.y - r * 0.75),
                color,
                sw,
            );
            d2d.line(
                Pt::new(c.x + r, c.y),
                Pt::new(c.x + r * 0.15, c.y + r * 0.75),
                color,
                sw,
            );
        }
        UiIcon::Up => {
            d2d.line(Pt::new(c.x, c.y - r), Pt::new(c.x, c.y + r), color, sw);
            d2d.line(
                Pt::new(c.x, c.y - r),
                Pt::new(c.x - r * 0.75, c.y - r * 0.15),
                color,
                sw,
            );
            d2d.line(
                Pt::new(c.x, c.y - r),
                Pt::new(c.x + r * 0.75, c.y - r * 0.15),
                color,
                sw,
            );
        }
        UiIcon::Refresh | UiIcon::Sync => {
            let n = 16;
            let mut pts = Vec::with_capacity(n);
            for i in 0..n {
                let a = -0.3 + i as f32 * (std::f32::consts::TAU * 0.80) / (n - 1) as f32;
                pts.push(Pt::new(c.x + a.cos() * r * 0.9, c.y + a.sin() * r * 0.9));
            }
            if let Some(&tip) = pts.last() {
                d2d.polyline(&pts, color, sw, false);
                d2d.line(tip, Pt::new(tip.x - r * 0.15, tip.y - r * 0.55), color, sw);
                d2d.line(tip, Pt::new(tip.x + r * 0.45, tip.y - r * 0.25), color, sw);
            }
        }
        UiIcon::Plus => {
            d2d.line(
                Pt::new(c.x - r * 0.85, c.y),
                Pt::new(c.x + r * 0.85, c.y),
                color,
                sw,
            );
            d2d.line(
                Pt::new(c.x, c.y - r * 0.85),
                Pt::new(c.x, c.y + r * 0.85),
                color,
                sw,
            );
        }
        UiIcon::Close => {
            let d = r * 0.78;
            d2d.line(
                Pt::new(c.x - d, c.y - d),
                Pt::new(c.x + d, c.y + d),
                color,
                thin,
            );
            d2d.line(
                Pt::new(c.x + d, c.y - d),
                Pt::new(c.x - d, c.y + d),
                color,
                thin,
            );
        }
        UiIcon::Minimize => {
            d2d.line(
                Pt::new(c.x - r * 0.82, c.y),
                Pt::new(c.x + r * 0.82, c.y),
                color,
                thin,
            );
        }
        UiIcon::Maximize => {
            let b = Rect::from_center_size(c, r * 1.55, r * 1.55);
            d2d.stroke_rect(b, color, thin);
        }
        UiIcon::Restore => {
            let s = r * 1.25;
            let front = Rect::from_center_size(Pt::new(c.x - r * 0.16, c.y + r * 0.16), s, s);
            d2d.stroke_rect(front, color, thin);
            d2d.line(
                Pt::new(front.l + r * 0.3, front.t - r * 0.3),
                Pt::new(front.r + r * 0.3, front.t - r * 0.3),
                color,
                thin,
            );
            d2d.line(
                Pt::new(front.r + r * 0.3, front.t - r * 0.3),
                Pt::new(front.r + r * 0.3, front.b - r * 0.3),
                color,
                thin,
            );
        }
        UiIcon::ChevronRight => {
            d2d.line(
                Pt::new(c.x - r * 0.3, c.y - r * 0.6),
                Pt::new(c.x + r * 0.35, c.y),
                color,
                sw,
            );
            d2d.line(
                Pt::new(c.x + r * 0.35, c.y),
                Pt::new(c.x - r * 0.3, c.y + r * 0.6),
                color,
                sw,
            );
        }
        UiIcon::ChevronDown => {
            d2d.line(
                Pt::new(c.x - r * 0.6, c.y - r * 0.25),
                Pt::new(c.x, c.y + r * 0.35),
                color,
                sw,
            );
            d2d.line(
                Pt::new(c.x, c.y + r * 0.35),
                Pt::new(c.x + r * 0.6, c.y - r * 0.25),
                color,
                sw,
            );
        }
        UiIcon::Search => {
            let lens = Pt::new(c.x - r * 0.18, c.y - r * 0.18);
            d2d.stroke_circle(lens, r * 0.62, color, sw);
            d2d.line(
                Pt::new(lens.x + r * 0.45, lens.y + r * 0.45),
                Pt::new(c.x + r * 0.88, c.y + r * 0.88),
                color,
                sw,
            );
        }
        UiIcon::NewCircle => {
            d2d.stroke_circle(c, r * 0.95, color, sw);
            d2d.line(
                Pt::new(c.x - r * 0.48, c.y),
                Pt::new(c.x + r * 0.48, c.y),
                color,
                sw,
            );
            d2d.line(
                Pt::new(c.x, c.y - r * 0.48),
                Pt::new(c.x, c.y + r * 0.48),
                color,
                sw,
            );
        }
        UiIcon::Cut => {
            d2d.stroke_circle(Pt::new(c.x - r * 0.45, c.y + r * 0.48), r * 0.32, color, sw);
            d2d.stroke_circle(Pt::new(c.x + r * 0.45, c.y + r * 0.48), r * 0.32, color, sw);
            d2d.line(
                Pt::new(c.x - r * 0.26, c.y + r * 0.22),
                Pt::new(c.x + r * 0.52, c.y - r * 0.82),
                color,
                sw,
            );
            d2d.line(
                Pt::new(c.x + r * 0.26, c.y + r * 0.22),
                Pt::new(c.x - r * 0.52, c.y - r * 0.82),
                color,
                sw,
            );
        }
        UiIcon::Copy => {
            let back = Rect::from_min_size(c.x - r * 0.72, c.y - r * 0.82, r * 1.10, r * 1.32);
            let front = Rect::from_min_size(c.x - r * 0.32, c.y - r * 0.44, r * 1.10, r * 1.32);
            d2d.stroke_rounded_rect(back, 1.0, color, sw);
            d2d.stroke_rounded_rect(front, 1.0, color, sw);
        }
        UiIcon::Paste => {
            let board = Rect::from_center_size(Pt::new(c.x, c.y + r * 0.1), r * 1.36, r * 1.62);
            d2d.stroke_rounded_rect(board, 1.0, color, sw);
            let clip = Rect::from_center_size(Pt::new(c.x, board.t), r * 0.72, r * 0.36);
            d2d.fill_rounded_rect(clip, 1.0, color);
        }
        UiIcon::Rename => {
            let b = Rect::from_center_size(c, r * 1.75, r * 1.05);
            d2d.stroke_rounded_rect(b, 1.0, color, sw);
            let ix = c.x - r * 0.22;
            d2d.line(
                Pt::new(ix, b.t - r * 0.24),
                Pt::new(ix, b.b + r * 0.24),
                color,
                sw,
            );
            d2d.line(
                Pt::new(ix - r * 0.22, b.t - r * 0.24),
                Pt::new(ix + r * 0.22, b.t - r * 0.24),
                color,
                sw,
            );
            d2d.line(
                Pt::new(ix - r * 0.22, b.b + r * 0.24),
                Pt::new(ix + r * 0.22, b.b + r * 0.24),
                color,
                sw,
            );
        }
        UiIcon::CopyPath => {
            let a =
                Rect::from_center_size(Pt::new(c.x - r * 0.28, c.y + r * 0.20), r * 0.90, r * 0.62);
            let b =
                Rect::from_center_size(Pt::new(c.x + r * 0.28, c.y - r * 0.20), r * 0.90, r * 0.62);
            d2d.stroke_rounded_rect(a, 2.0, color, sw);
            d2d.stroke_rounded_rect(b, 2.0, color, sw);
        }
        UiIcon::Trash => {
            d2d.line(
                Pt::new(c.x - r * 0.80, c.y - r * 0.56),
                Pt::new(c.x + r * 0.80, c.y - r * 0.56),
                color,
                sw,
            );
            d2d.line(
                Pt::new(c.x - r * 0.28, c.y - r * 0.82),
                Pt::new(c.x + r * 0.28, c.y - r * 0.82),
                color,
                sw,
            );
            let bin = Rect::from_min_max(
                c.x - r * 0.58,
                c.y - r * 0.54,
                c.x + r * 0.58,
                c.y + r * 0.82,
            );
            d2d.stroke_rounded_rect(bin, 1.0, color, sw);
            d2d.line(
                Pt::new(c.x - r * 0.18, bin.t + 2.0),
                Pt::new(c.x - r * 0.18, bin.b - 2.0),
                color,
                thin,
            );
            d2d.line(
                Pt::new(c.x + r * 0.18, bin.t + 2.0),
                Pt::new(c.x + r * 0.18, bin.b - 2.0),
                color,
                thin,
            );
        }
        UiIcon::Sort => {
            let lx = c.x - r * 0.36;
            let rx = c.x + r * 0.36;
            d2d.line(
                Pt::new(lx, c.y - r * 0.72),
                Pt::new(lx, c.y + r * 0.72),
                color,
                sw,
            );
            d2d.line(
                Pt::new(lx, c.y - r * 0.72),
                Pt::new(lx - r * 0.32, c.y - r * 0.35),
                color,
                sw,
            );
            d2d.line(
                Pt::new(lx, c.y - r * 0.72),
                Pt::new(lx + r * 0.32, c.y - r * 0.35),
                color,
                sw,
            );
            d2d.line(
                Pt::new(rx, c.y - r * 0.72),
                Pt::new(rx, c.y + r * 0.72),
                color,
                sw,
            );
            d2d.line(
                Pt::new(rx, c.y + r * 0.72),
                Pt::new(rx - r * 0.32, c.y + r * 0.35),
                color,
                sw,
            );
            d2d.line(
                Pt::new(rx, c.y + r * 0.72),
                Pt::new(rx + r * 0.32, c.y + r * 0.35),
                color,
                sw,
            );
        }
        UiIcon::ViewDetails => {
            for dy in [-0.55f32, 0.0, 0.55] {
                let y = c.y + r * dy;
                d2d.line(
                    Pt::new(c.x - r * 0.85, y),
                    Pt::new(c.x + r * 0.85, y),
                    color,
                    sw,
                );
            }
        }
        UiIcon::ViewGrid => {
            let sz = r * 0.68;
            for (dx, dy) in [
                (-0.46f32, -0.46f32),
                (0.46, -0.46),
                (-0.46, 0.46),
                (0.46, 0.46),
            ] {
                let cell = Rect::from_center_size(Pt::new(c.x + r * dx, c.y + r * dy), sz, sz);
                d2d.stroke_rounded_rect(cell, 1.0, color, sw);
            }
        }
        UiIcon::MoreDots => {
            for dx in [-0.62f32, 0.0, 0.62] {
                d2d.fill_circle(Pt::new(c.x + r * dx, c.y), (r * 0.16).max(1.2), color);
            }
        }
        UiIcon::DualPane => {
            let b = Rect::from_center_size(c, r * 1.85, r * 1.40);
            d2d.stroke_rounded_rect(b, 2.0, color, sw);
            d2d.line(Pt::new(c.x, b.t), Pt::new(c.x, b.b), color, sw);
        }
        UiIcon::PreviewPane => {
            let b = Rect::from_center_size(c, r * 1.85, r * 1.40);
            d2d.stroke_rounded_rect(b, 2.0, color, sw);
            let split = b.r - b.width() * 0.36;
            d2d.line(Pt::new(split, b.t), Pt::new(split, b.b), color, sw);
            let right_area = Rect::from_min_max(split, b.t, b.r, b.b);
            d2d.fill_rect(right_area.shrink(1.0), color.with_alpha(40));
        }
        UiIcon::CommandPalette => {
            d2d.line(
                Pt::new(c.x - r * 0.62, c.y - r * 0.50),
                Pt::new(c.x - r * 0.08, c.y),
                color,
                sw,
            );
            d2d.line(
                Pt::new(c.x - r * 0.08, c.y),
                Pt::new(c.x - r * 0.62, c.y + r * 0.50),
                color,
                sw,
            );
            d2d.line(
                Pt::new(c.x + r * 0.12, c.y + r * 0.45),
                Pt::new(c.x + r * 0.78, c.y + r * 0.45),
                color,
                sw,
            );
        }
        UiIcon::Check => {
            d2d.line(
                Pt::new(c.x - r * 0.68, c.y + r * 0.06),
                Pt::new(c.x - r * 0.16, c.y + r * 0.58),
                color,
                sw,
            );
            d2d.line(
                Pt::new(c.x - r * 0.16, c.y + r * 0.58),
                Pt::new(c.x + r * 0.72, c.y - r * 0.48),
                color,
                sw,
            );
        }
        UiIcon::Sun => {
            d2d.stroke_circle(c, r * 0.42, color, sw);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                d2d.line(
                    Pt::new(c.x + a.cos() * r * 0.66, c.y + a.sin() * r * 0.66),
                    Pt::new(c.x + a.cos() * r * 0.95, c.y + a.sin() * r * 0.95),
                    color,
                    sw,
                );
            }
        }
        UiIcon::Moon => {
            let mut pts = Vec::with_capacity(14);
            for i in 0..14 {
                let a = 0.55 + i as f32 * (std::f32::consts::TAU * 0.68) / 13.0;
                pts.push(Pt::new(c.x + a.cos() * r * 0.72, c.y + a.sin() * r * 0.72));
            }
            d2d.polyline(&pts, color, sw, false);
            let start = Pt::new(
                c.x + 0.55f32.cos() * r * 0.72,
                c.y + 0.55f32.sin() * r * 0.72,
            );
            let end = Pt::new(
                c.x + (0.55 + std::f32::consts::TAU * 0.68).cos() * r * 0.72,
                c.y + (0.55 + std::f32::consts::TAU * 0.68).sin() * r * 0.72,
            );
            let ctrl = Pt::new(c.x + r * 0.08, c.y - r * 0.08);
            d2d.polyline(&[start, ctrl, end], color, sw, false);
        }
    }
}
