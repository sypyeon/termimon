//! Helpers for screens that take over the whole terminal.

use std::io::{self, Write};

use crossterm::terminal;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::sprite::{move_to, push};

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
