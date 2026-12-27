//! The desktop pet's window.
//!
//! X11 rather than Wayland, which lets no program place its own window or
//! keep it on top. Wayland desktops run X11 programs too.

use std::io::ErrorKind;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use image::imageops::{self, FilterType};
use image::{Rgba, RgbaImage};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::animation::Animation;
use super::panel::{self, Font};
use super::walker::{Area, Walker};
use crate::monsters::Store;
use crate::partner::Partner;
use crate::random::Random;
use crate::settings::{self, Place, Settings, Size};
use crate::{NO_PARTNER, PartnerWatch, Result, growth, look};

const TICK: Duration = Duration::from_millis(33);
/// Ticks between checks for a new partner, screen size and so on.
const CHECK: u32 = 15;
const BUBBLE_TIME: Duration = Duration::from_secs(4);
/// How long the menu waits for the pointer.
const MENU_TIME: Duration = Duration::from_secs(5);
const LEFT_BUTTON: u8 = 1;
const RIGHT_BUTTON: u8 = 3;
/// Moving the pointer less than this is still a click.
const CLICK_SLACK: i32 = 4;

const MENU: [(&str, Action); 5] = [
    ("파트너 바꾸기", Action::Open("-select")),
    ("도감", Action::Open("-dex")),
    ("게임하기", Action::Open("-game")),
    ("설정", Action::Open("--settings")),
    ("끝내기", Action::Quit),
];

#[derive(Clone, Copy)]
enum Action {
    /// Run termimon with this option in a new terminal.
    Open(&'static str),
    Quit,
}

/// What other threads found.
enum News {
    Announce(String),
    /// The moving picture of the monster with this key.
    Animation(String, Animation),
}

pub fn run(partner_file: &Path) -> Result<u8> {
    let (conn, screen) = x11rb::connect(None)
        .map_err(|e| format!("화면에 연결할 수 없어요. 데스크톱에서 실행해 주세요 ({e})"))?;
    let screen = conn.setup().roots[screen].clone();
    if screen.root_depth != 24 {
        return Err(format!("{}비트 색 화면은 지원하지 않아요", screen.root_depth).into());
    }
    let mut watch = PartnerWatch::new(partner_file);
    let partner = watch.changed().ok_or(NO_PARTNER)?;

    let (sender, news) = channel();
    let announcements = sender.clone();
    // As in the terminal, `termimon -status` reports any problem with this.
    thread::spawn(move || growth::watch(|m| announcements.send(News::Announce(m)).is_ok()));

    let Some(mut desktop) = Desktop::new(&conn, &screen, partner, sender)? else {
        println!("already out");
        return Ok(0);
    };
    // `background::start` waits for this.
    println!("ready");
    for ticks in 0u32.. {
        let started = Instant::now();
        while let Some(event) = conn.poll_for_event()? {
            if let Some(Action::Quit) = desktop.handle(&event)? {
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
        conn.flush()?;
        thread::sleep(TICK.saturating_sub(started.elapsed()));
    }
    Ok(0)
}

struct Desktop<'a> {
    conn: &'a RustConnection,
    screen: &'a Screen,
    sender: Sender<News>,
    font: Font,
    area: Area,
    partner: Partner,
    animation: Animation,
    walker: Walker,
    costume: Costume,
    born: Instant,
    pet: Card,
    /// Direction and picture index the pet shows now.
    worn: Option<(bool, usize)>,
    bubble: Card,
    bubble_until: Instant,
    menu: Card,
    menu_lines: Vec<String>,
    menu_until: Instant,
    /// The menu line under the pointer.
    pointed: Option<usize>,
    hold: Option<Hold>,
    settings: Settings,
}

/// The pointer holding the pet.
struct Hold {
    /// From the pet's top-left corner.
    grip: (i32, i32),
    start: (i32, i32),
    moved: bool,
}

impl<'a> Desktop<'a> {
    /// `None` if there already is a pet on this desktop.
    fn new(
        conn: &'a RustConnection,
        screen: &'a Screen,
        partner: Partner,
        sender: Sender<News>,
    ) -> Result<Option<Self>> {
        let settings = settings::load();
        let area = walking_area(conn, screen.root)?;
        let animation = Animation::still(original(&partner));
        let costume = Costume::new(conn, screen.root, &animation, settings.size, area)?;
        let click = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE;
        let pet = Card::new(conn, screen, "termimon", click | EventMask::BUTTON_MOTION)?;
        if !claim_desktop(conn, pet.window)? {
            return Ok(None);
        }
        let bubble = Card::new(conn, screen, "termimon bubble", EventMask::NO_EVENT)?;
        // Clicks go through the bubble to whatever it covers.
        let (set, input) = (shape::SO::SET, shape::SK::INPUT);
        let order = ClipOrdering::UNSORTED;
        conn.shape_rectangles(set, input, order, bubble.window, 0, 0, &[])?;
        let desktop = Desktop {
            conn,
            screen,
            sender,
            font: Font::load()?,
            area,
            walker: Walker::new(Random::from_clock(), costume.size, area),
            costume,
            partner,
            animation,
            born: Instant::now(),
            pet,
            worn: None,
            bubble,
            bubble_until: Instant::now(),
            menu: Card::new(
                conn,
                screen,
                "termimon menu",
                click | EventMask::POINTER_MOTION,
            )?,
            menu_lines: vec![],
            menu_until: Instant::now(),
            pointed: None,
            hold: None,
            settings,
        };
        desktop.fetch_animation();
        Ok(Some(desktop))
    }

    fn handle(&mut self, event: &Event) -> Result<Option<Action>> {
        match event {
            Event::ButtonPress(e) if e.event == self.pet.window && e.detail == LEFT_BUTTON => {
                self.hold = Some(Hold {
                    grip: (e.event_x.into(), e.event_y.into()),
                    start: (e.root_x.into(), e.root_y.into()),
                    moved: false,
                });
                self.walker.grab();
            }
            Event::MotionNotify(e) if e.event == self.pet.window => {
                if let Some(hold) = &mut self.hold {
                    let (x, y) = (i32::from(e.root_x), i32::from(e.root_y));
                    let distance = (x - hold.start.0).abs().max((y - hold.start.1).abs());
                    hold.moved |= distance >= CLICK_SLACK;
                    if hold.moved {
                        self.walker.drag_to((x - hold.grip.0, y - hold.grip.1));
                    }
                }
            }
            Event::ButtonRelease(e) if e.event == self.pet.window => match e.detail {
                LEFT_BUTTON => {
                    self.walker.release();
                    if self.hold.take().is_some_and(|h| !h.moved) {
                        self.close_menu()?;
                        let brief = growth::brief(&self.partner);
                        self.say(&brief.unwrap_or_else(|e| vec![e.to_string()]))?;
                    }
                }
                RIGHT_BUTTON if self.menu.shown => self.close_menu()?,
                RIGHT_BUTTON => self.open_menu()?,
                _ => {}
            },
            Event::MotionNotify(e) if e.event == self.menu.window => {
                self.menu_until = Instant::now() + MENU_TIME;
                let pointed = self.menu_line(e.event_y);
                if pointed != self.pointed {
                    self.pointed = pointed;
                    self.draw_menu()?;
                }
            }
            Event::ButtonRelease(e) if e.event == self.menu.window && e.detail == LEFT_BUTTON => {
                if let Some(line) = self.menu_line(e.event_y) {
                    self.close_menu()?;
                    let action = MENU[line].1;
                    if let Action::Open(option) = action
                        && let Err(e) = open_terminal(option)
                    {
                        self.say(&[e.to_string(), format!("termimon {option}")])?;
                    }
                    return Ok(Some(action));
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn listen(&mut self, news: &Receiver<News>) -> Result<()> {
        for item in news.try_iter() {
            match item {
                News::Announce(text) => self.say(&[text])?,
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
        let area = walking_area(self.conn, self.screen.root)?;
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
        if new.visible != old.visible {
            self.worn = None;
            self.pet.hide(self.conn)?;
            self.bubble.hide(self.conn)?;
            self.close_menu()?;
        }
        for card in [&self.pet, &self.bubble, &self.menu] {
            // Newly opened windows may have covered it.
            let raise = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
            self.conn.configure_window(card.window, &raise)?;
        }
        Ok(())
    }

    fn animate(&mut self) -> Result<()> {
        self.walker.tick();
        let now = Instant::now();
        if self.menu.shown && now >= self.menu_until {
            self.close_menu()?;
        }
        if self.bubble.shown && now >= self.bubble_until {
            self.bubble.hide(self.conn)?;
        }
        if !self.settings.visible {
            return Ok(());
        }
        let left = self.walker.facing_left();
        let index = self.animation.at(self.born.elapsed().as_millis() as u64);
        let at = self.walker.at();
        if self.worn != Some((left, index)) {
            self.worn = Some((left, index));
            let side = &self.costume.sides[index][usize::from(!left)];
            self.pet.wear(self.conn, side, self.costume.size, at)?;
        }
        self.pet.move_to(self.conn, at)?;
        if self.bubble.shown {
            self.bubble
                .move_to(self.conn, self.above_pet(self.bubble.size))?;
        }
        Ok(())
    }

    /// Rebuilds the pictures after the animation or the screen changed.
    fn dress(&mut self) -> Result<()> {
        self.costume.discard(self.conn)?;
        let (size, area) = (self.settings.size, self.area);
        self.costume = Costume::new(self.conn, self.screen.root, &self.animation, size, area)?;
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
        if !self.settings.visible || self.menu.shown {
            return Ok(());
        }
        let picture = self.font.panel(lines, None, self.text_scale());
        let at = self.above_pet(size_of(&picture));
        self.bubble
            .show(self.conn, self.screen.root, &picture, at)?;
        self.bubble_until = Instant::now() + BUBBLE_TIME;
        Ok(())
    }

    fn open_menu(&mut self) -> Result<()> {
        self.bubble.hide(self.conn)?;
        self.menu_lines = MENU.map(|(text, _)| text.to_owned()).into();
        self.menu_until = Instant::now() + MENU_TIME;
        self.pointed = None;
        self.walker.pause(true);
        self.draw_menu()
    }

    fn close_menu(&mut self) -> Result<()> {
        self.walker.pause(false);
        self.menu.hide(self.conn)
    }

    fn draw_menu(&mut self) -> Result<()> {
        let picture = self
            .font
            .panel(&self.menu_lines, self.pointed, self.text_scale());
        let at = if self.menu.shown {
            self.menu.at
        } else {
            self.above_pet(size_of(&picture))
        };
        self.menu.show(self.conn, self.screen.root, &picture, at)
    }

    fn menu_line(&self, y: i16) -> Option<usize> {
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

/// Runs termimon with an option in a new terminal window.
fn open_terminal(option: &str) -> Result<()> {
    // The system's choice first, then common ones.
    const TERMINALS: [&[&str]; 8] = [
        &["xdg-terminal-exec"],
        &["x-terminal-emulator", "-e"],
        &["gnome-terminal", "--"],
        &["ptyxis", "--"],
        &["konsole", "-e"],
        &["kitty"],
        &["ghostty", "-e"],
        &["xterm", "-e"],
    ];
    let program = std::env::current_exe()?;
    for terminal in TERMINALS {
        let mut command = Command::new(terminal[0]);
        command.args(&terminal[1..]).arg(&program).arg(option);
        command.stdin(Stdio::null());
        command.stdout(Stdio::null()).stderr(Stdio::null());
        match command.spawn() {
            Ok(mut child) => {
                thread::spawn(move || child.wait());
                return Ok(());
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err("터미널에서 실행해 주세요".into())
}

/// The full-size picture, or the small saved one if that is gone.
fn original(partner: &Partner) -> RgbaImage {
    let store = Store::new().ok();
    let saved = store.and_then(|s| s.saved_original(partner.kind, partner.id));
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

/// A window without a frame, in the shape of a picture.
struct Card {
    window: Window,
    shown: bool,
    at: (i32, i32),
    size: (i32, i32),
}

impl Card {
    fn new(conn: &RustConnection, screen: &Screen, name: &str, events: EventMask) -> Result<Self> {
        let window = conn.generate_id()?;
        let options = CreateWindowAux::new()
            // Keeps the window manager from framing or moving it.
            .override_redirect(1)
            .event_mask(events);
        let (depth, visual) = (screen.root_depth, screen.root_visual);
        let class = WindowClass::INPUT_OUTPUT;
        conn.create_window(
            depth,
            window,
            screen.root,
            0,
            0,
            1,
            1,
            0,
            class,
            visual,
            &options,
        )?;
        let (property, text) = (AtomEnum::WM_NAME, AtomEnum::STRING);
        conn.change_property8(PropMode::REPLACE, window, property, text, name.as_bytes())?;
        Ok(Card {
            window,
            shown: false,
            at: (0, 0),
            size: (1, 1),
        })
    }

    fn show(
        &mut self,
        conn: &RustConnection,
        root: Window,
        picture: &RgbaImage,
        at: (i32, i32),
    ) -> Result<()> {
        let side = Side::new(conn, root, picture)?;
        self.wear(conn, &side, size_of(picture), at)?;
        // The window keeps it alive for as long as it is needed.
        conn.free_pixmap(side.pixels)?;
        Ok(())
    }

    fn wear(
        &mut self,
        conn: &RustConnection,
        side: &Side,
        size: (i32, i32),
        at: (i32, i32),
    ) -> Result<()> {
        if size != self.size || at != self.at {
            let place = ConfigureWindowAux::new().x(at.0).y(at.1);
            let place = place.width(size.0 as u32).height(size.1 as u32);
            conn.configure_window(self.window, &place)?;
            (self.size, self.at) = (size, at);
        }
        let look = ChangeWindowAttributesAux::new().background_pixmap(side.pixels);
        conn.change_window_attributes(self.window, &look)?;
        let (set, bounding) = (shape::SO::SET, shape::SK::BOUNDING);
        let order = ClipOrdering::YX_BANDED;
        conn.shape_rectangles(set, bounding, order, self.window, 0, 0, &side.outline)?;
        conn.clear_area(false, self.window, 0, 0, 0, 0)?;
        if !self.shown {
            self.shown = true;
            conn.map_window(self.window)?;
        }
        Ok(())
    }

    fn move_to(&mut self, conn: &RustConnection, at: (i32, i32)) -> Result<()> {
        if at != self.at {
            self.at = at;
            let place = ConfigureWindowAux::new().x(at.0).y(at.1);
            conn.configure_window(self.window, &place)?;
        }
        Ok(())
    }

    fn hide(&mut self, conn: &RustConnection) -> Result<()> {
        if self.shown {
            self.shown = false;
            conn.unmap_window(self.window)?;
        }
        Ok(())
    }
}

/// Allows one desktop pet at a time. X11 undoes this when the program ends.
fn claim_desktop(conn: &RustConnection, window: Window) -> Result<bool> {
    let selection = conn.intern_atom(false, b"_TERMIMON_PET")?.reply()?.atom;
    if conn.get_selection_owner(selection)?.reply()?.owner != x11rb::NONE {
        return Ok(false);
    }
    conn.set_selection_owner(window, selection, x11rb::CURRENT_TIME)?;
    Ok(true)
}

/// The main monitor without docks and panels.
fn walking_area(conn: &RustConnection, root: Window) -> Result<Area> {
    let monitors = conn.randr_get_monitors(root, true)?.reply()?.monitors;
    let main = monitors.iter().find(|m| m.primary).or(monitors.first());
    let main = main.ok_or("모니터를 찾을 수 없어요")?;
    let monitor = Area {
        left: main.x.into(),
        top: main.y.into(),
        right: i32::from(main.x) + i32::from(main.width),
        bottom: i32::from(main.y) + i32::from(main.height),
    };
    let property = conn.intern_atom(false, b"_NET_WORKAREA")?.reply()?.atom;
    let free = conn
        .get_property(false, root, property, AtomEnum::CARDINAL, 0, 4)?
        .reply()?;
    let free: Vec<_> = free.value32().into_iter().flatten().collect();
    Ok(match free[..] {
        [x, y, width, height] => without_panels(monitor, [x, y, width, height]),
        _ => monitor,
    })
}

fn without_panels(monitor: Area, [x, y, width, height]: [u32; 4]) -> Area {
    let [x, y, width, height] = [x, y, width, height].map(|n| n as i32);
    let both = Area {
        left: monitor.left.max(x),
        top: monitor.top.max(y),
        right: monitor.right.min(x + width),
        bottom: monitor.bottom.min(y + height),
    };
    if both.left < both.right && both.top < both.bottom {
        both
    } else {
        monitor
    }
}

/// Every picture of the partner, stored in the X server.
struct Costume {
    size: (i32, i32),
    /// Facing left and right, for each picture of the animation.
    sides: Vec<[Side; 2]>,
}

struct Side {
    pixels: Pixmap,
    /// The parts of the window that exist at all.
    outline: Vec<Rectangle>,
}

impl Costume {
    fn new(
        conn: &RustConnection,
        root: Window,
        animation: &Animation,
        size: Size,
        area: Area,
    ) -> Result<Self> {
        let screen_height = (area.bottom - area.top).max(1) as u32;
        let mut pixels = (1, 1);
        let sides = animation.pictures.iter().map(|picture| {
            let picture = enlarge(picture, size, screen_height);
            pixels = size_of(&picture);
            Ok([
                Side::new(conn, root, &picture)?,
                Side::new(conn, root, &imageops::flip_horizontal(&picture))?,
            ])
        });
        let sides = sides.collect::<Result<_>>()?;
        Ok(Costume {
            size: pixels,
            sides,
        })
    }

    fn discard(&self, conn: &RustConnection) -> Result<()> {
        for side in self.sides.iter().flatten() {
            conn.free_pixmap(side.pixels)?;
        }
        Ok(())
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

impl Side {
    fn new(conn: &RustConnection, root: Window, picture: &RgbaImage) -> Result<Self> {
        let (width, height) = (picture.width().try_into()?, picture.height().try_into()?);
        let pixels = conn.generate_id()?;
        conn.create_pixmap(24, pixels, root, width, height)?;
        let gc = conn.generate_id()?;
        conn.create_gc(gc, pixels, &CreateGCAux::new())?;
        let little_endian = conn.setup().image_byte_order == ImageOrder::LSB_FIRST;
        // Row by row, as the size of one request is limited.
        for (y, row) in picture.rows().enumerate() {
            let data: Vec<_> = row
                .flat_map(|p| {
                    let [r, g, b, _] = p.0;
                    if little_endian {
                        [b, g, r, 0]
                    } else {
                        [0, r, g, b]
                    }
                })
                .collect();
            let format = ImageFormat::Z_PIXMAP;
            conn.put_image(format, pixels, gc, width, 1, 0, y.try_into()?, 0, 24, &data)?;
        }
        conn.free_gc(gc)?;
        Ok(Side {
            pixels,
            outline: outline(picture),
        })
    }
}

/// Rectangles covering exactly the visible pixels, from top to bottom.
fn outline(picture: &RgbaImage) -> Vec<Rectangle> {
    let mut rectangles = vec![];
    for (y, row) in picture.rows().enumerate() {
        let solid: Vec<_> = row.map(|p| p[3] > 127).collect();
        let mut x = 0;
        for run in solid.chunk_by(|a, b| a == b) {
            if run[0] {
                rectangles.push(Rectangle {
                    x,
                    y: y as i16,
                    width: run.len() as u16,
                    height: 1,
                });
            }
            x += run.len() as i16;
        }
    }
    rectangles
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

    #[test]
    fn outline_covers_exactly_the_visible_pixels() {
        let rows = ["##..#", ".....", "...##"];
        let picture = RgbaImage::from_fn(5, 3, |x, y| {
            let solid = rows[y as usize].as_bytes()[x as usize] == b'#';
            Rgba([1, 2, 3, if solid { 255 } else { 0 }])
        });
        let found: Vec<_> = outline(&picture)
            .iter()
            .map(|r| (r.x, r.y, r.width, r.height))
            .collect();
        assert_eq!(found, [(0, 0, 2, 1), (4, 0, 1, 1), (3, 2, 2, 1)]);
    }

    #[test]
    fn stays_clear_of_panels_on_the_main_monitor() {
        let monitor = Area {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let free = without_panels(monitor, [70, 30, 1850, 1050]);
        assert_eq!(
            (free.left, free.top, free.right, free.bottom),
            (70, 30, 1920, 1080)
        );
        // Covers every monitor, not just the main one.
        assert_eq!(without_panels(monitor, [0, 0, 5000, 1080]), monitor);
        // Makes no sense.
        assert_eq!(without_panels(monitor, [3000, 0, 100, 100]), monitor);
        assert_eq!(without_panels(monitor, [0, 0, 0, 0]), monitor);
    }
}
