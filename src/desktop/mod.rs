//! The partner walking around the desktop instead of a terminal.

#[cfg(target_os = "linux")]
mod animation;
#[cfg(target_os = "linux")]
mod background;
#[cfg(target_os = "linux")]
mod panel;
#[cfg(target_os = "linux")]
mod walker;
#[cfg(target_os = "linux")]
mod x11;

#[cfg(target_os = "linux")]
pub use animation::Animation;
#[cfg(target_os = "linux")]
pub use background::start;
#[cfg(target_os = "linux")]
pub use x11::run;

pub const AVAILABLE: bool = cfg!(target_os = "linux");

#[cfg(not(target_os = "linux"))]
pub fn start() -> crate::Result<()> {
    Err("데스크톱 펫은 아직 Linux에서만 돼요".into())
}

#[cfg(not(target_os = "linux"))]
pub fn run(_: &std::path::Path) -> crate::Result<u8> {
    start().map(|()| 0)
}
