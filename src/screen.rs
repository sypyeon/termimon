//! Helpers for screens that take over the whole terminal.

use std::io::{self, Write};
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::Result;
use crate::partner::Partner;
use crate::sprite::{Colours, cells, move_to, paint, push};

/// Switches to the alternate screen; undone on drop.
pub struct FullScreen;

impl FullScreen {
    pub fn enter() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        let guard = FullScreen;
        crossterm::execute!(io::stdout(), terminal::EnterAlternateScreen)?;
        Ok(guard)
    }
}

impl Drop for FullScreen {
    fn drop(&mut self) {
        let _ = crossterm::execute!(io::stdout(), terminal::LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

/// Clears the screen and shows a frame, all at once if the terminal can.
pub fn show_frame(frame: &[u8]) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    stdout.write_all(&[b"\x1b[?2026h\x1b[m\x1b[2J", frame, b"\x1b[?2026l"].concat())?;
    stdout.flush()
}

pub fn text(out: &mut Vec<u8>, (row, col): (u16, u16), text: &str, max_width: u16) {
    move_to(row, col, out);
    push(out, format_args!("{}", fit(text, max_width)));
}

/// Cuts text to a width in cells, marking the cut.
pub fn fit(text: &str, max_width: u16) -> String {
    let max: usize = max_width.into();
    if text.width() <= max {
        return text.to_owned();
    }
    let mut width = 0;
    let mut cut: String = text
        .chars()
        .take_while(|c| {
            width += c.width().unwrap_or(0);
            width < max
        })
        .collect();
    if max > 0 {
        cut.push('…');
    }
    cut
}

/// Draws the partner if that leaves enough rows, and returns the first free
/// one.
pub fn draw_partner(
    partner: &Partner,
    needed: u16,
    (rows, cols): (u16, u16),
    out: &mut Vec<u8>,
) -> u16 {
    let (height, width) = cells(&partner.sprite);
    if rows < height + 2 + needed || cols < width + 4 {
        return 0;
    }
    paint(&partner.sprite, (1, 2), Colours::detect(), out);
    push(out, format_args!("\x1b[m"));
    height + 2
}

/// Draws a still screen and waits for a key, redrawing when resized.
pub fn ask(draw: impl Fn((u16, u16), &mut Vec<u8>)) -> Result<KeyCode> {
    let mut drawn = None;
    loop {
        let size = window_size()?;
        if drawn != Some(size) {
            let mut frame = vec![];
            draw(size, &mut frame);
            show_frame(&frame)?;
            drawn = Some(size);
        }
        if let Some(key) = next_key(Duration::from_millis(100))? {
            return Ok(key);
        }
    }
}

/// The next key pressed within a time. Ctrl-C counts as Esc.
pub fn next_key(wait: Duration) -> Result<Option<KeyCode>> {
    if !event::poll(wait)? {
        return Ok(None);
    }
    Ok(match event::read()? {
        Event::Key(key) if key.kind != KeyEventKind::Release => {
            let control = key.modifiers.contains(KeyModifiers::CONTROL);
            match key.code {
                KeyCode::Char('c') if control => Some(KeyCode::Esc),
                _ if control => None,
                code => Some(code),
            }
        }
        _ => None,
    })
}

/// Rows and columns.
pub fn window_size() -> Result<(u16, u16)> {
    let (cols, rows) = terminal::size()?;
    Ok((rows, cols.max(4)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_names_are_cut_to_fit() {
        assert_eq!(fit("피카츄", 10), "피카츄");
        assert_eq!(fit("피카츄라이츄", 8), "피카츄…");
        assert_eq!(fit("abcdef", 4), "abc…");
    }
}
