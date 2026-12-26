//! Draws a sprite over a live terminal without disturbing what is underneath.

use std::collections::HashSet;
use std::num::NonZeroU16;

use unicode_width::UnicodeWidthStr;
use vt100::{Cell, Color};

use crate::graphics;
use crate::look::Look;
use crate::scanner::Scanner;
use crate::sprite::{Colours, move_to, paint, push};

/// Rows remembered above the screen, so growing the window can bring them back.
const SCROLLBACK: usize = 200;

pub struct Overlay {
    /// What the terminal would show without the sprite.
    shadow: vt100::Parser,
    scanner: Scanner,
    /// Only ever set while the scanner is at a boundary.
    drawn: Option<Scene>,
    repaint: bool,
    colours: Colours,
    /// Pictures the terminal has been given, by id.
    uploaded: HashSet<u32>,
}

impl Overlay {
    pub fn new(rows: u16, cols: u16, colours: Colours) -> Self {
        Overlay {
            shadow: vt100::Parser::new(at_least_one(rows), at_least_one(cols), SCROLLBACK),
            scanner: Scanner::default(),
            drawn: None,
            repaint: false,
            colours,
            uploaded: HashSet::new(),
        }
    }

    /// Passes shell output through to the terminal, lifting the sprite first
    /// so it can never scroll away with the text.
    pub fn feed(&mut self, bytes: &[u8], out: &mut Vec<u8>) {
        self.erase(out);
        out.extend_from_slice(bytes);
        self.scanner.feed(bytes);
        self.shadow.process(bytes);
        // These may have removed our pictures: a reset, clearing the screen,
        // or another program's picture command.
        let risky: [&[u8]; 4] = [b"\x1bc", b"\x1b[2J", b"\x1b[3J", b"\x1b_G"];
        if risky.iter().any(|part| contains(bytes, part)) {
            self.uploaded.clear();
        }
    }

    /// Shows the sprite at a (row, column) cell with an optional label below,
    /// or hides whatever would be in the way.
    pub fn draw(&mut self, look: &Look, at: (u16, u16), label: Option<&str>, out: &mut Vec<u8>) {
        // Full-screen programs own the whole screen, so leave them alone.
        if !self.scanner.at_boundary() || self.shadow.screen().alternate_screen() {
            return;
        }
        if self.repaint {
            // Terminals disagree on how to reflow text, so start afresh.
            out.extend_from_slice(self.shadow.screen().contents_formatted().as_bytes());
            // Pictures may survive that.
            for &id in &self.uploaded {
                graphics::forget(id, out);
            }
            self.uploaded.clear();
            self.repaint = false;
        }
        let cols = self.shadow.screen().size().1.get();
        let scene = [label, None]
            .into_iter()
            .map(|label| Scene::new(look, at, label, cols))
            .find(|scene| !self.blocked(scene.area()));
        if scene == self.drawn {
            return;
        }
        self.erase(out);
        if let Some(scene) = &scene {
            match &scene.look {
                Look::Text(sprite) => paint(sprite, scene.at, self.colours, out),
                Look::Image(canvas) => {
                    if self.uploaded.insert(canvas.id) {
                        canvas.upload(out);
                    }
                    move_to(scene.at.0, scene.at.1, out);
                    canvas.show(out);
                }
            }
            if let Some((text, (row, col))) = &scene.label {
                move_to(*row, *col, out);
                push(out, format_args!("\x1b[0;1;7m{text}"));
            }
            self.restore_state(out);
        }
        self.drawn = scene;
    }

    /// Puts back whatever the sprite was covering.
    pub fn erase(&mut self, out: &mut Vec<u8>) {
        let Some(scene) = self.drawn.take() else {
            return;
        };
        if let Look::Image(canvas) = &scene.look {
            canvas.hide(out);
        }
        let area = scene.area();
        for row in area.top..area.bottom {
            self.paint_text(row, area.left, area.right, out);
        }
        self.restore_state(out);
    }

    /// Leaves the terminal as if nothing had ever been drawn.
    pub fn close(&mut self, out: &mut Vec<u8>) {
        self.erase(out);
        for id in self.uploaded.drain() {
            graphics::forget(id, out);
        }
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.shadow.set_size(at_least_one(rows), at_least_one(cols));
        self.drawn = None;
        self.repaint = true;
    }

    /// Whether an area does not fit or would cover where the user types.
    fn blocked(&self, area: Area) -> bool {
        let (rows, cols) = self.shadow.screen().size();
        let (cursor_row, cursor_col) = self.shadow.screen().cursor_position();
        area.bottom > rows.get()
            || area.right > cols.get()
            || ((area.top..area.bottom).contains(&cursor_row) && cursor_col + 1 >= area.left)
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

/// Something shown on top of the shell.
#[derive(PartialEq)]
struct Scene {
    look: Look,
    at: (u16, u16),
    /// Text and its position.
    label: Option<(String, (u16, u16))>,
}

/// Cells from `top` and `left` up to, but not including, `bottom` and `right`.
#[derive(Clone, Copy)]
struct Area {
    top: u16,
    bottom: u16,
    left: u16,
    right: u16,
}

impl Scene {
    /// Centres the label under the sprite, nudged to stay on the screen.
    fn new(look: &Look, at: (u16, u16), label: Option<&str>, cols: u16) -> Self {
        let (height, width) = look.cells();
        let label = label.map(|text| {
            let text = format!(" {text} ");
            let length = text.width() as u16;
            let centred = (at.1 + width / 2).saturating_sub(length / 2);
            let col = centred.min(cols.saturating_sub(length));
            (text, (at.0 + height, col))
        });
        Scene {
            look: look.clone(),
            at,
            label,
        }
    }

    fn area(&self) -> Area {
        let (height, width) = self.look.cells();
        let mut area = Area {
            top: self.at.0,
            bottom: self.at.0 + height,
            left: self.at.1,
            right: self.at.1 + width,
        };
        if let Some((text, (row, col))) = &self.label {
            area.bottom = row + 1;
            area.left = area.left.min(*col);
            area.right = area.right.max(col + text.width() as u16);
        }
        area
    }
}

fn contains(bytes: &[u8], part: &[u8]) -> bool {
    bytes.windows(part.len()).any(|w| w == part)
}

fn at_least_one(v: u16) -> NonZeroU16 {
    NonZeroU16::new(v).unwrap_or(NonZeroU16::MIN)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::{Canvas, Protocol};
    use std::num::NonZeroU16;
    use std::rc::Rc;

    const AT: (u16, u16) = (0, 30);

    fn n(v: u16) -> NonZeroU16 {
        NonZeroU16::new(v).unwrap()
    }

    fn term(rows: u16, cols: u16) -> vt100::Parser {
        vt100::Parser::new(n(rows), n(cols), 100)
    }

    fn sprite() -> Look {
        Look::Text(vec![vec![Some([1, 2, 3]); 6]; 4])
    }

    fn picture(id: u32, protocol: Protocol) -> Look {
        let img = image::RgbaImage::from_pixel(60, 40, image::Rgba([1, 2, 3, 255]));
        Look::Image(Rc::new(Canvas::new(id, &img, (20, 10), protocol).unwrap()))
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
                overlay: Overlay::new(10, 40, Colours::Full),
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
            self.overlay.draw(&sprite(), at, None, &mut out);
            self.real.process(&out);
            out
        }
        fn draw_label(&mut self, at: (u16, u16), label: &str) {
            let mut out = vec![];
            self.overlay.draw(&sprite(), at, Some(label), &mut out);
            self.real.process(&out);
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
    fn label_appears_below_and_leaves_without_a_trace() {
        for (col, label) in [(30, "+20 EXP"), (33, "레벨 업! Lv.4"), (0, "레벨 업! Lv.4")] {
            let mut r = Rig::new();
            for _ in 0..7 {
                r.feed("가나다라마바사아자차카타파하가나다라마바\r\n".as_bytes());
            }
            r.draw_label((0, col), label);
            let row = r.real.screen().rows(0, 40).nth(2).unwrap();
            assert!(row.contains(label), "{row}");
            r.draw_at((0, col));
            assert!(!r.real.screen().contents().contains(label));
            r.erase();
            r.assert_untouched();
        }
    }

    #[test]
    fn label_also_makes_way_for_the_cursor() {
        let mut r = Rig::new();
        r.feed(b"\x1b[3;38H");
        r.draw_label((0, 30), "+20 EXP");
        assert!(r.visible());
        assert!(!r.real.screen().contents().contains("EXP"));
    }

    #[test]
    fn pictures_leave_no_trace() {
        for protocol in [Protocol::Kitty, Protocol::Sixel] {
            let mut r = Rig::new();
            for i in 0..30 {
                r.feed("가나다라마바사아자차카타파하가나다라마바\r\n".as_bytes());
                let mut out = vec![];
                let look = picture(1 + i % 2, protocol);
                r.overlay.draw(&look, (0, 28), Some("+10 EXP"), &mut out);
                r.real.process(&out);
            }
            r.erase();
            r.assert_untouched();
        }
    }

    #[test]
    fn kitty_pictures_are_uploaded_once_and_removed_at_the_end() {
        let mut overlay = Overlay::new(10, 40, Colours::Full);
        let look = picture(77, Protocol::Kitty);
        let mut step = |text: &[u8]| {
            let mut out = vec![];
            overlay.feed(text, &mut out);
            overlay.draw(&look, AT, None, &mut out);
            String::from_utf8(out).unwrap()
        };
        let first = step(b"\r\n\r\n\r\n\r\n");
        assert!(first.contains("a=t,") && first.contains("a=p,i=77"));
        let second = step(b"x");
        assert!(!second.contains("a=t,"));
        let (hidden, shown) = (second.find("a=d,d=i,i=77"), second.find("a=p,i=77"));
        assert!(hidden.unwrap() < second.find('x').unwrap() && hidden < shown);
        // Uploaded again when it may have been cleared.
        for clearing in [&b"\x1bc"[..], b"\x1b[H\x1b[2J"] {
            assert!(step(clearing).contains("a=t,"));
        }
        let mut out = vec![];
        overlay.close(&mut out);
        assert!(String::from_utf8(out).unwrap().contains("a=d,d=I,i=77"));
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
