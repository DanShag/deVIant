#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod platform;
#[cfg(windows)]
mod runtime;
#[cfg(windows)]
mod storage;
#[cfg(windows)]
mod style;

#[cfg(windows)]
fn main() {
    if let Err(error) = app::run() {
        platform::alert(&error.to_string());
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("deVIant Launcher requires Windows.");
}
