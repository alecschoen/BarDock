//! Search and launching (Search.cs, SearchSources, Launcher, StartMenu, Calc, ExplorerActions).
#![allow(dead_code)]

mod demo;
pub mod calc;
mod disp;
pub mod explorer;
mod icon;
mod launch;
pub mod sources;
mod start;
mod wake;
mod window;

pub use demo::demo;

/// Open search (the bar's search button, the shortcut), or close it if it's open.
pub fn toggle() { window::toggle() }
/// Open search with `text` already typed (the Start launcher hands its box over this way).
pub fn open_with(text: &str) { window::open_with(text) }
pub fn is_open() -> bool { window::is_open() }
/// The bar's Start button was clicked (`anchor`: the button, screen pixels): BarDock's Start menu under it (or
/// close it), or Windows' Start, as Settings › Start button says.
pub fn start_menu(anchor: windows::Win32::Foundation::RECT) { start::start_menu(anchor) }
/// The Start launcher (a lone Windows key with "Menu + launcher"), or close it.
pub fn start_launcher() { start::start_launcher() }
/// Once at startup: take the Windows key for the launcher when the setting says so, and follow the setting.
pub fn init() {
    start::apply_start_key();
    crate::prefs::on_change(start::apply_start_key);
}
/// Start a path, shortcut, AppUserModelID or shell: URI the way BarDock's Launcher does.
pub fn launch(path: &str, args: Option<&str>, as_admin: bool) { launch::launch(path, args, as_admin) }
#[allow(unused_imports)]
pub use launch::{show_in_explorer, target};
#[allow(unused_imports)]
pub use start::{account_name, recent_files, RecentFile};
