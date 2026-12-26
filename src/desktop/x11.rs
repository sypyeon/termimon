//! The desktop pet's window.
//!
//! X11 rather than Wayland, which lets no program place its own window or
//! keep it on top. Wayland desktops run X11 programs too.

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use image::{Rgba, RgbaImage, imageops};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::walker::{Area, Walker};
use crate::monsters::Store;
use crate::partner::Partner;
use crate::random::Random;
use crate::{NO_PARTNER, PartnerWatch, Result, look};

const TICK: Duration = Duration::from_millis(33);
/// Ticks between checks for a new partner, screen size and so on.
const CHECK: u32 = 15;
/// The pet's largest side is this fraction of the screen's height.
const SCREEN_FRACTION: i32 = 6;
const LEFT_BUTTON: u8 = 1;
const RIGHT_BUTTON: u8 = 3;

pub fn run(partner_file: &Path, hidden_file: &Path) -> Result<u8> {
    let (conn, screen) = x11rb::connect(None)
        .map_err(|e| format!("화면에 연결할 수 없어요. 데스크톱에서 실행해 주세요 ({e})"))?;
    let screen = &conn.setup().roots[screen];
    if screen.root_depth != 24 {
        return Err(format!("{}비트 색 화면은 지원하지 않아요", screen.root_depth).into());
    }
    let mut watch = PartnerWatch::new(partner_file);
    let partner = watch.changed().ok_or(NO_PARTNER)?;

    let mut area = walking_area(&conn, screen.root)?;
    let mut picture = original(&partner);
    let mut costume = Costume::new(&conn, screen.root, &picture, area)?;
    let mut walker = Walker::new(Random::from_clock(), costume.size, area);
    let window = create_window(&conn, screen, &costume, walker.at())?;
    claim_desktop(&conn, window)?;
    costume.wear(&conn, window, walker.facing_left())?;
    println!(
        "{} 등장! 끌어서 옮길 수 있어요. 오른쪽 클릭하거나 Ctrl+C를 누르면 끝나요.",
        partner.name
    );

    let mut shown = false;
    // Where the pointer holds the pet, from its top-left corner.
    let mut hold = None;
    for ticks in 0u32.. {
        let started = Instant::now();
        let before = (walker.at(), walker.facing_left());
        while let Some(event) = conn.poll_for_event()? {
            match event {
                Event::ButtonPress(e) if e.detail == LEFT_BUTTON => {
                    hold = Some((i32::from(e.event_x), i32::from(e.event_y)));
                    walker.grab();
                }
                Event::MotionNotify(e) => {
                    if let Some((x, y)) = hold {
                        walker.drag_to((i32::from(e.root_x) - x, i32::from(e.root_y) - y));
                    }
                }
                Event::ButtonRelease(e) if e.detail == LEFT_BUTTON => {
                    hold = None;
                    walker.release();
                }
                Event::ButtonRelease(e) if e.detail == RIGHT_BUTTON => return Ok(0),
                _ => {}
            }
        }
        walker.tick();

        if ticks % CHECK == 0 {
            let new_partner = watch.changed();
            let new_area = walking_area(&conn, screen.root)?;
            if new_partner.is_some() || new_area != area {
                if let Some(partner) = new_partner {
                    picture = original(&partner);
                }
                area = new_area;
                costume.discard(&conn)?;
                costume = Costume::new(&conn, screen.root, &picture, area)?;
                walker.set_area(area);
                walker.set_size(costume.size);
                let (width, height) = costume.size;
                let size = ConfigureWindowAux::new();
                conn.configure_window(window, &size.width(width as u32).height(height as u32))?;
                costume.wear(&conn, window, walker.facing_left())?;
            }
            let wanted = !hidden_file.exists();
            if wanted != shown {
                shown = wanted;
                if shown {
                    conn.map_window(window)?;
                } else {
                    conn.unmap_window(window)?;
                }
            }
            // Newly opened windows may have covered it.
            let raise = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
            conn.configure_window(window, &raise)?;
        }

        if walker.facing_left() != before.1 {
            costume.wear(&conn, window, walker.facing_left())?;
        }
        if walker.at() != before.0 {
            let (x, y) = walker.at();
            conn.configure_window(window, &ConfigureWindowAux::new().x(x).y(y))?;
        }
        conn.flush()?;
        thread::sleep(TICK.saturating_sub(started.elapsed()));
    }
    Ok(0)
}

/// The full-size picture, or the small saved one if that is gone.
fn original(partner: &Partner) -> RgbaImage {
    let store = Store::new().ok();
    let saved = store.and_then(|s| s.saved_original(partner.kind, partner.id));
    saved.unwrap_or_else(|| {
        let sprite = &partner.sprite;
        RgbaImage::from_fn(sprite[0].len() as u32, sprite.len() as u32, |x, y| {
            let colour = sprite[y as usize][x as usize];
            Rgba(colour.map_or([0; 4], |[r, g, b]| [r, g, b, 255]))
        })
    })
}

fn create_window(
    conn: &RustConnection,
    screen: &Screen,
    costume: &Costume,
    (x, y): (i32, i32),
) -> Result<Window> {
    let window = conn.generate_id()?;
    let options = CreateWindowAux::new()
        // Keeps the window manager from framing or moving it.
        .override_redirect(1)
        .event_mask(EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::BUTTON_MOTION);
    conn.create_window(
        screen.root_depth,
        window,
        screen.root,
        x.try_into()?,
        y.try_into()?,
        costume.size.0.try_into()?,
        costume.size.1.try_into()?,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &options,
    )?;
    let (property, text) = (AtomEnum::WM_NAME, AtomEnum::STRING);
    conn.change_property8(PropMode::REPLACE, window, property, text, b"termimon")?;
    Ok(window)
}

/// Allows one desktop pet at a time. X11 undoes this when the program ends.
fn claim_desktop(conn: &RustConnection, window: Window) -> Result<()> {
    let selection = conn.intern_atom(false, b"_TERMIMON_PET")?.reply()?.atom;
    if conn.get_selection_owner(selection)?.reply()?.owner != x11rb::NONE {
        return Err("이미 데스크톱에 나와 있어요 (끝내려면 펫을 오른쪽 클릭)".into());
    }
    conn.set_selection_owner(window, selection, x11rb::CURRENT_TIME)?;
    Ok(())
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

/// The partner's picture, stored in the X server for both directions.
struct Costume {
    size: (i32, i32),
    left: Side,
    right: Side,
}

struct Side {
    pixels: Pixmap,
    /// The parts of the window that exist at all.
    outline: Vec<Rectangle>,
}

impl Costume {
    fn new(conn: &RustConnection, root: Window, picture: &RgbaImage, area: Area) -> Result<Self> {
        let side = ((area.bottom - area.top) / SCREEN_FRACTION).max(16) as u32;
        let picture = look::fill(picture, (side, side));
        Ok(Costume {
            size: (picture.width() as i32, picture.height() as i32),
            left: Side::new(conn, root, &picture)?,
            right: Side::new(conn, root, &imageops::flip_horizontal(&picture))?,
        })
    }

    fn wear(&self, conn: &RustConnection, window: Window, facing_left: bool) -> Result<()> {
        let side = if facing_left { &self.left } else { &self.right };
        conn.change_window_attributes(
            window,
            &ChangeWindowAttributesAux::new().background_pixmap(side.pixels),
        )?;
        conn.shape_rectangles(
            shape::SO::SET,
            shape::SK::BOUNDING,
            ClipOrdering::YX_BANDED,
            window,
            0,
            0,
            &side.outline,
        )?;
        conn.clear_area(false, window, 0, 0, 0, 0)?;
        Ok(())
    }

    fn discard(&self, conn: &RustConnection) -> Result<()> {
        conn.free_pixmap(self.left.pixels)?;
        conn.free_pixmap(self.right.pixels)?;
        Ok(())
    }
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
