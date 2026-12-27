//! Windows on X11.
//!
//! X11 rather than Wayland, which lets no program place its own window or
//! keep it on top. Wayland desktops run X11 programs too.

use std::io::ErrorKind;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::thread;

use image::RgbaImage;
use x11rb::connection::Connection;
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::pet::{Event, Part, What};
use super::walker::Area;
use crate::Result;

const LEFT_BUTTON: u8 = 1;
const RIGHT_BUTTON: u8 = 3;

pub struct System {
    conn: Rc<RustConnection>,
    root: Window,
    /// In the order of `Part::ALL`.
    windows: [Window; 3],
}

/// A picture stored in the X server.
pub struct Picture {
    conn: Rc<RustConnection>,
    pixels: Pixmap,
    size: (u16, u16),
    /// The parts of the window that exist at all.
    outline: Vec<Rectangle>,
}

impl Drop for Picture {
    fn drop(&mut self) {
        // Windows showing it keep it alive for as long as they need it.
        let _ = self.conn.free_pixmap(self.pixels);
    }
}

impl System {
    /// `None` if there already is a pet on this desktop.
    pub fn connect() -> Result<Option<Self>> {
        let (conn, screen) = x11rb::connect(None)
            .map_err(|e| format!("화면에 연결할 수 없어요. 데스크톱에서 실행해 주세요 ({e})"))?;
        let screen = conn.setup().roots[screen].clone();
        if screen.root_depth != 24 {
            return Err(format!("{}비트 색 화면은 지원하지 않아요", screen.root_depth).into());
        }
        let click = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE;
        let windows = [
            window(&conn, &screen, "termimon", click | EventMask::BUTTON_MOTION)?,
            window(&conn, &screen, "termimon bubble", EventMask::NO_EVENT)?,
            window(
                &conn,
                &screen,
                "termimon menu",
                click | EventMask::POINTER_MOTION,
            )?,
        ];
        let system = System {
            conn: Rc::new(conn),
            root: screen.root,
            windows,
        };
        if !claim_desktop(&system.conn, system.window(Part::Pet))? {
            return Ok(None);
        }
        // Clicks go through the bubble.
        let (set, input) = (shape::SO::SET, shape::SK::INPUT);
        let (order, bubble) = (ClipOrdering::UNSORTED, system.window(Part::Bubble));
        system
            .conn
            .shape_rectangles(set, input, order, bubble, 0, 0, &[])?;
        Ok(Some(system))
    }

    fn window(&self, part: Part) -> Window {
        self.windows[part as usize]
    }

    /// The main monitor without docks and panels.
    pub fn area(&self) -> Result<Area> {
        walking_area(&self.conn, self.root)
    }

    pub fn picture(&self, picture: &RgbaImage) -> Result<Picture> {
        let (width, height) = (picture.width().try_into()?, picture.height().try_into()?);
        let conn = &self.conn;
        let pixels = conn.generate_id()?;
        conn.create_pixmap(24, pixels, self.root, width, height)?;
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
        Ok(Picture {
            conn: Rc::clone(conn),
            pixels,
            size: (width, height),
            outline: outline(picture),
        })
    }

    pub fn show(&self, part: Part, picture: &Picture, at: (i32, i32)) -> Result<()> {
        let (conn, window) = (&self.conn, self.window(part));
        let place = ConfigureWindowAux::new().x(at.0).y(at.1);
        let place = place.width(u32::from(picture.size.0));
        conn.configure_window(window, &place.height(u32::from(picture.size.1)))?;
        let look = ChangeWindowAttributesAux::new().background_pixmap(picture.pixels);
        conn.change_window_attributes(window, &look)?;
        let (set, bounding) = (shape::SO::SET, shape::SK::BOUNDING);
        let order = ClipOrdering::YX_BANDED;
        conn.shape_rectangles(set, bounding, order, window, 0, 0, &picture.outline)?;
        conn.clear_area(false, window, 0, 0, 0, 0)?;
        conn.map_window(window)?;
        Ok(conn.flush()?)
    }

    pub fn move_to(&self, part: Part, at: (i32, i32)) -> Result<()> {
        let place = ConfigureWindowAux::new().x(at.0).y(at.1);
        self.conn.configure_window(self.window(part), &place)?;
        Ok(self.conn.flush()?)
    }

    pub fn hide(&self, part: Part) -> Result<()> {
        self.conn.unmap_window(self.window(part))?;
        Ok(self.conn.flush()?)
    }

    pub fn raise(&self) -> Result<()> {
        let raise = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
        for window in self.windows {
            self.conn.configure_window(window, &raise)?;
        }
        Ok(self.conn.flush()?)
    }

    /// What happened since the last call.
    pub fn events(&self) -> Result<Vec<Event>> {
        let mut events = vec![];
        while let Some(event) = self.conn.poll_for_event()? {
            let (what, window, at, on_screen) = match event {
                XEvent::ButtonPress(e) if e.detail == LEFT_BUTTON => {
                    let (at, root) = ((e.event_x, e.event_y), (e.root_x, e.root_y));
                    (What::Pressed, e.event, at, root)
                }
                XEvent::ButtonRelease(e) => {
                    let what = match e.detail {
                        LEFT_BUTTON => What::Released,
                        RIGHT_BUTTON => What::RightClicked,
                        _ => continue,
                    };
                    (what, e.event, (e.event_x, e.event_y), (e.root_x, e.root_y))
                }
                XEvent::MotionNotify(e) => {
                    let (at, root) = ((e.event_x, e.event_y), (e.root_x, e.root_y));
                    (What::Moved, e.event, at, root)
                }
                _ => continue,
            };
            if let Some(part) = Part::ALL.into_iter().find(|&p| self.window(p) == window) {
                events.push(Event {
                    what,
                    part,
                    at: (at.0.into(), at.1.into()),
                    on_screen: (on_screen.0.into(), on_screen.1.into()),
                });
            }
        }
        Ok(events)
    }
}

/// A window without a frame.
fn window(conn: &RustConnection, screen: &Screen, name: &str, events: EventMask) -> Result<Window> {
    let window = conn.generate_id()?;
    let options = CreateWindowAux::new()
        // Keeps the window manager from framing or moving it.
        .override_redirect(1)
        .event_mask(events);
    let (depth, visual, root) = (screen.root_depth, screen.root_visual, screen.root);
    let class = WindowClass::INPUT_OUTPUT;
    conn.create_window(depth, window, root, 0, 0, 1, 1, 0, class, visual, &options)?;
    let (property, text) = (AtomEnum::WM_NAME, AtomEnum::STRING);
    conn.change_property8(PropMode::REPLACE, window, property, text, name.as_bytes())?;
    Ok(window)
}

/// Runs termimon with an option in a new terminal window.
pub fn open_terminal(option: &str) -> Result<()> {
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
    use image::Rgba;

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
