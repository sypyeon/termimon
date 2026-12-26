//! Draws a sprite over a live terminal without disturbing what is underneath.

use std::io::Write;
use std::num::NonZeroU16;

use vt100::{Cell, Color};

use crate::pet::Sprite;
use crate::scanner::Scanner;

/// Rows remembered above the screen, so growing the window can bring them back.
const SCROLLBACK: usize = 200;

pub struct Overlay {
    /// What the terminal would show without the sprite.
    shadow: vt100::Parser,
    scanner: Scanner,
    /// Only ever set while the scanner is at a boundary.
    drawn: Option<(Sprite, (u16, u16))>,
    repaint: bool,
}

impl Overlay {
    pub fn new(rows: u16, cols: u16) -> Self {
        Overlay {
            shadow: vt100::Parser::new(at_least_one(rows), at_least_one(cols), SCROLLBACK),
            scanner: Scanner::default(),
            drawn: None,
            repaint: false,
        }
    }

    /// Passes shell output through to the terminal, lifting the sprite first
    /// so it can never scroll away with the text.
    pub fn feed(&mut self, bytes: &[u8], out: &mut Vec<u8>) {
        self.erase(out);
        out.extend_from_slice(bytes);
        self.scanner.feed(bytes);
        self.shadow.process(bytes);
    }

    /// Shows the sprite at a (row, column) cell, or hides it when it would be
    /// in the way.
    pub fn draw(&mut self, sprite: &Sprite, at: (u16, u16), out: &mut Vec<u8>) {
        // Full-screen programs own the whole screen, so leave them alone.
        if !self.scanner.at_boundary() || self.shadow.screen().alternate_screen() {
            return;
        }
        if self.repaint {
            // Terminals disagree on how to reflow text, so start afresh.
            out.extend_from_slice(self.shadow.screen().contents_formatted().as_bytes());
            self.repaint = false;
        }
        if self
            .drawn
            .as_ref()
            .is_some_and(|(s, a)| s == sprite && *a == at)
        {
            return;
        }
        self.erase(out);
        if self.blocked(sprite, at) {
            return;
        }
        paint_sprite(sprite, at, out);
        self.restore_state(out);
        self.drawn = Some((sprite.clone(), at));
    }

    /// Puts back whatever the sprite was covering.
    pub fn erase(&mut self, out: &mut Vec<u8>) {
        let Some((sprite, (row, col))) = self.drawn.take() else {
            return;
        };
        let (height, width) = cells(&sprite);
        for r in row..row + height {
            self.paint_text(r, col, col + width, out);
        }
        self.restore_state(out);
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.shadow.set_size(at_least_one(rows), at_least_one(cols));
        self.drawn = None;
        self.repaint = true;
    }

    /// Whether the sprite does not fit or would cover where the user types.
    fn blocked(&self, sprite: &Sprite, (row, col): (u16, u16)) -> bool {
        let (rows, cols) = self.shadow.screen().size();
        let (height, width) = cells(sprite);
        let (cursor_row, cursor_col) = self.shadow.screen().cursor_position();
        row + height > rows.get()
            || col + width > cols.get()
            || ((row..row + height).contains(&cursor_row) && cursor_col + 1 >= col)
    }

    /// Repaints one row's original cells in the range `from..to`.
    fn paint_text(&self, row: u16, mut from: u16, mut to: u16, out: &mut Vec<u8>) {
        let screen = self.shadow.screen();
        let split = |col| {
            screen
                .cell(row, col)
                .is_some_and(Cell::is_wide_continuation)
        };
        // Covering half of a wide character destroys the other half too.
        if split(from) {
            from -= 1;
        }
        if split(to) {
            to += 1;
        }
        move_to(row, from, out);
        for cell in (from..to).filter_map(|col| screen.cell(row, col)) {
            if cell.is_wide_continuation() {
                continue;
            }
            style(cell, out);
            if cell.has_contents() {
                out.extend_from_slice(cell.contents().as_bytes());
            } else {
                // Erase rather than print a space, which would be copied as text.
                out.extend_from_slice(b"\x1b[X\x1b[C");
            }
        }
    }

    fn restore_state(&self, out: &mut Vec<u8>) {
        let screen = self.shadow.screen();
        out.extend_from_slice(b"\x1b[m");
        out.extend_from_slice(screen.cursor_state_formatted().as_bytes());
        out.extend_from_slice(screen.attributes_formatted().as_bytes());
    }
}

fn at_least_one(v: u16) -> NonZeroU16 {
    NonZeroU16::new(v).unwrap_or(NonZeroU16::MIN)
}

/// Height and width in cells. A cell holds two pixels, one above the other.
fn cells(sprite: &Sprite) -> (u16, u16) {
    let width = sprite.first().map_or(0, Vec::len);
    (sprite.len().div_ceil(2) as u16, width as u16)
}

fn paint_sprite(sprite: &Sprite, (row, col): (u16, u16), out: &mut Vec<u8>) {
    for (r, pair) in sprite.chunks(2).enumerate() {
        for (c, &top) in pair[0].iter().enumerate() {
            let bottom = pair.get(1).and_then(|below| below[c]);
            let (glyph, fg, bg) = match (top, bottom) {
                (None, None) => continue,
                (Some(t), b) => ('▀', t, b),
                (None, Some(b)) => ('▄', b, None),
            };
            move_to(row + r as u16, col + c as u16, out);
            push(out, format_args!("\x1b[0;38;5;{fg}m"));
            if let Some(bg) = bg {
                push(out, format_args!("\x1b[48;5;{bg}m"));
            }
            push(out, format_args!("{glyph}"));
        }
    }
}

fn style(cell: &Cell, out: &mut Vec<u8>) {
    out.extend_from_slice(b"\x1b[0");
    for (on, code) in [
        (cell.bold(), 1),
        (cell.dim(), 2),
        (cell.italic(), 3),
        (cell.underline(), 4),
        (cell.inverse(), 7),
    ] {
        if on {
            push(out, format_args!(";{code}"));
        }
    }
    for (base, colour) in [(38, cell.fgcolor()), (48, cell.bgcolor())] {
        match colour {
            Color::Default => {}
            // The basic colours follow the user's theme in this short form.
            Color::Idx(i @ 0..8) => push(out, format_args!(";{}", base - 8 + i)),
            Color::Idx(i) => push(out, format_args!(";{base};5;{i}")),
            Color::Rgb(r, g, b) => push(out, format_args!(";{base};2;{r};{g};{b}")),
        }
    }
    out.push(b'm');
}

fn move_to(row: u16, col: u16, out: &mut Vec<u8>) {
    push(out, format_args!("\x1b[{};{}H", row + 1, col + 1));
}

fn push(out: &mut Vec<u8>, text: std::fmt::Arguments) {
    out.write_fmt(text).expect("writing to memory cannot fail");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU16;

    const AT: (u16, u16) = (0, 30);

    fn n(v: u16) -> NonZeroU16 {
        NonZeroU16::new(v).unwrap()
    }

    fn term(rows: u16, cols: u16) -> vt100::Parser {
        vt100::Parser::new(n(rows), n(cols), 100)
    }

    fn sprite() -> Sprite {
        vec![vec![Some(1); 6]; 4]
    }

    /// `real` sees what the user's terminal sees; `plain` sees the shell alone.
    struct Rig {
        overlay: Overlay,
        real: vt100::Parser,
        plain: vt100::Parser,
    }

    impl Rig {
        fn new() -> Self {
            Rig {
                overlay: Overlay::new(10, 40),
                real: term(10, 40),
                plain: term(10, 40),
            }
        }
        fn feed(&mut self, s: &[u8]) {
            let mut out = vec![];
            self.overlay.feed(s, &mut out);
            self.real.process(&out);
            self.plain.process(s);
        }
        fn draw_at(&mut self, at: (u16, u16)) -> Vec<u8> {
            let mut out = vec![];
            self.overlay.draw(&sprite(), at, &mut out);
            self.real.process(&out);
            out
        }
        fn draw(&mut self) -> Vec<u8> {
            self.draw_at(AT)
        }
        fn erase(&mut self) {
            let mut out = vec![];
            self.overlay.erase(&mut out);
            self.real.process(&out);
        }
        fn visible(&self) -> bool {
            self.real.screen().contents().contains('▀')
        }
        fn assert_untouched(&self) {
            assert_eq!(
                self.real.screen().state_formatted(),
                self.plain.screen().state_formatted()
            );
        }
    }

    #[test]
    fn draw_shows_sprite_and_keeps_cursor_and_colours() {
        let mut r = Rig::new();
        r.feed(b"\r\n\r\n\r\n$ \x1b[1;32mls");
        r.draw();
        assert!(r.visible());
        let (real, plain) = (r.real.screen(), r.plain.screen());
        assert_eq!(real.cursor_position(), plain.cursor_position());
        assert_eq!(real.attributes_formatted(), plain.attributes_formatted());
        assert_eq!(real.hide_cursor(), plain.hide_cursor());
    }

    #[test]
    fn erase_restores_colours_and_wide_characters() {
        let line = "\x1b[44;33m가나다라마바사아자차카타파하가나다라마바\x1b[m\r\n";
        // Both alignments, so the sprite's edges split a character in one.
        for shift in ["", "x"] {
            for col in [29, 30] {
                let mut r = Rig::new();
                for _ in 0..6 {
                    r.feed(format!("{shift}{line}").as_bytes());
                }
                r.draw_at((0, col));
                assert!(r.visible());
                r.erase();
                r.assert_untouched();
            }
        }
    }

    #[test]
    fn scrolling_output_does_not_drag_the_sprite() {
        let mut r = Rig::new();
        for i in 0..50 {
            r.feed(format!("줄 {i} some text that is long enough\r\n").as_bytes());
            r.draw_at((0, 28 + i % 5));
        }
        assert!(r.visible());
        r.erase();
        r.assert_untouched();
        r.real.screen_mut().set_scrollback(100);
        assert!(!r.visible(), "sprite leaked into scrollback");
    }

    #[test]
    fn moving_leaves_no_trail() {
        let mut r = Rig::new();
        r.feed(b"\r\n\r\n\r\n\r\n");
        for col in [30, 31, 32, 31, 25] {
            r.draw_at((0, col));
        }
        r.erase();
        r.assert_untouched();
    }

    #[test]
    fn output_cut_mid_character_or_sequence_survives() {
        let text = "\x1b[31m한글\x1b[0m \x1b]0;제목\x07끝\r\n".repeat(8);
        let mut r = Rig::new();
        for b in text.as_bytes() {
            r.feed(&[*b]);
            r.draw();
        }
        r.erase();
        r.assert_untouched();
    }

    #[test]
    fn cursor_waiting_to_wrap_still_wraps() {
        let mut r = Rig::new();
        r.feed(b"\r\n\r\n\r\n\r\n");
        r.feed(&[b'x'; 40]);
        r.draw();
        assert!(r.visible());
        r.feed(b"y");
        r.assert_untouched();
    }

    #[test]
    fn hides_in_full_screen_programs() {
        let mut r = Rig::new();
        r.feed(b"\r\n\r\n\r\n\r\n");
        r.draw();
        r.feed(b"\x1b[?1049h");
        assert!(r.draw().is_empty());
        r.feed(b"\x1b[?1049l");
        r.draw();
        assert!(r.visible());
    }

    #[test]
    fn steps_aside_when_the_cursor_reaches_it() {
        let mut r = Rig::new();
        r.feed(b"\x1b[2;1H");
        r.draw();
        assert!(r.visible());
        r.feed(b"\x1b[2;33H");
        r.draw();
        assert!(!r.visible());
        r.assert_untouched();
    }

    #[test]
    fn unchanged_picture_writes_nothing() {
        let mut r = Rig::new();
        r.feed(b"\r\n\r\n\r\n\r\n");
        assert!(!r.draw().is_empty());
        assert!(r.draw().is_empty());
    }

    #[test]
    fn does_not_draw_outside_the_screen() {
        let mut r = Rig::new();
        r.feed(b"\r\n\r\n\r\n\r\n");
        assert!(r.draw_at((0, 36)).is_empty());
        assert!(r.draw_at((9, 0)).is_empty());
    }

    #[test]
    fn resize_repaints_a_clean_screen() {
        for (rows, cols) in [(6, 30), (20, 60), (1, 1)] {
            let mut r = Rig::new();
            for i in 0..9 {
                r.feed(format!("line {i}\r\n").as_bytes());
            }
            r.draw();
            r.overlay.resize(rows, cols);
            r.real.set_size(n(rows), n(cols));
            r.plain.set_size(n(rows), n(cols));
            r.draw_at((0, 0));
            r.erase();
            r.assert_untouched();
        }
    }

    #[test]
    fn resize_waits_for_a_sequence_to_finish() {
        let mut r = Rig::new();
        r.feed(b"hello\r\n\x1b[3");
        r.overlay.resize(12, 50);
        r.real.set_size(n(12), n(50));
        r.plain.set_size(n(12), n(50));
        assert!(r.draw().is_empty());
        r.feed(b"1mred");
        r.draw_at((5, 20));
        assert!(r.visible());
        r.erase();
        r.assert_untouched();
    }
}
