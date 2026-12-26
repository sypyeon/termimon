//! `termimon -game`: small games that earn the partner experience.

mod snake;
mod typing;

use std::io::{self, IsTerminal};
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal;

use crate::growth::{self, Earned};
use crate::partner::{self, Partner};
use crate::random::Random;
use crate::screen::{FullScreen, show_frame, text};
use crate::sprite::{Colours, cells, paint, push};
use crate::{NOT_A_TERMINAL, Result};

const FRAME: Duration = Duration::from_millis(20);
/// Starts a new game.
type New = fn() -> Box<dyn Game>;

const MENU: [(&str, New); 3] = [
    ("뱀", || Box::new(snake::Snake::new(Random::from_clock()))),
    ("한글 타자", || {
        Box::new(typing::Typing::korean(Random::from_clock()))
    }),
    ("영어 타자", || {
        Box::new(typing::Typing::english(Random::from_clock()))
    }),
];

trait Game {
    fn key(&mut self, key: KeyCode);
    fn advance(&mut self, elapsed: Duration);
    fn over(&self) -> bool;
    /// Experience earned so far.
    fn exp(&self) -> u64;
    fn summary(&self) -> String;
    /// The smallest (rows, columns) it can be drawn in.
    fn needs(&self) -> (u16, u16);
    fn render(&self, size: (u16, u16), out: &mut Vec<u8>);
}

/// Shows the menu and plays until the user leaves.
pub fn run() -> Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(NOT_A_TERMINAL.into());
    }
    let partner = partner::load(&partner::path()?).ok_or(crate::NO_PARTNER)?;
    let _screen = FullScreen::enter()?;
    let mut selected = 0;
    while let Some(choice) = menu(&partner, selected)? {
        selected = choice;
        loop {
            let mut game = MENU[choice].1();
            play(game.as_mut())?;
            let earned = growth::reward_game(&partner, game.exp())?;
            if !play_again(&partner, &game.summary(), &earned)? {
                break;
            }
        }
    }
    Ok(())
}

fn menu(partner: &Partner, mut selected: usize) -> Result<Option<usize>> {
    loop {
        let key = ask(|size, out| {
            let top = draw_partner(partner, size, out);
            text(out, (top, 2), "무엇을 하고 놀까요?", size.1 - 2);
            for (i, (name, _)) in MENU.iter().enumerate() {
                if i == selected {
                    push(out, format_args!("\x1b[7m"));
                }
                text(
                    out,
                    (top + 2 + i as u16, 2),
                    &format!(" {}. {name} ", i + 1),
                    size.1,
                );
                push(out, format_args!("\x1b[m"));
            }
            let help = "↑↓ 고르기  Enter 시작  Esc 나가기";
            text(out, (top + 3 + MENU.len() as u16, 2), help, size.1 - 2);
        })?;
        match key {
            KeyCode::Up => selected = selected.saturating_sub(1),
            KeyCode::Down => selected = (selected + 1).min(MENU.len() - 1),
            KeyCode::Enter => return Ok(Some(selected)),
            KeyCode::Char(c) => {
                let number = c.to_digit(10).unwrap_or(0) as usize;
                if (1..=MENU.len()).contains(&number) {
                    return Ok(Some(number - 1));
                }
            }
            KeyCode::Esc => return Ok(None),
            _ => {}
        }
    }
}

/// Runs a game until it ends or the user gives up; both keep the score.
fn play(game: &mut dyn Game) -> Result<()> {
    let mut last_frame = vec![];
    let mut before = Instant::now();
    while !game.over() {
        let size = window_size()?;
        let now = Instant::now();
        let fits = size.0 >= game.needs().0 && size.1 >= game.needs().1;
        let mut frame = vec![];
        if fits {
            game.advance(now - before);
            game.render(size, &mut frame);
        } else {
            // Paused meanwhile.
            text(&mut frame, (0, 0), "창을 조금 더 키워 주세요", size.1);
        }
        before = now;
        if frame != last_frame {
            show_frame(&frame)?;
            last_frame = frame;
        }
        match next_key(FRAME)? {
            Some(KeyCode::Esc) => break,
            Some(key) if fits => game.key(key),
            _ => {}
        }
    }
    Ok(())
}

fn play_again(partner: &Partner, summary: &str, earned: &Earned) -> Result<bool> {
    // Keys still being mashed from the game should not close this at once.
    let ready = Instant::now() + Duration::from_millis(600);
    while let Some(left) = ready.checked_duration_since(Instant::now()) {
        next_key(left)?;
    }
    loop {
        let key = ask(|size, out| {
            let top = draw_partner(partner, size, out);
            text(out, (top, 2), summary, size.1 - 2);
            text(out, (top + 1, 2), &earned.describe(), size.1 - 2);
            text(out, (top + 3, 2), "Enter 다시 하기  Esc 메뉴로", size.1 - 2);
        })?;
        match key {
            KeyCode::Enter => return Ok(true),
            KeyCode::Esc => return Ok(false),
            _ => {}
        }
    }
}

/// Draws the partner if there is room and returns the first free row.
fn draw_partner(partner: &Partner, (rows, cols): (u16, u16), out: &mut Vec<u8>) -> u16 {
    let (height, width) = cells(&partner.sprite);
    if rows < height + 10 || cols < width + 4 {
        return 0;
    }
    paint(&partner.sprite, (1, 2), Colours::detect(), out);
    push(out, format_args!("\x1b[m"));
    height + 2
}

/// Draws a still screen and waits for a key, redrawing when resized.
fn ask(draw: impl Fn((u16, u16), &mut Vec<u8>)) -> Result<KeyCode> {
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
fn next_key(wait: Duration) -> Result<Option<KeyCode>> {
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
fn window_size() -> Result<(u16, u16)> {
    let (cols, rows) = terminal::size()?;
    Ok((rows, cols.max(4)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU16;

    #[test]
    fn every_game_draws_inside_the_space_it_asks_for() {
        for (name, new) in MENU {
            let game = new();
            let (rows, cols) = game.needs();
            assert!(rows <= 24 && cols <= 80, "{name} needs too much");
            let n = |v| NonZeroU16::new(v).unwrap();
            let mut t = vt100::Parser::new(n(rows), n(cols), 100);
            let mut out = vec![];
            game.render((rows, cols), &mut out);
            t.process(&out);
            assert!(t.screen().contents().contains("Esc"), "{name}");
            assert_eq!(t.screen().scrollback_len(), 0, "{name}");
        }
    }
}
