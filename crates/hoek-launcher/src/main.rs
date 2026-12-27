#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(any(test, windows))]
mod search;
#[cfg(any(test, windows))]
mod grid_model;
#[cfg(any(test, windows))]
mod pin_store;
#[cfg(windows)]
mod win;
#[cfg(windows)]
mod hub;

#[cfg(windows)]
fn main() {
    let result=if std::env::args_os().nth(1).is_some_and(|s|s=="--hub"){
        hub::run()
    }else{
        win::run()
    };
    if let Err(message) = result {
        win::report(&message);
        std::process::exit(1);
    }
}
#[cfg(not(windows))]
fn main() {
    eprintln!("Hoek Launcher requires Windows 10/11.");
    std::process::exit(1);
}
