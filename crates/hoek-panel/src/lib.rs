//! Future overview library target for the same-process Hoek Control Hub.
//! The existing hoek-panel binary remains a separate panel entry point.
//! Merely linking this library creates no window, worker, hook or IPC.
pub mod overview_view;
#[cfg(windows)]
pub mod overview_window;
