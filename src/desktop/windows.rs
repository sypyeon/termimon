//! Windows on Windows.
//!
//! Layered ones: they show what is behind them wherever the picture is
//! transparent, and clicks go through there too.

use std::fs::File;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};

use image::RgbaImage;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::lock;
use super::pet::{Event, Part, What};
use super::walker::Area;
use crate::Result;

pub struct System {
    /// In the order of `Part::ALL`.
    windows: [HWND; 3],
    _lock: File,
}

pub struct Picture {
    bitmap: HBITMAP,
    size: SIZE,
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: `System::picture` made it, and nothing else frees it.
        unsafe { DeleteObject(self.bitmap) };
    }
}

impl System {
    /// `None` if there already is a pet on this desktop.
    pub fn connect() -> Result<Option<Self>> {
        let Some(lock) = lock::claim()? else {
            return Ok(None);
        };
        let class_name = wide("termimon");
        // SAFETY: every pointer is to something that lives until the call
        // returns, and the class is registered before it is used.
        unsafe {
            // Positions in real pixels, and no blurry enlarging.
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let mut class: WNDCLASSW = zeroed();
            class.lpfnWndProc = Some(DefWindowProcW);
            class.hInstance = GetModuleHandleW(null());
            class.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
            class.lpszClassName = class_name.as_ptr();
            if RegisterClassW(&class) == 0 {
                return Err(last_error());
            }
            let mut windows = [null_mut(); 3];
            for part in Part::ALL {
                // Not in the taskbar, and never taking the keyboard away.
                let mut style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
                if part == Part::Bubble {
                    style |= WS_EX_TRANSPARENT;
                }
                let (class, instance) = (class.lpszClassName, class.hInstance);
                let window = CreateWindowExW(
                    style,
                    class,
                    class,
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    null_mut(),
                    null_mut(),
                    instance,
                    null(),
                );
                if window.is_null() {
                    return Err(last_error());
                }
                windows[part as usize] = window;
            }
            Ok(Some(System {
                windows,
                _lock: lock,
            }))
        }
    }

    fn window(&self, part: Part) -> HWND {
        self.windows[part as usize]
    }

    /// The main monitor without the taskbar.
    pub fn area(&self) -> Result<Area> {
        // SAFETY: this action fills in a RECT.
        unsafe {
            let mut free: RECT = zeroed();
            check(SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                (&raw mut free).cast(),
                0,
            ))?;
            Ok(Area {
                left: free.left,
                top: free.top,
                right: free.right,
                bottom: free.bottom,
            })
        }
    }

    pub fn picture(&self, picture: &RgbaImage) -> Result<Picture> {
        let size = SIZE {
            cx: picture.width().try_into()?,
            cy: picture.height().try_into()?,
        };
        // Blue first. Invisible pixels have to be all zero.
        let pixels: Vec<u8> = picture
            .pixels()
            .flat_map(|p| {
                let [r, g, b, a] = p.0;
                if a > 127 { [b, g, r, 255] } else { [0; 4] }
            })
            .collect();
        // SAFETY: `bits` points to the new bitmap's memory, which is 4 bytes
        // for each of its pixels, just like `pixels`.
        unsafe {
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.cx,
                // From top to bottom.
                biHeight: -size.cy,
                biPlanes: 1,
                biBitCount: 32,
                ..zeroed()
            };
            let mut bits = null_mut();
            let bitmap =
                CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                return Err(last_error());
            }
            bits.cast::<u8>()
                .copy_from_nonoverlapping(pixels.as_ptr(), pixels.len());
            Ok(Picture { bitmap, size })
        }
    }

    pub fn show(&self, part: Part, picture: &Picture, at: (i32, i32)) -> Result<()> {
        let window = self.window(part);
        let at = POINT { x: at.0, y: at.1 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: the window and the bitmap exist as long as `self` and
        // `picture`, and the context is given back unchanged.
        unsafe {
            let context = CreateCompatibleDC(null_mut());
            let before = SelectObject(context, picture.bitmap);
            let updated = check(UpdateLayeredWindow(
                window,
                null_mut(),
                &at,
                &picture.size,
                context,
                &POINT { x: 0, y: 0 },
                0,
                &blend,
                ULW_ALPHA,
            ));
            SelectObject(context, before);
            DeleteDC(context);
            updated?;
            ShowWindow(window, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }

    pub fn move_to(&self, part: Part, at: (i32, i32)) -> Result<()> {
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        // SAFETY: passes no pointers to memory.
        check(unsafe { SetWindowPos(self.window(part), null_mut(), at.0, at.1, 0, 0, flags) })
    }

    pub fn hide(&self, part: Part) -> Result<()> {
        // SAFETY: passes no pointers to memory. Says if it was visible.
        unsafe { ShowWindow(self.window(part), SW_HIDE) };
        Ok(())
    }

    pub fn raise(&self) -> Result<()> {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        for window in self.windows {
            // SAFETY: passes no pointers to memory.
            check(unsafe { SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, flags) })?;
        }
        Ok(())
    }

    /// What happened since the last call.
    pub fn events(&self) -> Result<Vec<Event>> {
        let mut events = vec![];
        // SAFETY: `message` is valid for the calls it is passed to.
        unsafe {
            let mut message: MSG = zeroed();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                let what = match message.message {
                    WM_LBUTTONDOWN => Some(What::Pressed),
                    WM_LBUTTONUP => Some(What::Released),
                    WM_RBUTTONUP => Some(What::RightClicked),
                    WM_MOUSEMOVE => Some(What::Moved),
                    _ => None,
                };
                let parts = Part::ALL.into_iter();
                let part = parts.clone().find(|&p| self.window(p) == message.hwnd);
                if let (Some(what), Some(part)) = (what, part) {
                    match what {
                        // Keeps the events coming outside the window.
                        What::Pressed => drop(SetCapture(message.hwnd)),
                        What::Released => drop(ReleaseCapture()),
                        _ => {}
                    }
                    // Two signed 16-bit numbers.
                    let at = (
                        i32::from(message.lParam as i16),
                        i32::from((message.lParam >> 16) as i16),
                    );
                    let on_screen = (message.pt.x, message.pt.y);
                    events.push(Event {
                        what,
                        part,
                        at,
                        on_screen,
                    });
                }
                DispatchMessageW(&message);
            }
            // Something asked the program to close.
            if IsWindow(self.window(Part::Pet)) == 0 {
                return Err("펫의 창이 닫혔어요".into());
            }
        }
        Ok(events)
    }
}

/// Runs termimon with an option in a new terminal window.
pub fn open_terminal(option: &str) -> Result<()> {
    let program = std::env::current_exe()?;
    let program = wide(program.to_str().ok_or("unusual program path")?);
    let (open, option) = (wide("open"), wide(option));
    // The pet has no terminal, so Windows opens the user's usual one.
    // SAFETY: the texts end with a zero and live until the call returns.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            open.as_ptr(),
            program.as_ptr(),
            option.as_ptr(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    // As documented, whatever this is.
    if result as usize > 32 {
        Ok(())
    } else {
        Err(last_error())
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn check(result: i32) -> Result<()> {
    if result == 0 {
        Err(last_error())
    } else {
        Ok(())
    }
}

fn last_error() -> Box<dyn std::error::Error + Send + Sync> {
    std::io::Error::last_os_error().into()
}
