//! The Settings window (SettingsWindow*.cs, SetupPages, WhatsNewPage) and the app's life (Updater, Features,
//! single instance, start with Windows).
//!
//! - `window.rs`: the window itself (sidebar, header, the section's rows, footer, animations), as SettingsWindow.cs.
//! - `pages.rs`: what each section, setup page and the What's new page list (SettingsWindow.Render,
//!   SettingsExtras, SettingsControlCenter, SetupPages, WhatsNewPage).
//! - `preview.rs`: the little live picture of the bar and dock above the settings.
//! - `draw.rs`: the pictures the window draws (folder, gradients, shadows).
//! - `features.rs`: Features.cs, what each version added. `updater.rs`: Updater.cs (checks only: never installs).
//! - `app.rs`: App.cs's lifecycle: single instance, start with Windows, restart and quit.

pub mod app;
mod draw;
pub mod features;
mod pages;
mod preview;
pub mod updater;
mod window;

use std::cell::RefCell;
use std::rc::Rc;

/// Open Settings at a page ("general", "look", "bar", "dock", "tray", "screens": the C# section ids; "setup" and
/// "whatsnew" open those pages), or bring it to the front.
pub fn open(page: Option<&str>) {
    let page = page.map(|p| p.to_string());
    crate::ui::later(move || match page.as_deref() {
        Some("setup") => window::open_setup(),
        Some("whatsnew") => window::open_whats_new(),
        p => window::open(p),
    });
}

/// Settings changed (saved): everything that shows them should rebuild. Others register with `on_change`.
#[allow(dead_code)] // for the bar, dock and cards to follow settings changes
pub fn on_change(f: impl Fn() + 'static) { CHANGE.with(|c| c.borrow_mut().push(Rc::new(f))); }
pub fn changed() {
    // A snapshot: a listener may register another.
    let all: Vec<Rc<dyn Fn()>> = CHANGE.with(|c| c.borrow().clone());
    for f in all { f() }
    window::settings_changed();
}

thread_local! {
    static CHANGE: RefCell<Vec<Rc<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
    /// Dark or light and the accent the theme in use was made with, to tell when Windows' changes make a new one.
    static LOOK: std::cell::Cell<Option<(bool, crate::gfx::Rgba)>> = const { std::cell::Cell::new(None) };
    static LOOK_CHECK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What the theme in use was made with (at start and on each publish).
pub fn remember_look(s: &crate::settings::Settings, t: &crate::theme::Theme) { LOOK.with(|l| l.set(Some((s.dark(), t.accent)))); }

/// Windows changed a setting (its mode, colours, accent or wallpaper). A moment later, once a burst of these has
/// passed, the theme is worked out again; when "Automatic" or an accent from Windows or the wallpaper gives other
/// colours, everything is drawn in them (App's _themeCheck).
pub fn windows_look_changed() {
    let old = LOOK_CHECK.with(|c| c.replace(0));
    crate::ui::cancel_after(old);
    let id = crate::ui::after(1200, || {
        LOOK_CHECK.with(|c| c.set(0));
        let s = crate::ui::settings();
        let now = (s.dark(), crate::theme::Theme::new(&s).accent);
        if LOOK.with(|l| l.get()) != Some(now) {
            crate::log("windows changed its colours");
            publish((*s).clone());
        }
    });
    LOOK_CHECK.with(|c| c.set(id));
}

/// At start, once the bar and dock are up (App.OnStartup's end): the update checks, then the first-run setup or,
/// after an update, What's new.
pub fn start() {
    updater::start();
    crate::ui::later(window::after_start);
}

/// BDRS_DEMO=settings: open Settings (BDRS_SETTINGS_PAGE picks the page: a section id, "setup" or "whatsnew").
pub fn demo() {
    let page = std::env::var("BDRS_SETTINGS_PAGE").ok();
    open(page.as_deref());
}

/// Save `s` as the settings everyone uses, and tell everyone (SettingsWindow.Change: apply, save, render).
pub fn apply(s: crate::settings::Settings) {
    s.save();
    publish(s);
}

/// Use `s` as the settings everyone uses (without saving it), and tell everyone.
pub fn publish(s: crate::settings::Settings) {
    let theme = crate::theme::Theme::new(&s);
    remember_look(&s, &theme);
    crate::ui::set_theme(Rc::new(theme));
    crate::ui::set_settings(Rc::new(s));
    crate::ui::later(changed);
    crate::ui::later(crate::ui::menu::redraw_open);
}
