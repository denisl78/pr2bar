//! The tray icon on panels without a StatusNotifier host, such as MATE's and Xfce's notification areas.
//! There the icon is an X11 tray icon (XEmbed). libappindicator, which Tauri uses, falls back to one too,
//! but reports no clicks: every click opens its menu. This one opens the window on a left click
//! and shows the menu on a right click, like the menu bar on macOS.
//!
//! GtkStatusIcon is deprecated in GTK 3 and missing from gtk-rs, so it is called through gtk-sys.
//! Everything here runs on the main thread.

use gtk::gdk_pixbuf::{Colorspace, Pixbuf};
use gtk::glib::{self, translate::*};
use gtk::prelude::*;
use std::cell::RefCell;
use std::ffi::CString;

struct Tray {
    icon: glib::Object,
    summary: gtk::MenuItem,
}

thread_local! {
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}

/// True when no StatusNotifier host is running, so the XEmbed icon is the one the panel shows.
pub fn wanted() -> bool {
    use gtk::gio::prelude::*;
    let Ok(bus) = gtk::gio::bus_get_sync(gtk::gio::BusType::Session, gtk::gio::Cancellable::NONE) else { return false };
    let answer = bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        Some(&("org.kde.StatusNotifierWatcher",).to_variant()),
        None,
        gtk::gio::DBusCallFlags::NONE,
        1000,
        gtk::gio::Cancellable::NONE,
    );
    let has_host = answer.ok().and_then(|v| v.child_value(0).get::<bool>()).unwrap_or(false);
    // An X11 session is needed for XEmbed.
    !has_host && std::env::var_os("DISPLAY").is_some()
}

fn pixbuf(rgba: &[u8], size: u32) -> Pixbuf {
    let size = size as i32;
    Pixbuf::from_bytes(&glib::Bytes::from(rgba), Colorspace::Rgb, true, 8, size, size, size * 4)
}

fn raw(icon: &glib::Object) -> *mut gtk::ffi::GtkStatusIcon {
    icon.as_ptr() as *mut gtk::ffi::GtkStatusIcon
}

/// Shows the icon. `left` runs on a left click; the menu has the summary line, "Open pr2bar" (or, when `ui` is given,
/// "Open pr2bar-ui" and "Minimize pr2bar-ui"), "Check now", "Settings…" and "Quit pr2bar".
pub fn create(
    rgba: &[u8],
    size: u32,
    left: impl Fn() + 'static,
    ui: Option<(Box<dyn Fn()>, Box<dyn Fn()>)>,
    check_now: impl Fn() + 'static,
    settings: impl Fn() + 'static,
    quit: impl Fn() + 'static,
) {
    let image = pixbuf(rgba, size);
    // SAFETY: a new GtkStatusIcon, whose reference the Object takes over.
    let icon: glib::Object = unsafe { from_glib_full(gtk::ffi::gtk_status_icon_new_from_pixbuf(image.to_glib_none().0) as *mut glib::gobject_ffi::GObject) };

    let menu = gtk::Menu::new();
    let summary = gtk::MenuItem::with_label("Nothing ready to merge");
    summary.set_sensitive(false);
    let open = gtk::MenuItem::with_label(if ui.is_some() { "Open pr2bar-ui" } else { "Open pr2bar" });
    let minimize = gtk::MenuItem::with_label("Minimize pr2bar-ui");
    let check = gtk::MenuItem::with_label("Check now");
    let settings_item = gtk::MenuItem::with_label("Settings…");
    let quit_item = gtk::MenuItem::with_label("Quit pr2bar");
    let left = std::rc::Rc::new(left);
    let opener = left.clone();
    let has_ui = ui.is_some();
    match ui {
        Some((open_ui, minimize_ui)) => {
            open.connect_activate(move |_| open_ui());
            minimize.connect_activate(move |_| minimize_ui());
        }
        None => {
            open.connect_activate(move |_| opener());
        }
    }
    check.connect_activate(move |_| check_now());
    settings_item.connect_activate(move |_| settings());
    quit_item.connect_activate(move |_| quit());
    for item in [&summary, &open] {
        menu.append(item);
    }
    if has_ui {
        menu.append(&minimize);
    }
    for item in [&check, &settings_item] {
        menu.append(item);
    }
    menu.append(&gtk::SeparatorMenuItem::new());
    menu.append(&quit_item);
    menu.show_all();

    icon.connect_local("activate", false, move |_| {
        left();
        None
    });
    icon.connect_local("popup-menu", false, move |args| {
        let button = args.get(1).and_then(|v| v.get::<u32>().ok()).unwrap_or(3);
        let time = args.get(2).and_then(|v| v.get::<u32>().ok()).unwrap_or(0);
        #[allow(deprecated)]
        menu.popup_easy(button, time);
        None
    });
    set_tooltip_on(&icon, "pr2bar");
    TRAY.with(|t| *t.borrow_mut() = Some(Tray { icon, summary }));
}

pub fn exists() -> bool {
    TRAY.with(|t| t.borrow().is_some())
}

pub fn update(rgba: Option<(&[u8], u32)>, tooltip: &str, summary: &str) {
    TRAY.with(|t| {
        let Some(tray) = &*t.borrow() else { return };
        if let Some((rgba, size)) = rgba {
            // SAFETY: the icon is alive for as long as TRAY holds it.
            unsafe { gtk::ffi::gtk_status_icon_set_from_pixbuf(raw(&tray.icon), pixbuf(rgba, size).to_glib_none().0) };
        }
        set_tooltip_on(&tray.icon, tooltip);
        tray.summary.set_label(summary);
    });
}

/// The middle of the icon on the screen, in pixels, while the panel shows it.
pub fn center() -> Option<(f64, f64)> {
    TRAY.with(|t| {
        let tray = t.borrow();
        let tray = tray.as_ref()?;
        let mut screen = std::ptr::null_mut();
        let mut area = gtk::gdk::ffi::GdkRectangle { x: 0, y: 0, width: 0, height: 0 };
        let mut orientation = 0;
        // SAFETY: the icon is alive for as long as TRAY holds it; GTK fills in the three places given.
        let placed = unsafe { gtk::ffi::gtk_status_icon_get_geometry(raw(&tray.icon), &mut screen, &mut area, &mut orientation) };
        if placed == 0 || area.width <= 0 {
            return None;
        }
        // GDK counts in its own units, which are pixels divided by its scale.
        let scale = gtk::gdk::Screen::default().and_then(|s| s.root_window()).map_or(1, |w| w.scale_factor()) as f64;
        Some(((area.x as f64 + area.width as f64 / 2.0) * scale, (area.y as f64 + area.height as f64 / 2.0) * scale))
    })
}

/// Hides it while a StatusNotifier icon stands in for it, and shows it again.
pub fn set_visible(visible: bool) {
    TRAY.with(|t| {
        let Some(tray) = &*t.borrow() else { return };
        // SAFETY: the icon is alive for as long as TRAY holds it.
        unsafe { gtk::ffi::gtk_status_icon_set_visible(raw(&tray.icon), visible.into_glib()) };
    });
}

fn set_tooltip_on(icon: &glib::Object, text: &str) {
    let Ok(text) = CString::new(text) else { return };
    // SAFETY: GTK copies the text.
    unsafe { gtk::ffi::gtk_status_icon_set_tooltip_text(raw(icon), text.as_ptr()) };
}
