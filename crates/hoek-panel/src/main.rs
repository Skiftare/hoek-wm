#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(any(windows, test))]
mod layout;
#[cfg(any(windows, test))]
mod monitor_model;
#[cfg(any(windows, test))]
mod quick_actions;
#[cfg(any(windows, test))]
mod widget_renderer;
#[cfg(any(windows, test))]
mod widget_panel_bridge;
#[cfg(test)]
mod panel_geometry_properties;
#[cfg(windows)]
mod render;
#[cfg(windows)]
mod shell;

#[cfg(windows)]
fn main() {
    if let Err(message) = shell::run() {
        shell::report(&message);
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("hoek-panel runs on Windows.");
    std::process::exit(1);
}
