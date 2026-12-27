#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(any(test, windows))]
mod search;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    if let Err(message) = win::run() {
        win::report(&message);
        std::process::exit(1);
    }
}
#[cfg(not(windows))]
fn main() {
    eprintln!("Hoek Launcher requires Windows 10/11.");
    std::process::exit(1);
}
