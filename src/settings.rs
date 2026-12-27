//! Where and how the pet appears, and the screen to change that.

use std::fs;
use std::io::{self, IsTerminal};
use std::path::PathBuf;

use crossterm::event::KeyCode;
use serde::{Deserialize, Serialize};
use unicode_width::UnicodeWidthStr;

use crate::monsters::write_file;
use crate::partner::{self, Partner};
use crate::screen::{FullScreen, ask, draw_partner, text};
use crate::sprite::push;
use crate::{MARKER, NO_PARTNER, NOT_A_TERMINAL, Result, desktop, growth, startup};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Place {
    #[default]
    Terminal,
    Desktop,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Size {
    Small,
    #[default]
    Medium,
    Large,
}

/// How fast monsters grow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Speed {
    Slow,
    #[default]
    Normal,
    Fast,
}

impl Speed {
    /// Experience compared to normal.
    pub fn percent(self) -> u64 {
        match self {
            Speed::Slow => 50,
            Speed::Normal => 100,
            Speed::Fast => 300,
        }
    }
}

impl Size {
    /// Largest height and width of a real picture in a terminal, in cells.
    pub fn cells(self) -> (u32, u32) {
        match self {
            Size::Small => (5, 10),
            Size::Medium => (8, 16),
            Size::Large => (12, 24),
        }
    }

    /// Longest side when drawn with characters, in pixels. Those are as wide
    /// as a cell, so anything recognisable needs more room.
    pub fn blocks(self) -> u32 {
        match self {
            Size::Small => 16,
            Size::Medium => 24,
            Size::Large => 32,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub place: Place,
    pub size: Size,
    pub visible: bool,
    /// Whether every new terminal starts termimon.
    pub automatic: bool,
    pub speed: Speed,
    /// Allows changing levels at will, to try things out.
    pub developer: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            place: Place::default(),
            size: Size::default(),
            visible: true,
            automatic: false,
            speed: Speed::default(),
            developer: false,
        }
    }
}

/// The saved settings, or the usual ones if there are none.
pub fn load() -> Settings {
    let read = || -> Result<Settings> { Ok(serde_json::from_slice(&fs::read(path()?)?)?) };
    read().unwrap_or_else(|_| Settings {
        // How earlier versions remembered `termimon -pet off`.
        visible: !partner::folder().is_ok_and(|f| f.join("pet-off").exists()),
        ..Settings::default()
    })
}

pub fn save(settings: &Settings) -> Result<()> {
    write_file(&path()?, &serde_json::to_vec(settings)?)
}

fn path() -> Result<PathBuf> {
    Ok(partner::folder()?.join("settings.json"))
}

/// Saves new settings and brings the pet out on the desktop if they say so.
/// Keeps the old ones if that is impossible.
pub fn apply(new: Settings) -> Result<()> {
    let old = load();
    if new.automatic != old.automatic {
        startup::set(new.automatic)?;
    }
    save(&new)?;
    if new.place == Place::Desktop && new.visible {
        desktop::start().or_else(|e| {
            save(&old)?;
            Err(e)
        })?;
    }
    Ok(())
}

/// Something else to open from the settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Partner,
    Dex,
    Evolution,
    Games,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    Place,
    Size,
    Visible,
    Automatic,
    Speed,
    Developer,
    /// Not a setting: moves the partner by a level.
    Level,
    Open(Page),
}

impl Row {
    fn all(settings: Settings) -> Vec<Row> {
        let mut rows = vec![
            Row::Place,
            Row::Size,
            Row::Visible,
            Row::Speed,
            Row::Open(Page::Partner),
            Row::Open(Page::Evolution),
            Row::Open(Page::Dex),
            Row::Open(Page::Games),
        ];
        if startup::AVAILABLE {
            rows.insert(3, Row::Automatic);
        }
        if cfg!(feature = "developer") {
            let level = settings.developer.then_some(Row::Level);
            let first_page = rows.iter().position(|r| matches!(r, Row::Open(_)));
            let at = first_page.unwrap_or(rows.len());
            rows.splice(at..at, std::iter::once(Row::Developer).chain(level));
        }
        rows
    }

    fn label(self) -> &'static str {
        match self {
            Row::Place => "나오는 곳",
            Row::Size => "크기",
            Row::Visible => "펫",
            Row::Automatic => "자동 실행",
            Row::Speed => "성장 속도",
            Row::Developer => "개발 모드",
            Row::Level => "레벨",
            Row::Open(Page::Partner) => "파트너 바꾸기",
            Row::Open(Page::Dex) => "도감",
            Row::Open(Page::Evolution) => "진화하기",
            Row::Open(Page::Games) => "게임하기",
        }
    }

    /// Names of the choices, and what the settings become with each.
    fn choices(self, now: Settings) -> Vec<(&'static str, Settings)> {
        let place = |place| Settings { place, ..now };
        let size = |size| Settings { size, ..now };
        let visible = |visible| Settings { visible, ..now };
        let automatic = |automatic| Settings { automatic, ..now };
        let speed = |speed| Settings { speed, ..now };
        let developer = |developer| Settings { developer, ..now };
        match self {
            Row::Place => vec![
                ("터미널", place(Place::Terminal)),
                ("데스크톱", place(Place::Desktop)),
            ],
            Row::Size => vec![
                ("작게", size(Size::Small)),
                ("보통", size(Size::Medium)),
                ("크게", size(Size::Large)),
            ],
            Row::Visible => vec![("보이기", visible(true)), ("숨기기", visible(false))],
            Row::Automatic => vec![("끄기", automatic(false)), ("켜기", automatic(true))],
            Row::Speed => vec![
                ("느림", speed(Speed::Slow)),
                ("보통", speed(Speed::Normal)),
                ("빠름", speed(Speed::Fast)),
            ],
            Row::Developer => vec![("끄기", developer(false)), ("켜기", developer(true))],
            Row::Level | Row::Open(_) => vec![],
        }
    }
}

struct Menu {
    rows: Vec<Row>,
    selected: usize,
    settings: Settings,
    /// What came of the last change.
    message: String,
}

#[derive(Debug, PartialEq)]
enum Request {
    Apply(Settings),
    ChangeLevel(i32),
    Open(Page),
    Close,
}

impl Menu {
    fn new(settings: Settings) -> Self {
        Menu {
            rows: Row::all(settings),
            selected: 0,
            settings,
            message: String::new(),
        }
    }

    /// Takes over settings, keeping the same row selected.
    fn set_settings(&mut self, settings: Settings) {
        if settings.developer != self.settings.developer {
            let row = self.rows[self.selected];
            self.rows = Row::all(settings);
            let same = self.rows.iter().position(|r| *r == row);
            self.selected = same.unwrap_or(0);
        }
        self.settings = settings;
    }

    fn key(&mut self, key: KeyCode) -> Option<Request> {
        let row = self.rows[self.selected];
        match (row, key) {
            (Row::Level, KeyCode::Left) => return Some(Request::ChangeLevel(-1)),
            (Row::Level, KeyCode::Right | KeyCode::Enter) => return Some(Request::ChangeLevel(1)),
            _ => {}
        }
        let choices = row.choices(self.settings);
        let current = choices.iter().position(|c| c.1 == self.settings);
        let last = choices.len().saturating_sub(1);
        let wanted = match (key, current) {
            (KeyCode::Up, _) => {
                self.selected = self.selected.saturating_sub(1);
                return None;
            }
            (KeyCode::Down, _) => {
                self.selected = (self.selected + 1).min(self.rows.len() - 1);
                return None;
            }
            (KeyCode::Esc | KeyCode::Char('q'), _) => return Some(Request::Close),
            (KeyCode::Left, Some(i)) => i.saturating_sub(1),
            (KeyCode::Right, Some(i)) => (i + 1).min(last),
            // Around and around.
            (KeyCode::Enter | KeyCode::Char(' '), Some(i)) => (i + 1) % choices.len(),
            (KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Right, None) => {
                return match row {
                    Row::Open(page) => Some(Request::Open(page)),
                    _ => None,
                };
            }
            _ => return None,
        };
        (Some(wanted) != current).then(|| Request::Apply(choices[wanted].1))
    }

    fn draw(&self, partner: Option<&Partner>, size: (u16, u16), out: &mut Vec<u8>) {
        const LEFT: u16 = 2;
        const LABEL_WIDTH: usize = 12;
        let width = size.1.saturating_sub(LEFT);
        let needed = self.rows.len() as u16 + 7;
        let mut row = partner.map_or(0, |p| draw_partner(p, needed, size, out));
        if let Some(brief) = partner.and_then(|p| growth::brief(p).ok()) {
            text(out, (row, LEFT), &brief.join("  ·  "), width);
            row += 2;
        }
        for (i, item) in self.rows.iter().enumerate() {
            let selected = i == self.selected;
            if matches!(item, Row::Open(_)) && !matches!(self.rows[i - 1], Row::Open(_)) {
                row += 1;
            }
            let label = item.label();
            let gap = " ".repeat(LABEL_WIDTH.saturating_sub(label.width()));
            let mut line = format!("{} {label}{gap}", if selected { "▶" } else { " " });
            if selected {
                push(out, format_args!("\x1b[1m"));
            }
            text(out, (row, LEFT), &line, width);
            push(out, format_args!("\x1b[m"));
            if *item == Row::Level {
                let column = LEFT + line.width() as u16;
                text(
                    out,
                    (row, column),
                    " ← 내리기  올리기 →",
                    size.1.saturating_sub(column),
                );
            }
            for (name, settings) in item.choices(self.settings) {
                let column = LEFT + line.width() as u16;
                let choice = format!(" {name} ");
                let style = if settings == self.settings { "7" } else { "2" };
                push(out, format_args!("\x1b[{style}m"));
                text(out, (row, column), &choice, size.1.saturating_sub(column));
                push(out, format_args!("\x1b[m"));
                line += &choice;
                line.push(' ');
            }
            row += 1;
        }
        text(out, (row + 1, LEFT), &self.message, width);
        let help = "↑↓ 이동  ←→ 바꾸기  Enter 열기  Esc 닫기";
        text(out, (row + 2, LEFT), help, width);
    }
}

/// What to tell the user after a change.
fn outcome(old: Settings, new: Settings, inside: bool) -> &'static str {
    match new {
        _ if new.automatic && !old.automatic => "이제 터미널을 열면 termimon이 저절로 시작돼요.",
        _ if new.speed != old.speed => "성장 속도를 바꿨어요. 지금부터 얻는 경험치에 적용돼요.",
        _ if new.developer && !old.developer => "이제 레벨을 마음대로 바꿀 수 있어요.",
        _ if old.developer && !new.developer => "개발 모드를 껐어요. 바꾼 레벨은 그대로예요.",
        _ if old.automatic && !new.automatic => "이제 직접 실행할 때만 시작돼요.",
        Settings { visible: false, .. } => "펫을 숨겼어요.",
        Settings {
            place: Place::Desktop,
            ..
        } => "데스크톱에 나왔어요.",
        _ if inside => "이 터미널에 나왔어요.",
        _ => "termimon을 실행하면 터미널에 나와요.",
    }
}

/// Shows the settings until the user leaves. `open` shows another page.
pub fn run(open: impl Fn(Page) -> Result<()>) -> Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(NOT_A_TERMINAL.into());
    }
    let inside = std::env::var_os(MARKER).is_some();
    let mut menu = Menu::new(load());
    loop {
        let page = {
            let _screen = FullScreen::enter()?;
            let partner = partner::load(&partner::path()?);
            loop {
                let key = ask(|size, out| menu.draw(partner.as_ref(), size, out))?;
                // They may have changed elsewhere meanwhile.
                menu.set_settings(load());
                match menu.key(key) {
                    None => {}
                    Some(Request::Close) => return Ok(()),
                    Some(Request::Open(page)) => break page,
                    Some(Request::Apply(new)) => {
                        menu.message = match apply(new) {
                            Ok(()) => outcome(menu.settings, new, inside).to_owned(),
                            Err(e) => e.to_string(),
                        };
                        menu.set_settings(load());
                    }
                    Some(Request::ChangeLevel(by)) => {
                        let changed = partner.as_ref().map(|p| growth::change_level(p, by));
                        menu.message = match changed {
                            Some(Err(e)) => e.to_string(),
                            Some(Ok(())) => String::new(),
                            None => NO_PARTNER.to_owned(),
                        };
                    }
                }
            }
        };
        menu.message = match open(page) {
            Ok(()) => String::new(),
            Err(e) => e.to_string(),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu(row: Row) -> Menu {
        let mut menu = Menu::new(Settings::default());
        menu.rows = vec![
            Row::Place,
            Row::Size,
            Row::Visible,
            Row::Open(Page::Partner),
        ];
        menu.selected = menu.rows.iter().position(|r| *r == row).unwrap();
        menu
    }

    fn sizes(size: Size) -> Option<Request> {
        let settings = Settings {
            size,
            ..Settings::default()
        };
        Some(Request::Apply(settings))
    }

    #[test]
    fn arrows_change_the_selected_setting_only() {
        let mut m = menu(Row::Size);
        assert_eq!(m.key(KeyCode::Left), sizes(Size::Small));
        assert_eq!(m.key(KeyCode::Right), sizes(Size::Large));
        m.settings.size = Size::Large;
        assert_eq!(m.key(KeyCode::Right), None, "already the last one");
        assert_eq!(m.key(KeyCode::Enter), sizes(Size::Small), "starts over");
    }

    #[test]
    fn moves_between_rows_and_stops_at_the_ends() {
        let mut m = menu(Row::Place);
        m.key(KeyCode::Up);
        assert_eq!(m.selected, 0);
        for _ in 0..9 {
            m.key(KeyCode::Down);
        }
        assert_eq!(m.key(KeyCode::Left), None);
        assert_eq!(m.key(KeyCode::Enter), Some(Request::Open(Page::Partner)));
        assert_eq!(m.key(KeyCode::Esc), Some(Request::Close));
    }

    #[test]
    fn exactly_one_choice_is_current_in_every_state() {
        for place in [Place::Terminal, Place::Desktop] {
            for size in [Size::Small, Size::Medium, Size::Large] {
                for visible in [true, false] {
                    let now = Settings {
                        place,
                        size,
                        visible,
                        automatic: !visible,
                        speed: Speed::Fast,
                        developer: visible,
                    };
                    for row in [
                        Row::Place,
                        Row::Size,
                        Row::Visible,
                        Row::Automatic,
                        Row::Speed,
                        Row::Developer,
                    ] {
                        let choices = row.choices(now);
                        assert_eq!(choices.iter().filter(|c| c.1 == now).count(), 1);
                    }
                }
            }
        }
    }

    #[test]
    #[cfg(not(feature = "developer"))]
    fn ordinary_builds_have_nothing_for_developers() {
        let menu = Menu::new(Settings {
            // As left behind by a build for developers.
            developer: true,
            ..Settings::default()
        });
        assert!(!menu.rows.contains(&Row::Developer) && !menu.rows.contains(&Row::Level));
    }

    #[test]
    #[cfg(feature = "developer")]
    fn only_developers_can_change_the_level() {
        let mut m = Menu::new(Settings::default());
        assert!(!m.rows.contains(&Row::Level));
        m.selected = m.rows.iter().position(|r| *r == Row::Developer).unwrap();
        let Some(Request::Apply(settings)) = m.key(KeyCode::Right) else {
            panic!("cannot be turned on");
        };
        assert!(settings.developer);
        m.set_settings(settings);
        assert_eq!(m.rows[m.selected], Row::Developer);
        m.key(KeyCode::Down);
        assert_eq!(m.key(KeyCode::Right), Some(Request::ChangeLevel(1)));
        assert_eq!(m.key(KeyCode::Left), Some(Request::ChangeLevel(-1)));
        m.set_settings(Settings::default());
        assert!(m.selected < m.rows.len() && !m.rows.contains(&Row::Level));
    }

    #[test]
    fn missing_fields_get_usual_values() {
        let settings: Settings = serde_json::from_str(r#"{"size":"Small"}"#).unwrap();
        assert!(settings.visible && settings.size == Size::Small);
        assert_eq!(settings.place, Place::Terminal);
    }
}
