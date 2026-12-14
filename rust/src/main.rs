#![windows_subsystem = "windows"]

#[cfg(feature = "benchmark")]
mod benchmark;
mod browser;
mod config;
mod hotkey;
mod update;
mod window;

use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_SINGLETHREADED};

fn main() {
    if update::run_helper() { return; }
    let result = unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }.and_then(|_| {
        let result = window::run();
        unsafe { RoUninitialize() };
        result
    });
    if let Err(error) = result {
        if !update::health_pending() {
            window::show_error(&error.to_string());
        }
        std::process::exit(1);
    }
}
