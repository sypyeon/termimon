//! The `termimon -select` screen: a searchable grid of monsters.

use std::collections::HashMap;
use std::io::{self, IsTerminal};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal;
use unicode_width::UnicodeWidthStr;

use crate::Result;
use crate::monsters::{Kind, Monster, Store};
use crate::partner::Partner;
use crate::screen::{FullScreen, fit, show_frame, text};
use crate::sprite::{Colours, MAX_SIDE, Sprite, cells, paint, push};

const CELL_WIDTH: u16 = MAX_SIDE as u16 + 4;
const PICTURE_HEIGHT: u16 = MAX_SIDE as u16 / 2;
/// The picture, its name and a blank line.
const CELL_HEIGHT: u16 = PICTURE_HEIGHT + 2;
const HEADER: u16 = 3;
const FOOTER: u16 = 1;
const SEARCH_LABEL: &str = " 검색: ";
const DOWNLOADS: usize = 4;

type List = std::result::Result<Vec<Monster>, String>;

pub enum Action {
    None,
    Choose(Monster),
    Quit,
}

pub enum Picture<'a> {
    Ready(&'a Sprite),
    Loading,
    Missing,
}

/// What is on the screen, independent of any real terminal.
pub struct Gallery {
    kind: Kind,
    /// Missing until loaded.
    lists: HashMap<Kind, List>,
    query: String,
    /// Index among the monsters matching the search.
    selected: usize,
    /// For the dex: the level of each monster to show, by `Monster::key`.
    levels: Option<HashMap<String, u32>>,
    /// Shown instead of the two worlds, when only one is of interest.
    title: Option<String>,
}

impl Gallery {
    pub fn new(kind: Kind) -> Self {
        Gallery {
            kind,
            lists: HashMap::new(),
            query: String::new(),
            selected: 0,
            levels: None,
            title: None,
        }
    }

    /// Shows only monsters with a level.
    pub fn dex(kind: Kind, levels: HashMap<String, u32>) -> Self {
        Gallery {
            levels: Some(levels),
            ..Gallery::new(kind)
        }
    }

    /// Shows only what a monster can become, with the level it will have.
    pub fn evolution(partner: &Partner, choices: HashMap<String, u32>) -> Self {
        Gallery {
            title: Some(format!(" {}의 진화 ", partner.name)),
            ..Gallery::dex(partner.kind, choices)
        }
    }

    pub fn set_list(&mut self, kind: Kind, mut list: List) {
        if let (Some(levels), Ok(list)) = (&self.levels, &mut list) {
            list.retain(|m| levels.contains_key(&m.key()));
        }
        self.lists.insert(kind, list);
    }

    fn found(&self) -> Vec<&Monster> {
        match self.lists.get(&self.kind) {
            Some(Ok(list)) => list.iter().filter(|m| m.matches(&self.query)).collect(),
            _ => vec![],
        }
    }

    /// The monsters on the current page.
    pub fn visible(&self, size: (u16, u16)) -> Vec<&Monster> {
        let (rows, columns) = grid(size);
        let page = rows * columns;
        let first = self.selected / page * page;
        self.found().into_iter().skip(first).take(page).collect()
    }

    pub fn key(&mut self, key: KeyEvent, size: (u16, u16)) -> Action {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return match key.code {
                KeyCode::Char('c') => Action::Quit,
                _ => Action::None,
            };
        }
        let (rows, columns) = grid(size);
        let last = self.found().len().saturating_sub(1);
        let back = |n: usize| self.selected.saturating_sub(n);
        let forward = |n: usize| (self.selected + n).min(last);
        self.selected = match key.code {
            KeyCode::Left => back(1),
            KeyCode::Right => forward(1),
            KeyCode::Up if self.selected >= columns => back(columns),
            KeyCode::Down => forward(columns),
            KeyCode::PageUp => back(rows * columns),
            KeyCode::PageDown => forward(rows * columns),
            KeyCode::Home => 0,
            KeyCode::End => last,
            KeyCode::Char(c) => {
                self.query.push(c);
                0
            }
            KeyCode::Backspace => {
                self.query.pop();
                0
            }
            KeyCode::Tab if self.title.is_none() => {
                self.kind = match self.kind {
                    Kind::Pokemon => Kind::Digimon,
                    Kind::Digimon => Kind::Pokemon,
                };
                self.query.clear();
                0
            }
            KeyCode::Esc if self.query.is_empty() => return Action::Quit,
            KeyCode::Esc => {
                self.query.clear();
                0
            }
            KeyCode::Enter => {
                return match self.found().get(self.selected) {
                    Some(&monster) => Action::Choose(monster.clone()),
                    None => Action::None,
                };
            }
            _ => self.selected,
        };
        Action::None
    }

    pub fn render<'a>(
        &self,
        size: (u16, u16),
        colours: Colours,
        picture: impl Fn(&Monster) -> Picture<'a>,
    ) -> Vec<u8> {
        let (rows, cols) = size;
        let mut out = vec![];
        if rows < HEADER + CELL_HEIGHT + FOOTER || cols < 2 * CELL_WIDTH {
            text(&mut out, (0, 0), "창을 조금 더 키워 주세요", cols);
            return out;
        }

        let mut col = 1;
        let tabs = match &self.title {
            Some(title) => vec![(self.kind, title.as_str())],
            None => vec![(Kind::Pokemon, " 포켓몬 "), (Kind::Digimon, " 디지몬 ")],
        };
        for (kind, label) in tabs {
            let style = if kind == self.kind {
                "\x1b[7m"
            } else {
                "\x1b[2m"
            };
            push(&mut out, format_args!("{style}"));
            text(&mut out, (0, col), label, cols);
            push(&mut out, format_args!("\x1b[m"));
            col += label.width() as u16 + 1;
        }

        let found = self.found();
        let message = match self.lists.get(&self.kind) {
            None => Some("불러오는 중…"),
            Some(Err(e)) => Some(e.as_str()),
            Some(Ok(all)) if all.is_empty() => Some("아직 함께한 몬스터가 없어요"),
            Some(Ok(_)) if found.is_empty() => Some("찾는 몬스터가 없어요"),
            Some(Ok(_)) => None,
        };
        if let Some(message) = message {
            text(&mut out, (HEADER + 1, 2), message, cols - 2);
        } else {
            let count = format!("{}/{}", self.selected + 1, found.len());
            text(&mut out, (0, cols - 1 - count.len() as u16), &count, cols);
        }

        let (_, columns) = grid(size);
        for (i, monster) in self.visible(size).into_iter().enumerate() {
            let row = HEADER + (i / columns) as u16 * CELL_HEIGHT;
            let col = (i % columns) as u16 * CELL_WIDTH;
            match picture(monster) {
                Picture::Ready(sprite) => {
                    let (height, width) = cells(sprite);
                    let at = (
                        row + PICTURE_HEIGHT.saturating_sub(height),
                        col + CELL_WIDTH.saturating_sub(width) / 2,
                    );
                    paint(sprite, at, colours, &mut out);
                    push(&mut out, format_args!("\x1b[m"));
                }
                Picture::Loading => centred(&mut out, (row + PICTURE_HEIGHT / 2, col), "…"),
                Picture::Missing => {
                    centred(&mut out, (row + PICTURE_HEIGHT / 2, col), "그림 없음");
                }
            }
            let is_selected = found.get(self.selected).is_some_and(|m| m.id == monster.id);
            if is_selected {
                push(&mut out, format_args!("\x1b[7m"));
            }
            let level = self.levels.as_ref().and_then(|l| l.get(&monster.key()));
            let name = match level {
                Some(level) => format!(" Lv.{level} {} ", monster.name),
                None => format!(" {} {} ", monster.id, monster.name),
            };
            centred(&mut out, (row + PICTURE_HEIGHT, col), &name);
            push(&mut out, format_args!("\x1b[m"));
        }

        let help = if self.title.is_some() {
            " ←↑↓→ 이동  Enter 진화  Esc 닫기"
        } else {
            " ←↑↓→ 이동  Enter 선택  Tab 포켓몬/디지몬  PgUp/PgDn 넘기기  Esc 닫기"
        };
        push(&mut out, format_args!("\x1b[2m"));
        text(&mut out, (rows - 1, 0), help, cols - 1);
        push(&mut out, format_args!("\x1b[m"));

        // Last, so the cursor stays where Korean input is being composed.
        let search = format!("{SEARCH_LABEL}{}", self.query);
        text(&mut out, (1, 0), &search, cols - 2);
        out
    }
}

/// Rows and columns of monsters that fit; at least one of each.
fn grid((rows, cols): (u16, u16)) -> (usize, usize) {
    let down = rows.saturating_sub(HEADER + FOOTER) / CELL_HEIGHT;
    let across = cols / CELL_WIDTH;
    (down.max(1).into(), across.max(1).into())
}

fn centred(out: &mut Vec<u8>, (row, col): (u16, u16), label: &str) {
    let label = fit(label, CELL_WIDTH - 1);
    let left = (CELL_WIDTH - label.width() as u16) / 2;
    text(out, (row, col + left), &label, CELL_WIDTH);
}

enum Loaded {
    List(Kind, List),
    Picture((Kind, u32), Option<Sprite>),
}

/// Pictures waiting to be downloaded, most wanted last.
#[derive(Default)]
struct Queue {
    wanted: Mutex<(Vec<Monster>, bool)>,
    changed: Condvar,
}

impl Queue {
    /// Replaces the queue, dropping pages that were flipped past.
    fn set(&self, wanted: Vec<Monster>) {
        self.wanted.lock().unwrap().0 = wanted;
        self.changed.notify_all();
    }

    fn close(&self) {
        self.wanted.lock().unwrap().1 = true;
        self.changed.notify_all();
    }

    /// Waits for work; `None` once closed.
    fn next(&self) -> Option<Monster> {
        let mut state = self.wanted.lock().unwrap();
        loop {
            if state.1 {
                return None;
            }
            if let Some(monster) = state.0.pop() {
                return Some(monster);
            }
            state = self.changed.wait(state).unwrap();
        }
    }
}

struct CloseOnDrop(Arc<Queue>);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// Opens a gallery and returns the choice, or `None` if it was closed.
pub fn choose(gallery: Gallery) -> Result<Option<Partner>> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(crate::NOT_A_TERMINAL.into());
    }
    let store = Arc::new(Store::new()?);
    let queue = CloseOnDrop(Arc::default());
    let (loaded, inbox) = channel();
    let former = gallery.levels.is_some();
    start_downloads(&store, &queue.0, &loaded, former);

    let _screen = FullScreen::enter()?;
    browse(gallery, &queue.0, &inbox)
}

/// Includes `former` monsters, which can no longer be found, only for the dex.
fn start_downloads(store: &Arc<Store>, queue: &Arc<Queue>, loaded: &Sender<Loaded>, former: bool) {
    for kind in [Kind::Pokemon, Kind::Digimon] {
        let (store, loaded) = (store.clone(), loaded.clone());
        thread::spawn(move || {
            let list = if former {
                store.list_with_former(kind)
            } else {
                store.list(kind)
            };
            let list = list.map_err(|e| format!("불러오지 못했어요: {e}"));
            let _ = loaded.send(Loaded::List(kind, list));
        });
    }
    for _ in 0..DOWNLOADS {
        let (store, queue, loaded) = (store.clone(), queue.clone(), loaded.clone());
        thread::spawn(move || {
            while let Some(m) = queue.next() {
                let picture = store.picture(&m).ok();
                if loaded
                    .send(Loaded::Picture((m.kind, m.id), picture))
                    .is_err()
                {
                    return;
                }
            }
        });
    }
}

fn browse(
    mut gallery: Gallery,
    queue: &Queue,
    inbox: &Receiver<Loaded>,
) -> Result<Option<Partner>> {
    let colours = Colours::detect();
    // `None` when the download failed.
    let mut pictures = HashMap::<(Kind, u32), Option<Sprite>>::new();
    let mut changed = true;
    loop {
        for item in inbox.try_iter() {
            changed = true;
            match item {
                Loaded::List(kind, list) => gallery.set_list(kind, list),
                Loaded::Picture(id, picture) => {
                    pictures.insert(id, picture);
                }
            }
        }
        let (cols, rows) = terminal::size()?;
        let size = (rows, cols);
        if changed {
            changed = false;
            let missing = gallery.visible(size).into_iter().rev();
            queue.set(
                missing
                    .filter(|m| !pictures.contains_key(&(m.kind, m.id)))
                    .cloned()
                    .collect(),
            );
            let frame = gallery.render(size, colours, |m| match pictures.get(&(m.kind, m.id)) {
                Some(Some(sprite)) => Picture::Ready(sprite),
                Some(None) => Picture::Missing,
                None => Picture::Loading,
            });
            show_frame(&frame)?;
        }

        if !event::poll(Duration::from_millis(50))? {
            continue;
        }
        changed = true;
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        match gallery.key(key, size) {
            Action::None => {}
            Action::Quit => return Ok(None),
            Action::Choose(m) => {
                // Ignored until its picture is here, which takes a moment.
                if let Some(Some(sprite)) = pictures.remove(&(m.kind, m.id)) {
                    return Ok(Some(Partner {
                        kind: m.kind,
                        id: m.id,
                        name: m.name,
                        sprite,
                    }));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyCode::*;

    const SIZE: (u16, u16) = (24, 80);

    fn gallery(count: u32) -> Gallery {
        let mut g = Gallery::new(Kind::Pokemon);
        let list = (1..=count)
            .map(|id| Monster::new(Kind::Pokemon, id, &format!("몬스터{id}"), "", String::new()))
            .collect();
        g.set_list(Kind::Pokemon, Ok(list));
        g
    }

    fn press(g: &mut Gallery, keys: &[KeyCode]) -> Action {
        keys.iter()
            .fold(Action::None, |_, k| g.key((*k).into(), SIZE))
    }

    fn type_text(g: &mut Gallery, text: &str) {
        for c in text.chars() {
            press(g, &[Char(c)]);
        }
    }

    fn chosen(g: &mut Gallery) -> Option<u32> {
        match press(g, &[Enter]) {
            Action::Choose(m) => Some(m.id),
            _ => None,
        }
    }

    fn show(g: &Gallery, (rows, cols): (u16, u16)) -> String {
        let n = |v| std::num::NonZeroU16::new(v).unwrap();
        let mut t = vt100::Parser::new(n(rows), n(cols), 0);
        let sprite = vec![vec![Some([1, 2, 3]); 16]; 16];
        t.process(&g.render((rows, cols), Colours::Full, |_| Picture::Ready(&sprite)));
        t.screen().contents()
    }

    #[test]
    fn arrows_move_through_the_grid() {
        let mut g = gallery(100);
        assert_eq!(chosen(&mut g), Some(1));
        press(&mut g, &[Right, Right]);
        assert_eq!(chosen(&mut g), Some(3));
        press(&mut g, &[Down]);
        assert_eq!(chosen(&mut g), Some(7), "four per row at 80 columns");
        press(&mut g, &[Up, Left]);
        assert_eq!(chosen(&mut g), Some(2));
        press(&mut g, &[PageDown]);
        assert_eq!(chosen(&mut g), Some(10), "eight per page");
    }

    #[test]
    fn cannot_leave_the_list() {
        let mut g = gallery(6);
        press(&mut g, &[Left, Up, PageUp]);
        assert_eq!(chosen(&mut g), Some(1));
        press(&mut g, &[Down, Down, Right, Right, Right, Right, PageDown]);
        assert_eq!(chosen(&mut g), Some(6));
        press(&mut g, &[Home]);
        assert_eq!(chosen(&mut g), Some(1));
        press(&mut g, &[End]);
        assert_eq!(chosen(&mut g), Some(6));
    }

    #[test]
    fn typing_searches_and_escape_clears_then_quits() {
        let mut g = gallery(100);
        press(&mut g, &[PageDown]);
        type_text(&mut g, "몬스터42");
        assert_eq!(chosen(&mut g), Some(42));
        press(&mut g, &[Backspace]);
        assert_eq!(chosen(&mut g), Some(4));
        assert!(matches!(press(&mut g, &[Esc]), Action::None));
        assert_eq!(chosen(&mut g), Some(1));
        assert!(matches!(press(&mut g, &[Esc]), Action::Quit));
    }

    #[test]
    fn nothing_found_or_loaded_cannot_be_chosen() {
        let mut g = gallery(5);
        type_text(&mut g, "없음");
        assert_eq!(chosen(&mut g), None);
        press(&mut g, &[Down, Right, End, PageDown]);
        assert!(show(&g, SIZE).contains("찾는 몬스터가 없어요"));
        assert_eq!(chosen(&mut Gallery::new(Kind::Pokemon)), None);
    }

    #[test]
    fn tab_switches_between_worlds() {
        let mut g = gallery(5);
        g.set_list(
            Kind::Digimon,
            Ok(vec![Monster::new(
                Kind::Digimon,
                77,
                "Agumon",
                "",
                String::new(),
            )]),
        );
        press(&mut g, &[Tab]);
        assert_eq!(chosen(&mut g), Some(77));
        press(&mut g, &[Tab]);
        assert_eq!(chosen(&mut g), Some(1));
    }

    #[test]
    fn shows_a_page_of_pictures_with_names() {
        let mut g = gallery(100);
        let page = show(&g, SIZE);
        assert!(
            page.contains("몬스터1 ") && page.contains("몬스터8"),
            "{page}"
        );
        assert!(!page.contains("몬스터9"), "{page}");
        assert!(page.contains('▀'));
        press(&mut g, &[PageDown]);
        assert!(show(&g, SIZE).contains("몬스터9"));
        assert_eq!(
            g.visible(SIZE).iter().map(|m| m.id).collect::<Vec<_>>(),
            (9..=16).collect::<Vec<_>>()
        );
    }

    #[test]
    fn dex_shows_only_raised_monsters_with_their_level() {
        let levels = HashMap::from([("pokemon-3".to_owned(), 12)]);
        let mut g = Gallery::dex(Kind::Pokemon, levels);
        let named = |id| Monster::new(Kind::Pokemon, id, &format!("몬스터{id}"), "", String::new());
        g.set_list(Kind::Pokemon, Ok((1..=5).map(named).collect()));
        g.set_list(Kind::Digimon, Ok(vec![]));
        let page = show(&g, SIZE);
        assert!(
            page.contains("Lv.12 몬스터3") && !page.contains("몬스터1"),
            "{page}"
        );
        assert_eq!(chosen(&mut g), Some(3));
        press(&mut g, &[Tab]);
        assert!(show(&g, SIZE).contains("아직 함께한 몬스터가 없어요"));
    }

    #[test]
    fn evolution_shows_only_the_choices() {
        let partner = Partner {
            kind: Kind::Pokemon,
            id: 1,
            name: "이상해씨".into(),
            sprite: vec![],
        };
        let mut g = Gallery::evolution(&partner, HashMap::from([("pokemon-2".to_owned(), 16)]));
        let named = |id| Monster::new(Kind::Pokemon, id, &format!("몬스터{id}"), "", String::new());
        g.set_list(Kind::Pokemon, Ok((1..=5).map(named).collect()));
        press(&mut g, &[Tab]);
        let page = show(&g, SIZE);
        assert!(
            page.contains("이상해씨의 진화") && page.contains("Lv.16 몬스터2"),
            "{page}"
        );
        assert!(
            !page.contains("디지몬") && !page.contains("몬스터1"),
            "{page}"
        );
        assert_eq!(chosen(&mut g), Some(2));
    }

    #[test]
    fn shows_load_errors() {
        let mut g = Gallery::new(Kind::Pokemon);
        g.set_list(Kind::Pokemon, Err("연결 실패".into()));
        assert!(show(&g, SIZE).contains("연결 실패"));
    }

    #[test]
    fn survives_any_window_size() {
        let mut g = gallery(30);
        for rows in 1..40 {
            for cols in [1, 5, 19, 20, 21, 39, 200] {
                press(&mut g, &[Right]);
                show(&g, (rows, cols));
            }
        }
        assert!(show(&g, (8, 60)).contains("창을"));
    }
}
