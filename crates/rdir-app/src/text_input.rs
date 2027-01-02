use std::time::Instant;

use crate::d2d::D2dRenderer;
use crate::geom::{Modifiers, Pt, Rect, TextAlign, TextStyle};
use crate::theme::Palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextInputId {
    #[default]
    None,
    AddressBar,
    SearchBox,
    InlineRename,
    CommandPalette,
    DialogInput,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKeyOutcome {
    Ignored,
    Moved,
    Changed,
    Submit,
    Cancel,
}

const MAX_TEXT_INPUT_CHARS: usize = 4_096;
const MAX_TEXT_UNDO: usize = 64;

#[derive(Debug, Clone)]
pub struct TextInputState {
    pub text: String,
    pub cursor: usize, // UTF-8 byte boundary
    pub anchor: usize, // UTF-8 byte boundary
    pub scroll_x: f32,
    pub caret_reset_at: Instant,
    undo_stack: Vec<(String, usize, usize)>,
    redo_stack: Vec<(String, usize, usize)>,
}

impl Default for TextInputState {
    fn default() -> Self {
        Self::new(String::new())
    }
}

impl TextInputState {
    pub fn new(text: String) -> Self {
        let end = text.len();
        Self {
            text,
            cursor: end,
            anchor: end,
            scroll_x: 0.0,
            caret_reset_at: Instant::now(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn set_text(&mut self, text: String) {
        let end = text.len();
        self.text = text;
        self.cursor = end;
        self.anchor = end;
        self.scroll_x = 0.0;
        self.caret_reset_at = Instant::now();
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    fn push_undo(&mut self) {
        if self.undo_stack.len() >= MAX_TEXT_UNDO {
            self.undo_stack.remove(0);
        }
        self.undo_stack
            .push((self.text.clone(), self.cursor, self.anchor));
        self.redo_stack.clear();
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
        self.caret_reset_at = Instant::now();
    }

    pub fn select_stem(&mut self, is_dir: bool) {
        self.anchor = 0;
        if is_dir {
            self.cursor = self.text.len();
        } else if let Some(dot) = self.text.rfind('.') {
            if dot == 0 {
                self.cursor = self.text.len();
            } else {
                self.cursor = dot;
            }
        } else {
            self.cursor = self.text.len();
        }
        self.scroll_x = 0.0;
        self.caret_reset_at = Instant::now();
    }

    pub fn selected_range(&self) -> Option<(usize, usize)> {
        if self.cursor == self.anchor {
            None
        } else {
            Some((self.anchor.min(self.cursor), self.anchor.max(self.cursor)))
        }
    }

    fn clamp_boundary(&self, idx: usize) -> usize {
        let mut i = idx.min(self.text.len());
        while i > 0 && !self.text.is_char_boundary(i) {
            i -= 1;
        }
        i
    }

    fn delete_selection(&mut self) -> bool {
        if let Some((lo, hi)) = self.selected_range() {
            let lo = self.clamp_boundary(lo);
            let hi = self.clamp_boundary(hi);
            self.text.replace_range(lo..hi, "");
            self.cursor = lo;
            self.anchor = lo;
            return true;
        }
        false
    }

    pub fn insert_str(&mut self, s: &str) {
        let mut cleaned = String::with_capacity(s.len().min(MAX_TEXT_INPUT_CHARS * 4));
        let mut prev_cr = false;
        for ch in s.chars() {
            if ch == '\r' {
                cleaned.push(' ');
                prev_cr = true;
            } else if ch == '\n' {
                if !prev_cr {
                    cleaned.push(' ');
                }
                prev_cr = false;
            } else if ch == '\t' {
                cleaned.push(' ');
                prev_cr = false;
            } else if !ch.is_control() {
                cleaned.push(ch);
                prev_cr = false;
            } else {
                prev_cr = false;
            }
        }
        if cleaned.is_empty() && self.selected_range().is_none() {
            return;
        }
        self.push_undo();
        self.delete_selection();
        let cur_chars = self.text.chars().count();
        let allow = MAX_TEXT_INPUT_CHARS.saturating_sub(cur_chars);
        let to_insert: String = cleaned.chars().take(allow).collect();
        if to_insert.is_empty() {
            return;
        }
        let pos = self.clamp_boundary(self.cursor);
        self.text.insert_str(pos, &to_insert);
        let next = pos + to_insert.len();
        self.cursor = next;
        self.anchor = next;
        self.caret_reset_at = Instant::now();
    }

    fn prev_char(&self, idx: usize) -> usize {
        let idx = self.clamp_boundary(idx);
        self.text[..idx]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    fn next_char(&self, idx: usize) -> usize {
        let idx = self.clamp_boundary(idx);
        self.text[idx..]
            .chars()
            .next()
            .map(|c| idx + c.len_utf8())
            .unwrap_or(self.text.len())
    }

    fn prev_word(&self, idx: usize) -> usize {
        let mut i = self.clamp_boundary(idx);
        while i > 0 {
            let p = self.prev_char(i);
            let ch = self.text[p..i].chars().next().unwrap_or(' ');
            if !ch.is_whitespace() && ch != '\\' && ch != '/' {
                break;
            }
            i = p;
        }
        while i > 0 {
            let p = self.prev_char(i);
            let ch = self.text[p..i].chars().next().unwrap_or(' ');
            if ch.is_whitespace() || ch == '\\' || ch == '/' {
                break;
            }
            i = p;
        }
        i
    }

    fn next_word(&self, idx: usize) -> usize {
        let mut i = self.clamp_boundary(idx);
        while i < self.text.len() {
            let n = self.next_char(i);
            let ch = self.text[i..n].chars().next().unwrap_or(' ');
            if ch.is_whitespace() || ch == '\\' || ch == '/' {
                break;
            }
            i = n;
        }
        while i < self.text.len() {
            let n = self.next_char(i);
            let ch = self.text[i..n].chars().next().unwrap_or(' ');
            if !ch.is_whitespace() && ch != '\\' && ch != '/' {
                break;
            }
            i = n;
        }
        i
    }

    pub fn handle_char(&mut self, ch: char) -> TextKeyOutcome {
        if ch.is_control() {
            return TextKeyOutcome::Ignored;
        }
        let mut buf = [0u8; 4];
        self.insert_str(ch.encode_utf8(&mut buf));
        TextKeyOutcome::Changed
    }

    pub fn handle_key(&mut self, vk: u16, mods: Modifiers) -> TextKeyOutcome {
        const VK_BACK: u16 = 0x08;
        const VK_RETURN: u16 = 0x0D;
        const VK_ESCAPE: u16 = 0x1B;
        const VK_END: u16 = 0x23;
        const VK_HOME: u16 = 0x24;
        const VK_LEFT: u16 = 0x25;
        const VK_RIGHT: u16 = 0x27;
        const VK_DELETE: u16 = 0x2E;
        const VK_A: u16 = 0x41;
        const VK_C: u16 = 0x43;
        const VK_V: u16 = 0x56;
        const VK_X: u16 = 0x58;
        const VK_Y: u16 = 0x59;
        const VK_Z: u16 = 0x5A;

        self.caret_reset_at = Instant::now();

        if mods.ctrl && !mods.alt {
            match vk {
                VK_A => {
                    self.select_all();
                    return TextKeyOutcome::Moved;
                }
                VK_C => {
                    if let Some((lo, hi)) = self.selected_range() {
                        let lo = self.clamp_boundary(lo);
                        let hi = self.clamp_boundary(hi);
                        let _ = rdir_core::set_clipboard_text(&self.text[lo..hi]);
                    }
                    return TextKeyOutcome::Moved;
                }
                VK_X => {
                    if let Some((lo, hi)) = self.selected_range() {
                        let lo = self.clamp_boundary(lo);
                        let hi = self.clamp_boundary(hi);
                        let _ = rdir_core::set_clipboard_text(&self.text[lo..hi]);
                        self.push_undo();
                        self.delete_selection();
                        return TextKeyOutcome::Changed;
                    }
                    return TextKeyOutcome::Ignored;
                }
                VK_V => {
                    if let Some(clip) = rdir_core::get_clipboard_text() {
                        self.insert_str(&clip);
                        return TextKeyOutcome::Changed;
                    }
                    return TextKeyOutcome::Ignored;
                }
                VK_Z if !mods.shift => {
                    if let Some((t, c, a)) = self.undo_stack.pop() {
                        self.redo_stack
                            .push((self.text.clone(), self.cursor, self.anchor));
                        self.text = t;
                        self.cursor = self.clamp_boundary(c);
                        self.anchor = self.clamp_boundary(a);
                        return TextKeyOutcome::Changed;
                    }
                    return TextKeyOutcome::Ignored;
                }
                VK_Y | VK_Z => {
                    if let Some((t, c, a)) = self.redo_stack.pop() {
                        self.undo_stack
                            .push((self.text.clone(), self.cursor, self.anchor));
                        self.text = t;
                        self.cursor = self.clamp_boundary(c);
                        self.anchor = self.clamp_boundary(a);
                        return TextKeyOutcome::Changed;
                    }
                    return TextKeyOutcome::Ignored;
                }
                _ => {}
            }
        }

        match vk {
            VK_RETURN => TextKeyOutcome::Submit,
            VK_ESCAPE => TextKeyOutcome::Cancel,
            VK_LEFT => {
                let next = if !mods.shift && self.selected_range().is_some() {
                    self.anchor.min(self.cursor)
                } else if mods.ctrl {
                    self.prev_word(self.cursor)
                } else {
                    self.prev_char(self.cursor)
                };
                self.cursor = next;
                if !mods.shift {
                    self.anchor = next;
                }
                TextKeyOutcome::Moved
            }
            VK_RIGHT => {
                let next = if !mods.shift && self.selected_range().is_some() {
                    self.anchor.max(self.cursor)
                } else if mods.ctrl {
                    self.next_word(self.cursor)
                } else {
                    self.next_char(self.cursor)
                };
                self.cursor = next;
                if !mods.shift {
                    self.anchor = next;
                }
                TextKeyOutcome::Moved
            }
            VK_HOME => {
                self.cursor = 0;
                if !mods.shift {
                    self.anchor = 0;
                }
                TextKeyOutcome::Moved
            }
            VK_END => {
                self.cursor = self.text.len();
                if !mods.shift {
                    self.anchor = self.cursor;
                }
                TextKeyOutcome::Moved
            }
            VK_BACK => {
                if self.selected_range().is_some() {
                    self.push_undo();
                    self.delete_selection();
                    return TextKeyOutcome::Changed;
                }
                if self.cursor == 0 {
                    return TextKeyOutcome::Ignored;
                }
                self.push_undo();
                let prev = if mods.ctrl {
                    self.prev_word(self.cursor)
                } else {
                    self.prev_char(self.cursor)
                };
                self.text.replace_range(prev..self.cursor, "");
                self.cursor = prev;
                self.anchor = prev;
                TextKeyOutcome::Changed
            }
            VK_DELETE => {
                if self.selected_range().is_some() {
                    self.push_undo();
                    self.delete_selection();
                    return TextKeyOutcome::Changed;
                }
                if self.cursor >= self.text.len() {
                    return TextKeyOutcome::Ignored;
                }
                self.push_undo();
                let next = if mods.ctrl {
                    self.next_word(self.cursor)
                } else {
                    self.next_char(self.cursor)
                };
                self.text.replace_range(self.cursor..next, "");
                TextKeyOutcome::Changed
            }
            _ => TextKeyOutcome::Ignored,
        }
    }

    pub fn handle_mouse_down(
        &mut self,
        d2d: &D2dRenderer,
        rect: Rect,
        pt: Pt,
        shift: bool,
        style: TextStyle,
    ) {
        let rel_x = (pt.x - rect.l) + self.scroll_x;
        let idx = d2d.hit_test_text(&self.text, style, rel_x);
        self.cursor = idx;
        if !shift {
            self.anchor = idx;
        }
        self.caret_reset_at = Instant::now();
    }

    pub fn handle_mouse_drag(&mut self, d2d: &D2dRenderer, rect: Rect, pt: Pt, style: TextStyle) {
        let rel_x = (pt.x - rect.l) + self.scroll_x;
        self.cursor = d2d.hit_test_text(&self.text, style, rel_x);
        self.caret_reset_at = Instant::now();
    }

    pub fn ensure_caret_visible(&mut self, d2d: &D2dRenderer, inner_w: f32, style: TextStyle) {
        if inner_w <= 4.0 {
            return;
        }
        let cx = d2d.measure_caret_x(&self.text, style, self.cursor);
        let pad = 6.0;
        if cx < self.scroll_x + pad {
            self.scroll_x = (cx - pad).max(0.0);
        } else if cx > self.scroll_x + inner_w - pad {
            self.scroll_x = (cx - inner_w + pad).max(0.0);
        }
    }

    pub fn caret_visible(&self) -> bool {
        (self.caret_reset_at.elapsed().as_millis() / 530).is_multiple_of(2)
    }
}

pub fn paint_text_input(
    d2d: &D2dRenderer,
    rect: Rect,
    state: &mut TextInputState,
    placeholder: &str,
    focused: bool,
    style: TextStyle,
    p: &Palette,
) {
    let inner = rect.shrink2(4.0, 1.0);
    if focused {
        state.ensure_caret_visible(d2d, inner.width(), style);
    } else {
        state.scroll_x = 0.0;
    }
    let scroll = state.scroll_x.round();

    d2d.push_clip(inner);

    if state.text.is_empty() && !placeholder.is_empty() {
        d2d.draw_text(inner, placeholder, style, TextAlign::Left, p.text_muted);
    } else {
        if focused {
            if let Some((lo, hi)) = state.selected_range() {
                let x0 = inner.l + d2d.measure_caret_x(&state.text, style, lo) - scroll;
                let x1 = inner.l + d2d.measure_caret_x(&state.text, style, hi) - scroll;
                let sel_rect = Rect::from_min_max(x0, inner.t + 1.0, x1, inner.b - 1.0);
                d2d.fill_rect(sel_rect, p.bg_row_selected);
            }
        }
        d2d.draw_text_no_trim(
            Pt::new(inner.l - scroll, inner.t),
            inner.height(),
            &state.text,
            style,
            p.text_primary,
        );
    }

    if focused && state.caret_visible() {
        let cx = (inner.l + d2d.measure_caret_x(&state.text, style, state.cursor) - scroll).round()
            + 0.5;
        let cy0 = (inner.center().y - 7.5).round();
        let cy1 = (inner.center().y + 7.5).round();
        d2d.line(Pt::new(cx, cy0), Pt::new(cx, cy1), p.text_primary, 1.0);
    }

    d2d.pop_clip();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_stem_handles_normal_dotfile_and_dir() {
        let mut s = TextInputState::new(String::from("report.pdf"));
        s.select_stem(false);
        assert_eq!(s.selected_range(), Some((0, 6)));

        s.set_text(String::from("archive.tar.gz"));
        s.select_stem(false);
        assert_eq!(s.selected_range(), Some((0, 11)));

        s.set_text(String::from(".gitignore"));
        s.select_stem(false);
        assert_eq!(s.selected_range(), Some((0, 10)));

        s.set_text(String::from("v1.0.folder"));
        s.select_stem(true);
        assert_eq!(s.selected_range(), Some((0, 11)));
    }

    #[test]
    fn insert_and_backspace_utf8_safe() {
        let mut s = TextInputState::new(String::from("héllo"));
        s.select_all();
        s.insert_str("dünia");
        assert_eq!(s.text, "dünia");
        assert_eq!(
            s.handle_key(0x08, Modifiers::default()),
            TextKeyOutcome::Changed
        );
        assert_eq!(s.text, "düni");
        s.handle_key(0x25, Modifiers::default()); // Left
        s.handle_key(0x2E, Modifiers::default()); // Delete
        assert_eq!(s.text, "dün");
    }

    #[test]
    fn paste_caps_length_replaces_newlines_and_supports_undo_redo() {
        let mut s = TextInputState::new(String::new());
        s.insert_str("line1\r\nline2\tline3\nline4");
        assert_eq!(s.text, "line1 line2 line3 line4");

        let ctrl = Modifiers {
            ctrl: true,
            shift: false,
            alt: false,
        };
        assert_eq!(s.handle_key(0x5A, ctrl), TextKeyOutcome::Changed); // Ctrl+Z
        assert_eq!(s.text, "");
        assert_eq!(s.handle_key(0x59, ctrl), TextKeyOutcome::Changed); // Ctrl+Y
        assert_eq!(s.text, "line1 line2 line3 line4");

        let huge = "a".repeat(MAX_TEXT_INPUT_CHARS + 500);
        s.set_text(String::new());
        s.insert_str(&huge);
        assert_eq!(s.text.chars().count(), MAX_TEXT_INPUT_CHARS);
    }
}
