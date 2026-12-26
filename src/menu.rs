//! Menus: the partner, some text and a few choices.

use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal;

use crate::Result;
use crate::partner::Partner;
use crate::screen::{show_frame, text};
use crate::sprite::{Colours, cells, paint, push};

/// Lets the user pick one of `items`, starting at `selected`. `None` if they
/// leave instead. Must run inside a `FullScreen`.
pub fn choose(
    partner: &Partner,
    title: &str,
    items: &[&str],
    mut selected: usize,
) -> Result<Option<usize>> {
    loop {
        let key = ask(|size, out| {
            let mut row = draw_partner(partner, size, out);
            for line in title.lines() {
                text(out, (row, 2), line, size.1 - 2);
                row += 1;
            }
            row += 1;
            for (i, item) in items.iter().enumerate() {
                if i == selected {
                    push(out, format_args!("\x1b[7m"));
                }
                text(out, (row, 2), &format!(" {}. {item} ", i + 1), size.1 - 2);
                push(out, format_args!("\x1b[m"));
                row += 1;
            }
            let help = "↑↓ 고르기  Enter 시작  Esc 나가기";
            text(out, (row + 1, 2), help, size.1 - 2);
        })?;
        match key {
            KeyCode::Up => selected = selected.saturating_sub(1),
            KeyCode::Down => selected = (selected + 1).min(items.len() - 1),
            KeyCode::Enter => return Ok(Some(selected)),
            KeyCode::Char(c) => {
                let number = c.to_digit(10).unwrap_or(0) as usize;
                if (1..=items.len()).contains(&number) {
                    return Ok(Some(number - 1));
                }
            }
            KeyCode::Esc => return Ok(None),
            _ => {}
        }
    }
}

/// Draws the partner if there is room and returns the first free row.
pub fn draw_partner(partner: &Partner, (rows, cols): (u16, u16), out: &mut Vec<u8>) -> u16 {
    let (height, width) = cells(&partner.sprite);
    if rows < height + 12 || cols < width + 4 {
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
