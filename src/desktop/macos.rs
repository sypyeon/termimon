//! Windows on macOS.
//!
//! Positions in the other modules count from the top of the main screen, but
//! from its bottom in AppKit.

use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
use std::ptr::null;

use image::RgbaImage;
use objc2::rc::{Retained, autoreleasepool};
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_core_foundation::{CFData, CFRetained};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo,
    kCGColorSpaceSRGB,
};
use objc2_foundation::{NSDefaultRunLoopMode, NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CALayer, CATransaction, kCAFilterNearest};

use super::lock;
use super::pet::{Event, Part, What};
use super::walker::Area;
use crate::Result;

pub struct System {
    app: Retained<NSApplication>,
    /// In the order of `Part::ALL`.
    windows: [Card; 3],
    /// Where the left button went down.
    pressed: Option<Part>,
    pointer: (i32, i32),
    _lock: File,
}

struct Card {
    window: Retained<NSPanel>,
    layer: Retained<CALayer>,
    /// What is shown now, if anything.
    picture: Option<Picture>,
    at: (i32, i32),
}

#[derive(Clone)]
pub struct Picture {
    image: CFRetained<CGImage>,
    size: (i32, i32),
    /// Which pixels are visible, row by row.
    solid: std::rc::Rc<[bool]>,
}

impl Picture {
    fn covers(&self, at: (i32, i32)) -> bool {
        let inside = |n, size| (0..size).contains(&n);
        inside(at.0, self.size.0)
            && inside(at.1, self.size.1)
            && self.solid[(at.1 * self.size.0 + at.0) as usize]
    }
}

impl System {
    /// `None` if there already is a pet on this desktop.
    pub fn connect() -> Result<Option<Self>> {
        let main = MainThreadMarker::new().ok_or("not the main thread")?;
        if NSScreen::screens(main).is_empty() {
            return Err("화면에 연결할 수 없어요. 데스크톱에서 실행해 주세요".into());
        }
        let Some(lock) = lock::claim()? else {
            return Ok(None);
        };
        let app = NSApplication::sharedApplication(main);
        // No icon in the Dock and no menu bar.
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        app.finishLaunching();
        Ok(Some(System {
            app,
            windows: Part::ALL.map(|_| Card::new(main)),
            pressed: None,
            pointer: (0, 0),
            _lock: lock,
        }))
    }

    /// The main screen without the menu bar and the Dock.
    pub fn area(&self) -> Result<Area> {
        autoreleasepool(|_| {
            let screen = main_screen()?;
            let (whole, free) = (screen.frame(), screen.visibleFrame());
            let bottom = whole.size.height - free.origin.y;
            Ok(Area {
                left: free.origin.x as i32,
                top: (bottom - free.size.height) as i32,
                right: (free.origin.x + free.size.width) as i32,
                bottom: bottom as i32,
            })
        })
    }

    pub fn picture(&self, picture: &RgbaImage) -> Result<Picture> {
        let (width, height) = picture.dimensions();
        let solid = picture.pixels().map(|p| p[3] > 127).collect();
        let provider = CGDataProvider::with_cf_data(Some(&CFData::from_bytes(picture)));
        // SAFETY: a constant of the system.
        let colours = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }));
        let (width, height) = (width as usize, height as usize);
        // SAFETY: the provider has 4 bytes for each pixel, and no `decode`
        // array is needed.
        let image = unsafe {
            CGImage::new(
                width,
                height,
                8,
                32,
                width * 4,
                colours.as_deref(),
                CGBitmapInfo(CGImageAlphaInfo::Last.0),
                provider.as_deref(),
                null(),
                false,
                CGColorRenderingIntent::RenderingIntentDefault,
            )
        };
        Ok(Picture {
            image: image.ok_or("could not make a picture")?,
            size: (width as i32, height as i32),
            solid,
        })
    }

    pub fn show(&mut self, part: Part, picture: &Picture, at: (i32, i32)) -> Result<()> {
        autoreleasepool(|_| {
            let top = main_screen()?.frame().size.height;
            let card = &mut self.windows[part as usize];
            let (width, height) = (f64::from(picture.size.0), f64::from(picture.size.1));
            let corner = NSPoint::new(f64::from(at.0), top - f64::from(at.1) - height);
            // At once instead of fading over.
            CATransaction::begin();
            CATransaction::setDisableActions(true);
            let frame = NSRect::new(corner, NSSize::new(width, height));
            card.window.setFrame_display(frame, false);
            // SAFETY: layers accept a CGImage.
            unsafe { card.layer.setContents(Some(picture.image.as_ref())) };
            CATransaction::commit();
            if card.picture.is_none() {
                card.window.orderFrontRegardless();
            }
            card.picture = Some(picture.clone());
            card.at = at;
            Ok(())
        })
    }

    pub fn move_to(&mut self, part: Part, at: (i32, i32)) -> Result<()> {
        autoreleasepool(|_| {
            let top = main_screen()?.frame().size.height;
            let card = &mut self.windows[part as usize];
            let corner = NSPoint::new(f64::from(at.0), top - f64::from(at.1));
            card.window.setFrameTopLeftPoint(corner);
            card.at = at;
            Ok(())
        })
    }

    pub fn hide(&mut self, part: Part) -> Result<()> {
        let card = &mut self.windows[part as usize];
        card.picture = None;
        card.window.orderOut(None);
        Ok(())
    }

    pub fn raise(&self) -> Result<()> {
        // Their level keeps them above other windows.
        Ok(())
    }

    /// What happened since the last call.
    pub fn events(&mut self) -> Result<Vec<Event>> {
        autoreleasepool(|_| {
            let top = main_screen()?.frame().size.height;
            let mut events = vec![];
            // SAFETY: a constant of the system.
            let mode = unsafe { NSDefaultRunLoopMode };
            while let Some(event) = self.app.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::Any,
                None,
                mode,
                true,
            ) {
                let what = match event.r#type() {
                    NSEventType::LeftMouseDown => What::Pressed,
                    NSEventType::LeftMouseUp => What::Released,
                    NSEventType::RightMouseUp => What::RightClicked,
                    _ => {
                        self.app.sendEvent(&event);
                        continue;
                    }
                };
                let number = event.windowNumber();
                let parts = Part::ALL.into_iter();
                let under = parts
                    .filter(|&p| self.windows[p as usize].window.windowNumber() == number)
                    .next();
                let part = match what {
                    What::Pressed => {
                        self.pressed = under;
                        under
                    }
                    What::Released => self.pressed.take().or(under),
                    _ => under,
                };
                if let Some(part) = part {
                    events.push(self.event(what, part, pointer(top)));
                }
            }
            // Other programs get the pointer's movements, so ask instead.
            let pointer = pointer(top);
            if pointer != self.pointer {
                self.pointer = pointer;
                let part = self
                    .pressed
                    .or(self.covers(Part::Menu).then_some(Part::Menu));
                events.extend(part.map(|part| self.event(What::Moved, part, pointer)));
            }
            // Clicks beside the visible pixels go to whatever is behind.
            for part in [Part::Pet, Part::Menu] {
                let ours = self.pressed == Some(part) || self.covers(part);
                self.windows[part as usize]
                    .window
                    .setIgnoresMouseEvents(!ours);
            }
            Ok(events)
        })
    }

    fn event(&self, what: What, part: Part, on_screen: (i32, i32)) -> Event {
        let corner = self.windows[part as usize].at;
        Event {
            what,
            part,
            at: (on_screen.0 - corner.0, on_screen.1 - corner.1),
            on_screen,
        }
    }

    /// Whether the pointer is on a visible pixel of this window.
    fn covers(&self, part: Part) -> bool {
        let card = &self.windows[part as usize];
        let at = (self.pointer.0 - card.at.0, self.pointer.1 - card.at.1);
        card.picture.as_ref().is_some_and(|p| p.covers(at))
    }
}

impl Card {
    fn new(main: MainThreadMarker) -> Self {
        let window = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(main),
            NSRect::new(NSPoint::new(0., 0.), NSSize::new(1., 1.)),
            // Clicking it leaves the keyboard with the program in use.
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setHasShadow(false);
        window.setLevel(NSFloatingWindowLevel);
        window.setHidesOnDeactivate(false);
        window.setIgnoresMouseEvents(true);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        let layer = CALayer::new();
        // SAFETY: a constant of the system.
        layer.setMagnificationFilter(unsafe { kCAFilterNearest });
        let view = NSView::new(main);
        view.setLayer(Some(&layer));
        view.setWantsLayer(true);
        window.setContentView(Some(&view));
        Card {
            window,
            layer,
            picture: None,
            at: (0, 0),
        }
    }
}

/// The one with the menu bar, where positions count from.
fn main_screen() -> Result<Retained<NSScreen>> {
    let main = MainThreadMarker::new().ok_or("not the main thread")?;
    let screen = NSScreen::screens(main).firstObject();
    Ok(screen.ok_or("모니터를 찾을 수 없어요")?)
}

/// Where the pointer is, given the height of the main screen.
fn pointer(top: f64) -> (i32, i32) {
    let at = NSEvent::mouseLocation();
    (at.x.floor() as i32, (top - at.y).floor() as i32)
}

/// Runs termimon with an option in a new terminal window.
pub fn open_terminal(option: &str) -> Result<()> {
    // macOS opens files with this ending in the user's terminal. Asking the
    // terminal directly would need the user's permission first.
    let program = std::env::current_exe()?;
    let program = program.to_str().ok_or("unusual program path")?;
    let program = program.replace('\'', r"'\''");
    let folder = dirs::cache_dir().ok_or("no cache folder")?.join("termimon");
    fs::create_dir_all(&folder)?;
    let file = folder.join("open.command");
    fs::write(&file, format!("#!/bin/sh\nexec '{program}' {option}\n"))?;
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755))?;
    let null = Stdio::null;
    let opened = Command::new("open")
        .arg(&file)
        .stdin(null())
        .stdout(null())
        .stderr(null())
        .status()?;
    if opened.success() {
        Ok(())
    } else {
        Err("터미널에서 실행해 주세요".into())
    }
}
