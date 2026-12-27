//! Event-driven Hoek Win32 host; opt-in logical input and native desktop adapter.
#[cfg(any(windows, test))]
mod input;
#[cfg(any(windows, test))]
pub mod desktops;
#[cfg(any(windows, test))]
mod desktop_policy;
#[cfg(any(windows, test))]
mod ack;
#[cfg(any(windows, test))]
mod frame;
#[cfg(any(windows, test))]
mod workspaces;
#[cfg(any(windows, test))]
mod hotkeys;
#[cfg(any(windows, test))]
mod taskbar;
#[cfg(any(windows, test))]
mod recovery;
#[cfg(windows)]
mod wallpaper;
#[cfg(windows)]
mod manager;
#[cfg(windows)]
mod native;
#[cfg(windows)]
mod platform;
#[cfg(any(windows, test))]
mod restore;
#[cfg(any(windows, test))]
mod terminal;
#[cfg(any(windows, test))]
mod viewport;
#[cfg(windows)]
pub fn run(with_panel: bool) -> Result<(), String> {
    native::run(with_panel)
}
#[cfg(not(windows))]
pub fn run(_: bool) -> Result<(), String> {
    Err("Hoek requires Windows 10 or 11.".to_owned())
}
