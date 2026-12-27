//! What the desktop pet does, the same on every system. `system` puts it on
//! the screen.

use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use image::imageops::{self, FilterType};
use image::{Rgba, RgbaImage};

use super::animation::Animation;
use super::panel::{self, Font};
use super::system::{self, Picture, System};
use super::walker::{Area, Walker};
use crate::monsters::Store;
use crate::partner::Partner;
use crate::random::Random;
use crate::settings::{self, Place, Settings, Size};
use crate::{NO_PARTNER, PartnerWatch, Result, evolution, growth, look, partner};

const TICK: Duration = Duration::from_millis(33);
/// Ticks between checks for a new partner, screen size and so on.
const CHECK: u32 = 15;
const BUBBLE_TIME: Duration = Duration::from_secs(4);
/// How long the menu waits for the pointer.
const MENU_TIME: Duration = Duration::from_secs(5);
/// Moving the pointer less than this is still a click.
const CLICK_SLACK: i32 = 4;

/// The windows. Each has the shape of its picture and stays above others.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Pet,
    /// Clicks go through it to whatever it covers.
    Bubble,
    Menu,
}

impl Part {
    pub const ALL: [Part; 3] = [Part::Pet, Part::Bubble, Part::Menu];
}

/// Something the pointer did in one of the windows. While the left button is
/// held, events go to the window where it was pressed.
#[derive(Clone, Copy, Debug)]
pub struct Event {
    pub what: What,
    pub part: Part,
    /// From the window's top-left corner.
    pub at: (i32, i32),
    pub on_screen: (i32, i32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    /// The left button.
    Pressed,
    Released,
    RightClicked,
    Moved,
}

const MENU: [(&str, Action); 6] = [
    ("파트너 바꾸기", Action::Open("--select")),
    ("진화하기", Action::Evolve),
    ("도감", Action::Open("--dex")),
    ("게임하기", Action::Open("--game")),
    ("설정", Action::Open("--settings")),
    ("끝내기", Action::Quit),
];

#[derive(Clone, Copy)]
enum Action {
    /// Run termimon with this option in a new terminal.
    Open(&'static str),
    /// The same with `--evolve`, unless it is too early for that.
    Evolve,
    Quit,
}

/// What other threads found.
enum News {
    Announce(String),
    /// The partner can become something else.
    CanEvolve,
    /// The moving picture of the monster with this key.
    Animation(String, Animation),
}

pub fn run(partner_file: &Path) -> Result<u8> {
    let mut watch = PartnerWatch::new(partner_file);
    let partner = watch.changed().ok_or(NO_PARTNER)?;
    let Some(system) = System::connect()? else {
        println!("already out");
        return Ok(0);
    };

    let (sender, news) = channel();
    let announcements = sender.clone();
    // As in the terminal, `termimon --status` reports any problem with this.
    thread::spawn(move || growth::watch(|m| announcements.send(News::Announce(m)).is_ok()));
    thread::spawn(partner::renew);

    let mut desktop = Desktop::new(system, partner, sender)?;
    // `background::start` waits for this.
    println!("ready");
    for ticks in 0u32.. {
        let started = Instant::now();
        for event in desktop.system.events()? {
            if let Some(Action::Quit) = desktop.handle(event)? {
                return Ok(0);
            }
        }
        desktop.listen(&news)?;
        if ticks % CHECK == 0 {
            let settings = settings::load();
            if settings.place != Place::Desktop {
                return Ok(0);
            }
            desktop.check(watch.changed(), settings)?;
        }
        desktop.animate()?;
        thread::sleep(TICK.saturating_sub(started.elapsed()));
    }
    Ok(0)
}

struct Desktop {
    system: System,
    sender: Sender<News>,
    font: Font,
    area: Area,
    partner: Partner,
    animation: Animation,
    walker: Walker,
    costume: Costume,
    born: Instant,
    /// Direction and picture index the pet shows now.
    worn: Option<(bool, usize)>,
    /// Where it is now.
    pet_at: (i32, i32),
    bubble: Option<Card>,
    bubble_until: Instant,
    menu: Option<Card>,
    menu_lines: Vec<String>,
    menu_until: Instant,
    /// The menu line under the pointer.
    pointed: Option<usize>,
    hold: Option<Hold>,
    settings: Settings,
}

/// A bubble or menu on the screen.
struct Card {
    at: (i32, i32),
    size: (i32, i32),
}

/// The pointer holding the pet.
struct Hold {
    /// From the pet's top-left corner.
    grip: (i32, i32),
    start: (i32, i32),
    moved: bool,
}

impl Desktop {
    fn new(system: System, partner: Partner, sender: Sender<News>) -> Result<Self> {
        let settings = settings::load();
        let area = system.area()?;
        let animation = Animation::still(original(&partner));
        let costume = Costume::new(&system, &animation, settings.size, area)?;
        let now = Instant::now();
        let desktop = Desktop {
            system,
            sender,
            font: Font::load()?,
            area,
            walker: Walker::new(Random::from_clock(), costume.size, area),
            costume,
            partner,
            animation,
            born: now,
            worn: None,
            pet_at: (0, 0),
            bubble: None,
            bubble_until: now,
            menu: None,
            menu_lines: vec![],
            menu_until: now,
            pointed: None,
            hold: None,
            settings,
        };
        desktop.fetch_animation();
        Ok(desktop)
    }

    fn handle(&mut self, event: Event) -> Result<Option<Action>> {
        let (x, y) = event.on_screen;
        match (event.part, event.what) {
            (Part::Pet, What::Pressed) => {
                self.hold = Some(Hold {
                    grip: event.at,
                    start: event.on_screen,
                    moved: false,
                });
                self.walker.grab();
            }
            (Part::Pet, What::Moved) => {
                if let Some(hold) = &mut self.hold {
                    let distance = (x - hold.start.0).abs().max((y - hold.start.1).abs());
                    hold.moved |= distance >= CLICK_SLACK;
                    if hold.moved {
                        self.walker.drag_to((x - hold.grip.0, y - hold.grip.1));
                    }
                }
            }
            (Part::Pet, What::Released) => {
                self.walker.release();
                if self.hold.take().is_some_and(|h| !h.moved) {
                    self.close_menu()?;
                    let brief = growth::brief(&self.partner);
                    self.say(&brief.unwrap_or_else(|e| vec![e.to_string()]))?;
                }
            }
            (Part::Pet, What::RightClicked) if self.menu.is_some() => self.close_menu()?,
            (Part::Pet, What::RightClicked) => self.open_menu()?,
            (Part::Menu, What::Moved) => {
                self.menu_until = Instant::now() + MENU_TIME;
                let pointed = self.menu_line(event.at.1);
                if pointed != self.pointed {
                    self.pointed = pointed;
                    self.draw_menu()?;
                }
            }
            (Part::Menu, What::Released) => {
                if let Some(line) = self.menu_line(event.at.1) {
                    self.close_menu()?;
                    let action = MENU[line].1;
                    match action {
                        Action::Open(option) => self.open_terminal(option)?,
                        Action::Evolve => self.ask_about_evolution(),
                        Action::Quit => {}
                    }
                    return Ok(Some(action));
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn open_terminal(&mut self, option: &str) -> Result<()> {
        match system::open_terminal(option) {
            Ok(()) => Ok(()),
            Err(e) => self.say(&[e.to_string(), format!("termimon {option}")]),
        }
    }

    /// In the background, because it may need the network. A terminal opened
    /// too early would close again before anyone could read why.
    fn ask_about_evolution(&self) {
        let (kind, id) = (self.partner.kind, self.partner.id);
        let sender = self.sender.clone();
        thread::spawn(move || {
            let _ = sender.send(match evolution::choices(kind, id) {
                Ok(_) => News::CanEvolve,
                Err(e) => News::Announce(e.to_string()),
            });
        });
    }

    fn listen(&mut self, news: &Receiver<News>) -> Result<()> {
        for item in news.try_iter() {
            match item {
                News::Announce(text) => self.say(&[text])?,
                News::CanEvolve => self.open_terminal("--evolve")?,
                News::Animation(key, animation) if key == self.partner.key() => {
                    self.animation = animation;
                    self.dress()?;
                }
                // The partner was changed while downloading.
                News::Animation(..) => {}
            }
        }
        Ok(())
    }

    /// Follows changes made outside this program.
    fn check(&mut self, new_partner: Option<Partner>, new: Settings) -> Result<()> {
        let area = self.system.area()?;
        let old = std::mem::replace(&mut self.settings, new);
        let resized = area != self.area || new.size != old.size;
        self.area = area;
        self.walker.set_area(area);
        let changed = new_partner.filter(|p| p.key() != self.partner.key());
        if let Some(partner) = changed {
            self.animation = Animation::still(original(&partner));
            self.partner = partner;
            self.fetch_animation();
            self.close_menu()?;
            self.dress()?;
        } else if resized {
            self.dress()?;
        }
        if !new.visible && old.visible {
            self.worn = None;
            self.system.hide(Part::Pet)?;
            self.close_bubble()?;
            self.close_menu()?;
        }
        // Newly opened windows may have covered it.
        self.system.raise()
    }

    fn animate(&mut self) -> Result<()> {
        self.walker.tick();
        let now = Instant::now();
        if self.menu.is_some() && now >= self.menu_until {
            self.close_menu()?;
        }
        if self.bubble.is_some() && now >= self.bubble_until {
            self.close_bubble()?;
        }
        if !self.settings.visible {
            return Ok(());
        }
        let left = self.walker.facing_left();
        let time = self.born.elapsed().as_millis() as u64;
        let index = self.animation.at(time, self.walker.is_walking());
        let at = self.walker.at();
        if self.worn != Some((left, index)) {
            self.worn = Some((left, index));
            let side = &self.costume.sides[index][usize::from(!left)];
            self.system.show(Part::Pet, side, at)?;
        } else if at != self.pet_at {
            self.system.move_to(Part::Pet, at)?;
        }
        self.pet_at = at;
        if let Some(bubble) = &self.bubble {
            let at = self.above_pet(bubble.size);
            if at != bubble.at {
                self.system.move_to(Part::Bubble, at)?;
                self.bubble = Some(Card { at, ..*bubble });
            }
        }
        Ok(())
    }

    /// Rebuilds the pictures after the animation or the screen changed.
    fn dress(&mut self) -> Result<()> {
        let (size, area) = (self.settings.size, self.area);
        self.costume = Costume::new(&self.system, &self.animation, size, area)?;
        self.walker.set_size(self.costume.size);
        self.worn = None;
        Ok(())
    }

    /// Gets the moving picture in the background. Until then, and if there is
    /// none, the still one will do.
    fn fetch_animation(&self) {
        let (kind, id, key) = (self.partner.kind, self.partner.id, self.partner.key());
        let sender = self.sender.clone();
        thread::spawn(move || {
            let animation = Store::new().and_then(|s| s.animation(kind, id));
            if let Ok(animation) = animation {
                let _ = sender.send(News::Animation(key, animation));
            }
        });
    }

    fn say(&mut self, lines: &[String]) -> Result<()> {
        if !self.settings.visible || self.menu.is_some() {
            return Ok(());
        }
        let picture = self.font.panel(lines, None, self.text_scale());
        let size = size_of(&picture);
        let at = self.above_pet(size);
        let picture = self.system.picture(&picture)?;
        self.system.show(Part::Bubble, &picture, at)?;
        self.bubble = Some(Card { at, size });
        self.bubble_until = Instant::now() + BUBBLE_TIME;
        Ok(())
    }

    fn close_bubble(&mut self) -> Result<()> {
        self.bubble = None;
        self.system.hide(Part::Bubble)
    }

    fn open_menu(&mut self) -> Result<()> {
        self.close_bubble()?;
        self.menu_lines = MENU.map(|(text, _)| text.to_owned()).into();
        self.menu_until = Instant::now() + MENU_TIME;
        self.pointed = None;
        self.walker.pause(true);
        self.draw_menu()
    }

    fn close_menu(&mut self) -> Result<()> {
        self.walker.pause(false);
        self.menu = None;
        self.system.hide(Part::Menu)
    }

    fn draw_menu(&mut self) -> Result<()> {
        let scale = self.text_scale();
        let picture = self.font.panel(&self.menu_lines, self.pointed, scale);
        let size = size_of(&picture);
        let at = match &self.menu {
            Some(menu) => menu.at,
            None => self.above_pet(size),
        };
        let picture = self.system.picture(&picture)?;
        self.system.show(Part::Menu, &picture, at)?;
        self.menu = Some(Card { at, size });
        Ok(())
    }

    fn menu_line(&self, y: i32) -> Option<usize> {
        let y = u32::try_from(y).ok()? / self.text_scale();
        panel::line_at(y).filter(|&line| line < MENU.len())
    }

    fn text_scale(&self) -> u32 {
        ((self.area.bottom - self.area.top) / 600).max(1) as u32
    }

    /// Where to put something this large: over the pet's head, or under its
    /// feet at the top of the screen.
    fn above_pet(&self, size: (i32, i32)) -> (i32, i32) {
        above(self.walker.at(), self.costume.size, size, self.area)
    }
}

fn above(pet: (i32, i32), pet_size: (i32, i32), size: (i32, i32), area: Area) -> (i32, i32) {
    const GAP: i32 = 4;
    let x = pet.0 + (pet_size.0 - size.0) / 2;
    let over = pet.1 - size.1 - GAP;
    let y = if over >= area.top {
        over
    } else {
        pet.1 + pet_size.1 + GAP
    };
    (x.min(area.right - size.0).max(area.left), y)
}

/// The full-size picture, or the small saved one if that is gone.
fn original(partner: &Partner) -> RgbaImage {
    let store = Store::new().ok();
    let saved = store.and_then(|s| s.saved_desktop_picture(partner.kind, partner.id));
    saved.unwrap_or_else(|| {
        let sprite = &partner.sprite;
        let (width, height) = (sprite[0].len() as u32, sprite.len() as u32);
        let small = RgbaImage::from_fn(width, height, |x, y| {
            let colour = sprite[y as usize][x as usize];
            Rgba(colour.map_or([0; 4], |[r, g, b]| [r, g, b, 255]))
        });
        // About as large as an original.
        imageops::resize(&small, width * 3, height * 3, FilterType::Nearest)
    })
}

/// Every picture of the partner, ready to be shown.
struct Costume {
    size: (i32, i32),
    /// Facing left and right, for each picture of the animation.
    sides: Vec<[Picture; 2]>,
}

impl Costume {
    fn new(system: &System, animation: &Animation, size: Size, area: Area) -> Result<Self> {
        let screen_height = (area.bottom - area.top).max(1) as u32;
        let mut pixels = (1, 1);
        let sides = animation.pictures.iter().map(|picture| {
            let picture = enlarge(picture, size, screen_height);
            pixels = size_of(&picture);
            Ok([
                system.picture(&picture)?,
                system.picture(&imageops::flip_horizontal(&picture))?,
            ])
        });
        let sides = sides.collect::<Result<_>>()?;
        Ok(Costume {
            size: pixels,
            sides,
        })
    }
}

/// Makes a picture suit the screen. Small monsters stay smaller than large
/// ones, but even those take up only a limited part of the height.
fn enlarge(picture: &RgbaImage, size: Size, screen_height: u32) -> RgbaImage {
    let (thirds, most_percent) = match size {
        Size::Small => (1, 11),
        Size::Medium => (2, 20),
        Size::Large => (3, 29),
    };
    let (width, height) = picture.dimensions();
    let most = screen_height * most_percent / 100;
    let most_times = most / width.max(height);
    if most_times == 0 {
        let side = (most * 4 / 5).max(16);
        return look::fill(picture, (side, side));
    }
    let times = (screen_height * thirds / 900).clamp(1, most_times);
    imageops::resize(picture, width * times, height * times, FilterType::Nearest)
}

fn size_of(picture: &RgbaImage) -> (i32, i32) {
    (picture.width() as i32, picture.height() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_monster_grows_with_the_size() {
        let width = |w, h, size, screen| enlarge(&RgbaImage::new(w, h), size, screen).width();
        let widths =
            |w, h| [Size::Small, Size::Medium, Size::Large].map(|size| width(w, h, size, 1050));
        assert_eq!(widths(50, 46), [50, 100, 150]);
        assert_eq!(widths(87, 89), [87, 174, 261]);
        assert_eq!(widths(320, 160), [92, 168, 243]);
        assert_eq!(width(50, 46, Size::Medium, 300), 50);
    }

    #[test]
    fn bubbles_stay_on_the_screen() {
        let area = Area {
            left: 70,
            top: 30,
            right: 1000,
            bottom: 800,
        };
        let place = |pet| above(pet, (100, 100), (200, 50), area);
        assert_eq!(place((500, 700)), (450, 646));
        assert_eq!(place((70, 700)).0, 70);
        assert_eq!(place((900, 700)).0, 800);
        assert_eq!(place((500, 40)).1, 144, "below the pet");
    }
}
