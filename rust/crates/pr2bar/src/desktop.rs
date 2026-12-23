//! Fitting in on GNOME (Ubuntu, Fedora). Nothing changes on MATE, Xfce or KDE on X11.

use tauri::{AppHandle, Manager, Theme};

/// On Wayland an app can't place its window, so it would open in the middle of the screen, not by the panel,
/// and couldn't stay on top. Through XWayland it can. Before GTK starts; `GDK_BACKEND` overrides it.
/// Not with `GDK_BACKEND` itself: the browser that links open in would inherit it.
pub fn prefer_x11() {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let xwayland = std::env::var_os("DISPLAY").is_some();
    if wayland && xwayland && std::env::var_os("GDK_BACKEND").is_none() {
        gdk::set_allowed_backends("x11");
    }
}

/// GNOME's dark style is a setting of its own, which GTK 3 doesn't follow, so the page would stay light.
/// It comes from the desktop portal: 1 is dark, 2 is light, 0 leaves it to the GTK theme.
pub fn follow_dark_style(app: &AppHandle) {
    use gio::prelude::*;
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
    const PORTAL: &str = "org.freedesktop.portal.Desktop";
    const PATH: &str = "/org/freedesktop/portal/desktop";
    const SETTINGS: &str = "org.freedesktop.portal.Settings";
    const APPEARANCE: &str = "org.freedesktop.appearance";

    let now = bus.call_sync(
        Some(PORTAL),
        PATH,
        SETTINGS,
        "Read",
        Some(&(APPEARANCE, "color-scheme").to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        1000,
        gio::Cancellable::NONE,
    );
    apply(app, now.ok().as_ref().and_then(number));

    let handle = app.clone();
    let subscription = bus.subscribe_to_signal(Some(PORTAL), Some(SETTINGS), Some("SettingChanged"), Some(PATH), Some(APPEARANCE),
        gio::DBusSignalFlags::NONE, move |signal| {
            let args = signal.parameters;
            if args.child_value(1).str() == Some("color-scheme") {
                apply(&handle, number(&args.child_value(2)));
            }
        });
    std::mem::forget(subscription); // it lasts as long as the app
}

fn apply(app: &AppHandle, scheme: Option<u32>) {
    let theme = match scheme {
        Some(1) => Some(Theme::Dark),
        Some(2) => Some(Theme::Light),
        _ => None,
    };
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_theme(theme);
    }
}

/// The number inside the answer, however deep: `Read` wraps it in a tuple and two variants.
fn number(value: &gio::glib::Variant) -> Option<u32> {
    let mut v = value.clone();
    loop {
        if let Some(n) = v.get::<u32>() {
            return Some(n);
        }
        if !v.is_container() || v.n_children() == 0 {
            return None;
        }
        v = v.child_value(0);
    }
}
