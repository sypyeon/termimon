//! The partner walking around the desktop instead of a terminal.

mod animation;
mod background;
#[cfg(any(windows, target_os = "macos"))]
mod lock;
mod panel;
mod pet;
mod walker;

/// The windows. Every system has the same functions here.
#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(not(any(windows, target_os = "macos")), path = "x11.rs")]
mod system;

pub use animation::Animation;
pub use background::start;
pub use pet::run;
