use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};
use rdir_core::FileCategory;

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
}

/// Paints authentic Windows 11 Fluent-style layered folder & file vector icons.
/// DPI-independent, zero image assets, sharp from 14px to 96px.
pub fn paint_entry_icon(painter: &Painter, rect: Rect, category: FileCategory, p: &Palette) {
    let c = rect.center();
    let s = rect.width().min(rect.height());

    if category == FileCategory::Folder {
        let w = s * 0.90;
        let h = s * 0.72;
        let rad = (s * 0.10).clamp(1.5, 6.0).round() as u8;
        let top = c.y - h * 0.48;
        let left = c.x - w * 0.5;

        // Back plate + tab (signature Windows 11 amber silhouette)
        let back = Rect::from_min_size(Pos2::new(left, top + h * 0.10), Vec2::new(w, h * 0.86));
        let tab = Rect::from_min_size(Pos2::new(left, top), Vec2::new(w * 0.43, h * 0.28));
        painter.rect_filled(tab, CornerRadius::same(rad), p.folder_back);
        painter.rect_filled(back, CornerRadius::same(rad), p.folder_back);

        // Front flap (brighter warm gold, slightly lower with subtle sheen)
        let front = Rect::from_min_size(Pos2::new(left, top + h * 0.24), Vec2::new(w, h * 0.72));
        painter.rect_filled(front, CornerRadius::same(rad), p.folder_front);

        // Top glossy highlight bevel along front flap
        let hi_h = (s * 0.06).clamp(1.0, 2.5);
        let hi = Rect::from_min_size(
            Pos2::new(front.left() + rad as f32 * 0.5, front.top() + 0.5),
            Vec2::new((front.width() - rad as f32).max(2.0), hi_h),
        );
        painter.rect_filled(hi, CornerRadius::same(1), p.folder_highlight);

        // Crisp subtle bottom shadow strip for depth
        let sh = Rect::from_min_size(
            Pos2::new(front.left() + rad as f32 * 0.4, front.bottom() - hi_h),
            Vec2::new((front.width() - rad as f32 * 0.8).max(2.0), hi_h),
        );
        painter.rect_filled(
            sh,
            CornerRadius::same(1),
            Color32::from_rgba_unmultiplied(150, 96, 12, 55),
        );
        return;
    }

    // Folded-corner Windows 11 document sheet
    let accent = match category {
        FileCategory::Code => Color32::from_rgb(56, 152, 236),
        FileCategory::Text => Color32::from_rgb(138, 152, 172),
        FileCategory::Image => Color32::from_rgb(156, 108, 236),
        FileCategory::Audio => Color32::from_rgb(232, 92, 148),
        FileCategory::Video => Color32::from_rgb(232, 106, 72),
        FileCategory::Archive => Color32::from_rgb(220, 158, 52),
        FileCategory::Document => Color32::from_rgb(218, 68, 68),
        FileCategory::Shortcut => Color32::from_rgb(56, 152, 236),
        FileCategory::Script => Color32::from_rgb(232, 134, 48),
        FileCategory::Executable => Color32::from_rgb(56, 178, 128),
        FileCategory::Other => Color32::from_rgb(130, 142, 158),
        FileCategory::Folder => p.folder_front,
    };

    let doc_w = s * 0.72;
    let doc_h = s * 0.86;
    let doc = Rect::from_center_size(c, Vec2::new(doc_w, doc_h));
    let fold = (s * 0.22).clamp(3.0, 18.0);
    let rad = (s * 0.06).clamp(1.0, 4.0).round() as u8;

    let paper = if p.bg_content.r() < 128 {
        Color32::from_rgb(238, 241, 246)
    } else {
        Color32::from_rgb(252, 253, 255)
    };
    let paper_edge = Color32::from_rgb(168, 176, 188);

    // Sheet body
    let body_pts = vec![
        Pos2::new(doc.left(), doc.top()),
        Pos2::new(doc.right() - fold, doc.top()),
        Pos2::new(doc.right(), doc.top() + fold),
        Pos2::new(doc.right(), doc.bottom()),
        Pos2::new(doc.left(), doc.bottom()),
    ];
    painter.add(Shape::convex_polygon(
        body_pts,
        paper,
        Stroke::new((s * 0.035).clamp(0.8, 1.4), paper_edge),
    ));

    // Folded corner flap
    let flap_pts = vec![
        Pos2::new(doc.right() - fold, doc.top()),
        Pos2::new(doc.right() - fold, doc.top() + fold),
        Pos2::new(doc.right(), doc.top() + fold),
    ];
    painter.add(Shape::convex_polygon(
        flap_pts,
        Color32::from_rgb(206, 214, 226),
        Stroke::NONE,
    ));

    // Category-specific miniature emblem on the sheet
    let em = Rect::from_center_size(
        Pos2::new(doc.center().x, doc.top() + doc.height() * 0.60),
        Vec2::new(doc.width() * 0.66, doc.height() * 0.44),
    );
    match category {
        FileCategory::Image => {
            painter.rect_filled(em, CornerRadius::same(rad), Color32::from_rgb(80, 176, 224));
            painter.circle_filled(
                Pos2::new(
                    em.right() - em.width() * 0.25,
                    em.top() + em.height() * 0.30,
                ),
                (em.height() * 0.14).max(1.2),
                Color32::from_rgb(255, 228, 120),
            );
            let mtn = vec![
                Pos2::new(em.left(), em.bottom()),
                Pos2::new(em.left() + em.width() * 0.36, em.top() + em.height() * 0.45),
                Pos2::new(
                    em.left() + em.width() * 0.62,
                    em.bottom() - em.height() * 0.22,
                ),
                Pos2::new(em.right(), em.top() + em.height() * 0.55),
                Pos2::new(em.right(), em.bottom()),
            ];
            painter.add(Shape::convex_polygon(
                mtn,
                Color32::from_rgb(42, 132, 108),
                Stroke::NONE,
            ));
        }
        FileCategory::Archive => {
            painter.rect_filled(em, CornerRadius::same(rad), Color32::from_rgb(236, 182, 68));
            let stripe_x = em.center().x - (s * 0.04).max(1.0);
            let sw = (s * 0.08).max(2.0);
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(stripe_x, em.top()), Vec2::new(sw, em.height())),
                CornerRadius::ZERO,
                Color32::from_rgb(138, 92, 22),
            );
        }
        FileCategory::Code => {
            let st = Stroke::new((s * 0.06).clamp(1.1, 2.2), accent);
            let cy = em.center().y;
            let dx = em.width() * 0.20;
            let dy = em.height() * 0.28;
            // < >
            painter.line_segment(
                [
                    Pos2::new(em.center().x - dx, cy - dy),
                    Pos2::new(em.left() + em.width() * 0.12, cy),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(em.left() + em.width() * 0.12, cy),
                    Pos2::new(em.center().x - dx, cy + dy),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(em.center().x + dx, cy - dy),
                    Pos2::new(em.right() - em.width() * 0.12, cy),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(em.right() - em.width() * 0.12, cy),
                    Pos2::new(em.center().x + dx, cy + dy),
                ],
                st,
            );
        }
        FileCategory::Video => {
            painter.rect_filled(em, CornerRadius::same(rad), Color32::from_rgb(122, 88, 224));
            let tc = em.center();
            let tr = em.height().min(em.width()) * 0.28;
            let tri = vec![
                Pos2::new(tc.x - tr * 0.72, tc.y - tr * 0.90),
                Pos2::new(tc.x + tr * 1.05, tc.y),
                Pos2::new(tc.x - tr * 0.72, tc.y + tr * 0.90),
            ];
            painter.add(Shape::convex_polygon(
                tri,
                Color32::from_rgb(248, 250, 255),
                Stroke::NONE,
            ));
        }
        FileCategory::Audio => {
            let pink = Color32::from_rgb(228, 86, 148);
            let sw = (s * 0.065).clamp(1.1, 2.4);
            let st = Stroke::new(sw, pink);
            let x1 = em.left() + em.width() * 0.28;
            let x2 = em.right() - em.width() * 0.20;
            let y_top = em.top() + em.height() * 0.14;
            let y_bot = em.bottom() - em.height() * 0.20;
            painter.line_segment(
                [
                    Pos2::new(x1, y_top + em.height() * 0.14),
                    Pos2::new(x1, y_bot),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(x2, y_top),
                    Pos2::new(x2, y_bot - em.height() * 0.14),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(x1, y_top + em.height() * 0.14),
                    Pos2::new(x2, y_top),
                ],
                st,
            );
            let nr = (em.height() * 0.16).max(1.3);
            painter.circle_filled(Pos2::new(x1 - nr * 0.45, y_bot), nr, pink);
            painter.circle_filled(
                Pos2::new(x2 - nr * 0.45, y_bot - em.height() * 0.14),
                nr,
                pink,
            );
        }
        FileCategory::Document => {
            let bar_h = (s * 0.075).clamp(1.2, 3.0);
            let banner = Rect::from_min_size(
                Pos2::new(em.left(), em.top()),
                Vec2::new(em.width(), em.height() * 0.36),
            );
            painter.rect_filled(banner, CornerRadius::same(rad.max(1)), accent);
            let muted = Color32::from_rgb(138, 148, 164);
            let l1 = Rect::from_min_size(
                Pos2::new(em.left(), banner.bottom() + bar_h * 0.9),
                Vec2::new(em.width(), bar_h),
            );
            let l2 = Rect::from_min_size(
                Pos2::new(em.left(), l1.bottom() + bar_h * 0.9),
                Vec2::new(em.width() * 0.72, bar_h),
            );
            painter.rect_filled(l1, CornerRadius::same(1), muted);
            painter.rect_filled(l2, CornerRadius::same(1), muted);
        }
        FileCategory::Script => {
            painter.rect_filled(em, CornerRadius::same(rad), Color32::from_rgb(42, 48, 58));
            let st = Stroke::new((s * 0.055).clamp(1.0, 2.0), Color32::from_rgb(246, 178, 86));
            let cy = em.center().y;
            let px = em.left() + em.width() * 0.20;
            let dy = em.height() * 0.22;
            painter.line_segment(
                [
                    Pos2::new(px, cy - dy),
                    Pos2::new(px + em.width() * 0.20, cy),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(px + em.width() * 0.20, cy),
                    Pos2::new(px, cy + dy),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(em.left() + em.width() * 0.50, cy + dy),
                    Pos2::new(em.right() - em.width() * 0.16, cy + dy),
                ],
                st,
            );
        }
        FileCategory::Executable => {
            painter.rect_filled(
                em,
                CornerRadius::same(rad),
                Color32::from_rgb(228, 236, 240),
            );
            painter.rect_stroke(
                em,
                CornerRadius::same(rad),
                Stroke::new((s * 0.03).clamp(0.8, 1.3), Color32::from_rgb(92, 118, 112)),
                StrokeKind::Inside,
            );
            let title_h = (em.height() * 0.30).max(2.5);
            let title = Rect::from_min_size(em.min, Vec2::new(em.width(), title_h));
            painter.rect_filled(title, CornerRadius::same(rad), accent);
            let dot_r = (title_h * 0.16).max(0.8);
            painter.circle_filled(
                Pos2::new(title.right() - title_h * 0.45, title.center().y),
                dot_r,
                Color32::WHITE,
            );
        }
        _ => {
            let bar_h = (s * 0.075).clamp(1.2, 3.0);
            let band = Rect::from_min_size(
                Pos2::new(doc.left() + doc.width() * 0.16, em.top()),
                Vec2::new(doc.width() * 0.68, bar_h * 1.4),
            );
            painter.rect_filled(band, CornerRadius::same(1), accent);
            let muted = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 140);
            let l1 = Rect::from_min_size(
                Pos2::new(band.left(), band.bottom() + bar_h),
                Vec2::new(band.width(), bar_h),
            );
            let l2 = Rect::from_min_size(
                Pos2::new(band.left(), l1.bottom() + bar_h),
                Vec2::new(band.width() * 0.68, bar_h),
            );
            painter.rect_filled(l1, CornerRadius::same(1), muted);
            painter.rect_filled(l2, CornerRadius::same(1), muted);
        }
    }

    if category == FileCategory::Shortcut {
        paint_shortcut_badge(painter, rect);
    }
}

/// Paints a crisp Windows-style shortcut arrow badge in the bottom-left corner of `rect`.
pub fn paint_shortcut_badge(painter: &Painter, rect: Rect) {
    let s = rect.width().min(rect.height());
    let b = (s * 0.34).clamp(7.0, 20.0);
    let badge = Rect::from_min_size(Pos2::new(rect.left(), rect.bottom() - b), Vec2::splat(b));
    let rad = (b * 0.16).clamp(1.5, 3.0).round() as u8;
    painter.rect_filled(badge, CornerRadius::same(rad), Color32::WHITE);
    painter.rect_stroke(
        badge,
        CornerRadius::same(rad),
        Stroke::new(0.8, Color32::from_rgb(130, 140, 156)),
        StrokeKind::Inside,
    );
    let st = Stroke::new((b * 0.14).clamp(1.0, 2.2), Color32::from_rgb(24, 118, 210));
    let p0 = Pos2::new(badge.left() + b * 0.24, badge.bottom() - b * 0.24);
    let p1 = Pos2::new(badge.right() - b * 0.24, badge.top() + b * 0.24);
    painter.line_segment([p0, p1], st);
    painter.line_segment([p1, Pos2::new(p1.x - b * 0.34, p1.y)], st);
    painter.line_segment([p1, Pos2::new(p1.x, p1.y + b * 0.34)], st);
}

/// Windows 11 colorful Fluent Home house icon.
pub fn paint_home_icon(painter: &Painter, rect: Rect, p: &Palette) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let wall = Rect::from_center_size(
        Pos2::new(c.x, c.y + s * 0.16),
        Vec2::new(s * 0.62, s * 0.48),
    );
    painter.rect_filled(wall, CornerRadius::same(2), Color32::from_rgb(96, 178, 245));
    // Roof triangle
    let roof = vec![
        Pos2::new(c.x, rect.top() + s * 0.08),
        Pos2::new(rect.right() - s * 0.06, c.y + s * 0.02),
        Pos2::new(rect.left() + s * 0.06, c.y + s * 0.02),
    ];
    painter.add(Shape::convex_polygon(
        roof,
        Color32::from_rgb(24, 118, 210),
        Stroke::NONE,
    ));
    // Door
    let door = Rect::from_min_size(
        Pos2::new(c.x - s * 0.10, wall.bottom() - s * 0.24),
        Vec2::new(s * 0.20, s * 0.24),
    );
    painter.rect_filled(door, CornerRadius::same(1), p.bg_sidebar);
}

/// Windows 11 colorful Fluent This PC monitor icon.
pub fn paint_this_pc_icon(painter: &Painter, rect: Rect, _p: &Palette) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let outer = Rect::from_center_size(
        Pos2::new(c.x, c.y - s * 0.08),
        Vec2::new(s * 0.88, s * 0.60),
    );
    painter.rect_filled(outer, CornerRadius::same(2), Color32::from_rgb(76, 86, 102));
    painter.rect_filled(
        outer.shrink((s * 0.08).max(1.2)),
        CornerRadius::same(1),
        Color32::from_rgb(38, 168, 242),
    );
    // Highlight diagonal
    let stand = Rect::from_center_size(
        Pos2::new(c.x, outer.bottom() + s * 0.08),
        Vec2::new(s * 0.18, s * 0.14),
    );
    let base = Rect::from_center_size(
        Pos2::new(c.x, outer.bottom() + s * 0.16),
        Vec2::new(s * 0.44, (s * 0.07).max(1.5)),
    );
    painter.rect_filled(stand, CornerRadius::ZERO, Color32::from_rgb(138, 148, 164));
    painter.rect_filled(
        base,
        CornerRadius::same(1),
        Color32::from_rgb(168, 178, 194),
    );
}

/// Tailored Windows 11 Fluent icons for Quick Access folders.
pub fn paint_quick_access_icon(painter: &Painter, rect: Rect, label: &str, p: &Palette) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    match label {
        "Desktop" => paint_this_pc_icon(painter, rect, p),
        "Home" => paint_home_icon(painter, rect, p),
        "Downloads" => {
            let blue = Color32::from_rgb(56, 168, 246);
            let sw = (s * 0.11).clamp(1.6, 3.0);
            let st = Stroke::new(sw, blue);
            // Down arrow shaft
            painter.line_segment(
                [
                    Pos2::new(c.x, rect.top() + s * 0.12),
                    Pos2::new(c.x, c.y + s * 0.18),
                ],
                st,
            );
            // Arrow head
            painter.line_segment(
                [
                    Pos2::new(c.x - s * 0.24, c.y - s * 0.04),
                    Pos2::new(c.x, c.y + s * 0.20),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + s * 0.24, c.y - s * 0.04),
                    Pos2::new(c.x, c.y + s * 0.20),
                ],
                st,
            );
            // Base tray
            painter.line_segment(
                [
                    Pos2::new(rect.left() + s * 0.16, rect.bottom() - s * 0.14),
                    Pos2::new(rect.right() - s * 0.16, rect.bottom() - s * 0.14),
                ],
                Stroke::new(sw, Color32::from_rgb(122, 138, 158)),
            );
        }
        "Documents" => {
            paint_entry_icon(painter, rect, FileCategory::Text, p);
        }
        "Pictures" => {
            let frame = Rect::from_center_size(c, Vec2::new(s * 0.84, s * 0.70));
            painter.rect_filled(
                frame,
                CornerRadius::same(2),
                Color32::from_rgb(64, 178, 224),
            );
            painter.circle_filled(
                Pos2::new(
                    frame.right() - frame.width() * 0.24,
                    frame.top() + frame.height() * 0.30,
                ),
                (s * 0.09).max(1.4),
                Color32::from_rgb(255, 228, 118),
            );
            let mtn = vec![
                Pos2::new(frame.left(), frame.bottom()),
                Pos2::new(
                    frame.left() + frame.width() * 0.34,
                    frame.top() + frame.height() * 0.44,
                ),
                Pos2::new(
                    frame.left() + frame.width() * 0.64,
                    frame.bottom() - frame.height() * 0.16,
                ),
                Pos2::new(frame.right(), frame.top() + frame.height() * 0.56),
                Pos2::new(frame.right(), frame.bottom()),
            ];
            painter.add(Shape::convex_polygon(
                mtn,
                Color32::from_rgb(38, 128, 112),
                Stroke::NONE,
            ));
        }
        "Music" => {
            let pink = Color32::from_rgb(228, 92, 156);
            let st = Stroke::new((s * 0.10).clamp(1.5, 2.8), pink);
            let x1 = c.x - s * 0.16;
            let x2 = c.x + s * 0.22;
            let y_top = rect.top() + s * 0.18;
            let y_bot = rect.bottom() - s * 0.22;
            painter.line_segment([Pos2::new(x1, y_top + s * 0.06), Pos2::new(x1, y_bot)], st);
            painter.line_segment([Pos2::new(x2, y_top), Pos2::new(x2, y_bot - s * 0.06)], st);
            painter.line_segment([Pos2::new(x1, y_top + s * 0.06), Pos2::new(x2, y_top)], st);
            painter.circle_filled(Pos2::new(x1 - s * 0.06, y_bot), (s * 0.12).max(1.8), pink);
            painter.circle_filled(
                Pos2::new(x2 - s * 0.06, y_bot - s * 0.06),
                (s * 0.12).max(1.8),
                pink,
            );
        }
        "Videos" => {
            let body = Rect::from_center_size(c, Vec2::new(s * 0.84, s * 0.62));
            painter.rect_filled(
                body,
                CornerRadius::same(2),
                Color32::from_rgb(132, 102, 232),
            );
            // White play triangle
            let tri = vec![
                Pos2::new(c.x - s * 0.10, c.y - s * 0.14),
                Pos2::new(c.x + s * 0.18, c.y),
                Pos2::new(c.x - s * 0.10, c.y + s * 0.14),
            ];
            painter.add(Shape::convex_polygon(
                tri,
                Color32::from_rgb(245, 247, 255),
                Stroke::NONE,
            ));
        }
        _ => paint_entry_icon(painter, rect, FileCategory::Folder, p),
    }
}

/// Sleek Windows 11 metallic horizontal drive icon, with optional blue OS badge for C:\.
pub fn paint_drive_icon(painter: &Painter, rect: Rect, is_system_drive: bool, _p: &Palette) {
    let s = rect.width().min(rect.height());
    let c = rect.center();
    let rad = (s * 0.08).clamp(1.5, 4.0).round() as u8;
    let body = Rect::from_center_size(
        Pos2::new(c.x, c.y + s * 0.06),
        Vec2::new(s * 0.90, s * 0.56),
    );
    // Top chassis bevel
    let top = Rect::from_min_size(
        Pos2::new(body.left() + s * 0.04, body.top() - s * 0.12),
        Vec2::new(body.width() - s * 0.08, s * 0.18),
    );
    painter.rect_filled(
        top,
        CornerRadius::same(rad),
        Color32::from_rgb(200, 206, 214),
    );
    // Front face
    painter.rect_filled(
        body,
        CornerRadius::same(rad),
        Color32::from_rgb(136, 144, 156),
    );
    painter.rect_stroke(
        body,
        CornerRadius::same(rad),
        Stroke::new(1.0, Color32::from_rgb(98, 106, 118)),
        StrokeKind::Inside,
    );
    // Slot & LED
    let slot = Rect::from_min_size(
        Pos2::new(
            body.left() + body.width() * 0.10,
            body.center().y - (s * 0.04).max(1.0),
        ),
        Vec2::new(body.width() * 0.56, (s * 0.08).max(1.6)),
    );
    painter.rect_filled(slot, CornerRadius::same(1), Color32::from_rgb(56, 62, 72));
    painter.circle_filled(
        Pos2::new(body.right() - body.width() * 0.15, body.center().y),
        (s * 0.055).max(1.3),
        Color32::from_rgb(108, 224, 140),
    );

    if is_system_drive {
        let badge_s = (s * 0.34).clamp(6.0, 14.0);
        let badge = Rect::from_min_size(
            Pos2::new(body.left() - badge_s * 0.08, body.top() - badge_s * 0.42),
            Vec2::new(badge_s, badge_s),
        );
        let q = (badge_s - 1.5) * 0.5;
        let win_blue = Color32::from_rgb(0, 158, 240);
        painter.rect_filled(
            Rect::from_min_size(badge.min, Vec2::splat(q)),
            CornerRadius::ZERO,
            win_blue,
        );
        painter.rect_filled(
            Rect::from_min_size(
                Pos2::new(badge.left() + q + 1.5, badge.top()),
                Vec2::splat(q),
            ),
            CornerRadius::ZERO,
            win_blue,
        );
        painter.rect_filled(
            Rect::from_min_size(
                Pos2::new(badge.left(), badge.top() + q + 1.5),
                Vec2::splat(q),
            ),
            CornerRadius::ZERO,
            win_blue,
        );
        painter.rect_filled(
            Rect::from_min_size(
                Pos2::new(badge.left() + q + 1.5, badge.top() + q + 1.5),
                Vec2::splat(q),
            ),
            CornerRadius::ZERO,
            win_blue,
        );
    }
}

pub fn paint_star_icon(painter: &Painter, rect: Rect, filled: bool, color: Color32) {
    let c = rect.center();
    let outer = rect.width().min(rect.height()) * 0.44;
    let inner = outer * 0.44;
    let mut pts = Vec::with_capacity(10);
    for i in 0..10 {
        let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
        let r = if i % 2 == 0 { outer } else { inner };
        pts.push(Pos2::new(c.x + angle.cos() * r, c.y + angle.sin() * r));
    }
    if filled {
        painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
    } else {
        painter.add(Shape::closed_line(pts, Stroke::new(1.2, color)));
    }
}

/// Subtle slanted pushpin indicator used on Quick Access items in Windows 11.
pub fn paint_pin_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.40;
    let st = Stroke::new(1.1, color);
    painter.line_segment(
        [
            Pos2::new(c.x - s * 0.3, c.y - s * 0.7),
            Pos2::new(c.x + s * 0.7, c.y + s * 0.3),
        ],
        st,
    );
    painter.line_segment(
        [
            Pos2::new(c.x - s * 0.7, c.y + s * 0.7),
            Pos2::new(c.x + s * 0.15, c.y - s * 0.15),
        ],
        st,
    );
    painter.circle_filled(
        Pos2::new(c.x + s * 0.25, c.y - s * 0.25),
        (s * 0.34).max(1.8),
        color,
    );
}

/// Crisp 1.25px monochrome Fluent-style UI glyphs.
pub fn paint_ui_icon(painter: &Painter, rect: Rect, icon: UiIcon, color: Color32) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.40;
    let st = Stroke::new(1.25, color);
    let thin = Stroke::new(1.0, color);

    match icon {
        UiIcon::Back => {
            painter.line_segment([Pos2::new(c.x - r, c.y), Pos2::new(c.x + r, c.y)], st);
            painter.line_segment(
                [
                    Pos2::new(c.x - r, c.y),
                    Pos2::new(c.x - r * 0.15, c.y - r * 0.75),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x - r, c.y),
                    Pos2::new(c.x - r * 0.15, c.y + r * 0.75),
                ],
                st,
            );
        }
        UiIcon::Forward => {
            painter.line_segment([Pos2::new(c.x - r, c.y), Pos2::new(c.x + r, c.y)], st);
            painter.line_segment(
                [
                    Pos2::new(c.x + r, c.y),
                    Pos2::new(c.x + r * 0.15, c.y - r * 0.75),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + r, c.y),
                    Pos2::new(c.x + r * 0.15, c.y + r * 0.75),
                ],
                st,
            );
        }
        UiIcon::Up => {
            painter.line_segment([Pos2::new(c.x, c.y - r), Pos2::new(c.x, c.y + r)], st);
            painter.line_segment(
                [
                    Pos2::new(c.x, c.y - r),
                    Pos2::new(c.x - r * 0.75, c.y - r * 0.15),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x, c.y - r),
                    Pos2::new(c.x + r * 0.75, c.y - r * 0.15),
                ],
                st,
            );
        }
        UiIcon::Refresh => {
            let n = 16;
            let mut pts = Vec::with_capacity(n);
            for i in 0..n {
                let a = -0.3 + i as f32 * (std::f32::consts::TAU * 0.80) / (n - 1) as f32;
                pts.push(Pos2::new(c.x + a.cos() * r * 0.9, c.y + a.sin() * r * 0.9));
            }
            if let Some(&tip) = pts.last() {
                painter.add(Shape::line(pts, st));
                painter.line_segment([tip, Pos2::new(tip.x - r * 0.15, tip.y - r * 0.55)], st);
                painter.line_segment([tip, Pos2::new(tip.x + r * 0.45, tip.y - r * 0.25)], st);
            }
        }
        UiIcon::Plus => {
            painter.line_segment(
                [
                    Pos2::new(c.x - r * 0.85, c.y),
                    Pos2::new(c.x + r * 0.85, c.y),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x, c.y - r * 0.85),
                    Pos2::new(c.x, c.y + r * 0.85),
                ],
                st,
            );
        }
        UiIcon::Close => {
            let d = r * 0.78;
            painter.line_segment(
                [Pos2::new(c.x - d, c.y - d), Pos2::new(c.x + d, c.y + d)],
                thin,
            );
            painter.line_segment(
                [Pos2::new(c.x + d, c.y - d), Pos2::new(c.x - d, c.y + d)],
                thin,
            );
        }
        UiIcon::Minimize => {
            painter.line_segment(
                [
                    Pos2::new(c.x - r * 0.82, c.y),
                    Pos2::new(c.x + r * 0.82, c.y),
                ],
                thin,
            );
        }
        UiIcon::Maximize => {
            let box_r = Rect::from_center_size(c, Vec2::splat(r * 1.55));
            painter.rect_stroke(box_r, CornerRadius::ZERO, thin, StrokeKind::Inside);
        }
        UiIcon::Restore => {
            let s = r * 1.25;
            let front = Rect::from_center_size(c + Vec2::new(-r * 0.16, r * 0.16), Vec2::splat(s));
            painter.rect_stroke(front, CornerRadius::ZERO, thin, StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(front.left() + r * 0.3, front.top() - r * 0.3),
                    Pos2::new(front.right() + r * 0.3, front.top() - r * 0.3),
                ],
                thin,
            );
            painter.line_segment(
                [
                    Pos2::new(front.right() + r * 0.3, front.top() - r * 0.3),
                    Pos2::new(front.right() + r * 0.3, front.bottom() - r * 0.3),
                ],
                thin,
            );
        }
        UiIcon::ChevronRight => {
            painter.line_segment(
                [
                    Pos2::new(c.x - r * 0.3, c.y - r * 0.6),
                    Pos2::new(c.x + r * 0.35, c.y),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + r * 0.35, c.y),
                    Pos2::new(c.x - r * 0.3, c.y + r * 0.6),
                ],
                st,
            );
        }
        UiIcon::ChevronDown => {
            painter.line_segment(
                [
                    Pos2::new(c.x - r * 0.6, c.y - r * 0.25),
                    Pos2::new(c.x, c.y + r * 0.35),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x, c.y + r * 0.35),
                    Pos2::new(c.x + r * 0.6, c.y - r * 0.25),
                ],
                st,
            );
        }
        UiIcon::Search => {
            let lens = Pos2::new(c.x - r * 0.18, c.y - r * 0.18);
            painter.circle_stroke(lens, r * 0.62, st);
            painter.line_segment(
                [
                    Pos2::new(lens.x + r * 0.45, lens.y + r * 0.45),
                    Pos2::new(c.x + r * 0.88, c.y + r * 0.88),
                ],
                st,
            );
        }
        UiIcon::NewCircle => {
            painter.circle_stroke(c, r * 0.95, st);
            painter.line_segment(
                [
                    Pos2::new(c.x - r * 0.48, c.y),
                    Pos2::new(c.x + r * 0.48, c.y),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x, c.y - r * 0.48),
                    Pos2::new(c.x, c.y + r * 0.48),
                ],
                st,
            );
        }
        UiIcon::Cut => {
            painter.circle_stroke(Pos2::new(c.x - r * 0.45, c.y + r * 0.48), r * 0.32, st);
            painter.circle_stroke(Pos2::new(c.x + r * 0.45, c.y + r * 0.48), r * 0.32, st);
            painter.line_segment(
                [
                    Pos2::new(c.x - r * 0.26, c.y + r * 0.22),
                    Pos2::new(c.x + r * 0.52, c.y - r * 0.82),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + r * 0.26, c.y + r * 0.22),
                    Pos2::new(c.x - r * 0.52, c.y - r * 0.82),
                ],
                st,
            );
        }
        UiIcon::Copy => {
            let back = Rect::from_min_size(
                Pos2::new(c.x - r * 0.72, c.y - r * 0.82),
                Vec2::new(r * 1.10, r * 1.32),
            );
            let front = Rect::from_min_size(
                Pos2::new(c.x - r * 0.32, c.y - r * 0.44),
                Vec2::new(r * 1.10, r * 1.32),
            );
            painter.rect_stroke(back, CornerRadius::same(1), st, StrokeKind::Inside);
            painter.rect_stroke(front, CornerRadius::same(1), st, StrokeKind::Inside);
        }
        UiIcon::Paste => {
            let board =
                Rect::from_center_size(c + Vec2::new(0.0, r * 0.1), Vec2::new(r * 1.36, r * 1.62));
            painter.rect_stroke(board, CornerRadius::same(1), st, StrokeKind::Inside);
            let clip =
                Rect::from_center_size(Pos2::new(c.x, board.top()), Vec2::new(r * 0.72, r * 0.36));
            painter.rect_filled(clip, CornerRadius::same(1), color);
        }
        UiIcon::Rename => {
            // I-beam + small box
            let b = Rect::from_center_size(c, Vec2::new(r * 1.75, r * 1.05));
            painter.rect_stroke(b, CornerRadius::same(1), st, StrokeKind::Inside);
            let ix = c.x - r * 0.22;
            painter.line_segment(
                [
                    Pos2::new(ix, b.top() - r * 0.24),
                    Pos2::new(ix, b.bottom() + r * 0.24),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(ix - r * 0.22, b.top() - r * 0.24),
                    Pos2::new(ix + r * 0.22, b.top() - r * 0.24),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(ix - r * 0.22, b.bottom() + r * 0.24),
                    Pos2::new(ix + r * 0.22, b.bottom() + r * 0.24),
                ],
                st,
            );
        }
        UiIcon::CopyPath => {
            let a = Rect::from_center_size(
                c + Vec2::new(-r * 0.28, r * 0.20),
                Vec2::new(r * 0.90, r * 0.62),
            );
            let b = Rect::from_center_size(
                c + Vec2::new(r * 0.28, -r * 0.20),
                Vec2::new(r * 0.90, r * 0.62),
            );
            painter.rect_stroke(a, CornerRadius::same(2), st, StrokeKind::Inside);
            painter.rect_stroke(b, CornerRadius::same(2), st, StrokeKind::Inside);
        }
        UiIcon::Trash => {
            painter.line_segment(
                [
                    Pos2::new(c.x - r * 0.80, c.y - r * 0.56),
                    Pos2::new(c.x + r * 0.80, c.y - r * 0.56),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x - r * 0.28, c.y - r * 0.82),
                    Pos2::new(c.x + r * 0.28, c.y - r * 0.82),
                ],
                st,
            );
            let bin = Rect::from_min_max(
                Pos2::new(c.x - r * 0.58, c.y - r * 0.54),
                Pos2::new(c.x + r * 0.58, c.y + r * 0.82),
            );
            painter.rect_stroke(bin, CornerRadius::same(1), st, StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(c.x - r * 0.18, bin.top() + 2.0),
                    Pos2::new(c.x - r * 0.18, bin.bottom() - 2.0),
                ],
                thin,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + r * 0.18, bin.top() + 2.0),
                    Pos2::new(c.x + r * 0.18, bin.bottom() - 2.0),
                ],
                thin,
            );
        }
        UiIcon::Sort => {
            // Up & down arrows side by side
            let lx = c.x - r * 0.36;
            let rx = c.x + r * 0.36;
            painter.line_segment(
                [Pos2::new(lx, c.y - r * 0.72), Pos2::new(lx, c.y + r * 0.72)],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(lx, c.y - r * 0.72),
                    Pos2::new(lx - r * 0.32, c.y - r * 0.35),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(lx, c.y - r * 0.72),
                    Pos2::new(lx + r * 0.32, c.y - r * 0.35),
                ],
                st,
            );
            painter.line_segment(
                [Pos2::new(rx, c.y - r * 0.72), Pos2::new(rx, c.y + r * 0.72)],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(rx, c.y + r * 0.72),
                    Pos2::new(rx - r * 0.32, c.y + r * 0.35),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(rx, c.y + r * 0.72),
                    Pos2::new(rx + r * 0.32, c.y + r * 0.35),
                ],
                st,
            );
        }
        UiIcon::ViewDetails => {
            for dy in [-0.55f32, 0.0, 0.55] {
                let y = c.y + r * dy;
                painter.line_segment(
                    [Pos2::new(c.x - r * 0.85, y), Pos2::new(c.x + r * 0.85, y)],
                    st,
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
                let cell = Rect::from_center_size(c + Vec2::new(r * dx, r * dy), Vec2::splat(sz));
                painter.rect_stroke(cell, CornerRadius::same(1), st, StrokeKind::Inside);
            }
        }
        UiIcon::MoreDots => {
            for dx in [-0.62f32, 0.0, 0.62] {
                painter.circle_filled(Pos2::new(c.x + r * dx, c.y), (r * 0.16).max(1.2), color);
            }
        }
        UiIcon::DualPane => {
            let b = Rect::from_center_size(c, Vec2::new(r * 1.85, r * 1.40));
            painter.rect_stroke(b, CornerRadius::same(2), st, StrokeKind::Inside);
            painter.line_segment([Pos2::new(c.x, b.top()), Pos2::new(c.x, b.bottom())], st);
        }
        UiIcon::PreviewPane => {
            let b = Rect::from_center_size(c, Vec2::new(r * 1.85, r * 1.40));
            painter.rect_stroke(b, CornerRadius::same(2), st, StrokeKind::Inside);
            let split = b.right() - b.width() * 0.36;
            painter.line_segment(
                [Pos2::new(split, b.top()), Pos2::new(split, b.bottom())],
                st,
            );
            let right_area = Rect::from_min_max(Pos2::new(split, b.top()), b.max);
            painter.rect_filled(
                right_area.shrink(1.0),
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 40),
            );
        }
        UiIcon::CommandPalette => {
            painter.line_segment(
                [
                    Pos2::new(c.x - r * 0.62, c.y - r * 0.50),
                    Pos2::new(c.x - r * 0.08, c.y),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x - r * 0.08, c.y),
                    Pos2::new(c.x - r * 0.62, c.y + r * 0.50),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + r * 0.12, c.y + r * 0.45),
                    Pos2::new(c.x + r * 0.78, c.y + r * 0.45),
                ],
                st,
            );
        }
        UiIcon::Check => {
            painter.line_segment(
                [
                    Pos2::new(c.x - r * 0.68, c.y + r * 0.06),
                    Pos2::new(c.x - r * 0.16, c.y + r * 0.58),
                ],
                st,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x - r * 0.16, c.y + r * 0.58),
                    Pos2::new(c.x + r * 0.72, c.y - r * 0.48),
                ],
                st,
            );
        }
        UiIcon::Sun => {
            painter.circle_stroke(c, r * 0.42, st);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                painter.line_segment(
                    [
                        Pos2::new(c.x + a.cos() * r * 0.66, c.y + a.sin() * r * 0.66),
                        Pos2::new(c.x + a.cos() * r * 0.95, c.y + a.sin() * r * 0.95),
                    ],
                    st,
                );
            }
        }
        UiIcon::Moon => {
            let mut pts = Vec::with_capacity(14);
            for i in 0..14 {
                let a = 0.55 + i as f32 * (std::f32::consts::TAU * 0.68) / 13.0;
                pts.push(Pos2::new(
                    c.x + a.cos() * r * 0.72,
                    c.y + a.sin() * r * 0.72,
                ));
            }
            painter.add(Shape::line(pts, st));
            let start = Pos2::new(
                c.x + 0.55f32.cos() * r * 0.72,
                c.y + 0.55f32.sin() * r * 0.72,
            );
            let end = Pos2::new(
                c.x + (0.55 + std::f32::consts::TAU * 0.68).cos() * r * 0.72,
                c.y + (0.55 + std::f32::consts::TAU * 0.68).sin() * r * 0.72,
            );
            let ctrl = Pos2::new(c.x + r * 0.08, c.y - r * 0.08);
            painter.add(Shape::line(vec![start, ctrl, end], st));
        }
    }
}

/// Loads the official RDir application logo (64×64 RGBA PNG) for the taskbar and Alt+Tab switcher.
pub fn build_app_icon() -> egui::IconData {
    const ICON_PNG: &[u8] = include_bytes!("../rdir_icon_64.png");
    if let Some(decoded) = rdir_core::decode_png_rgba(ICON_PNG) {
        return egui::IconData {
            rgba: decoded.rgba,
            width: decoded.width as u32,
            height: decoded.height as u32,
        };
    }

    // Minimal fallback if embedded PNG decoding ever failed.
    let size = 32usize;
    let mut rgba = vec![0u8; size * size * 4];
    for px in rgba.as_chunks_mut::<4>().0 {
        px[0] = 33;
        px[1] = 168;
        px[2] = 221;
        px[3] = 255;
    }
    egui::IconData {
        rgba,
        width: size as u32,
        height: size as u32,
    }
}
