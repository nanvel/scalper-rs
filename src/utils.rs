#[cfg(target_os = "macos")]
mod quit_menu;
mod sleep;

#[cfg(target_os = "macos")]
pub use quit_menu::quit_closes_window;
pub use sleep::{allow_sleep, prevent_sleep};
pub mod retry;
