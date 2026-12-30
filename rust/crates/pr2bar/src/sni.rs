//! The tray icon on desktops with a StatusNotifier host: KDE, GNOME with the AppIndicator extension
//! (Ubuntu has it), and panels with a StatusNotifier plugin. libappindicator, which Tauri uses, never
//! reports a click: it always opens the menu. This one opens the window on a left click, and the
//! host shows the menu on a right click.

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::StandardItem;
use ksni::{Icon, MenuItem, ToolTip};
use std::sync::Mutex;
use tauri::AppHandle;

pub struct SniTray {
    app: AppHandle,
    /// Started while there was no host, next to an X11 tray icon: whichever can be seen is shown.
    waiting: bool,
    icon: Icon,
    tooltip: String,
    summary: String,
}

/// The host wants ARGB in network byte order; Tauri's images are RGBA.
fn argb(rgba: &[u8], size: u32) -> Icon {
    let data = rgba.chunks_exact(4).flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
    Icon { width: size as i32, height: size as i32, data }
}

/// Runs on the main thread, where the window lives.
fn on_main(app: &AppHandle, f: impl FnOnce(&AppHandle) + Send + 'static) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || f(&handle));
}

impl ksni::Tray for SniTray {
    fn id(&self) -> String {
        "pr2bar".into()
    }

    fn title(&self) -> String {
        "pr2bar".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        vec![self.icon.clone()]
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip { title: self.tooltip.clone(), ..Default::default() }
    }

    // A host came, such as GNOME's AppIndicator extension loading after pr2bar started at login: this icon shows
    // now, so the X11 one, which GNOME never shows, steps aside. It comes back if the host goes away.
    fn watcher_online(&self) {
        if std::env::var_os("PR2BAR_DEBUG").is_some() {
            eprintln!("pr2bar: a StatusNotifier host appeared");
        }
        if self.waiting {
            on_main(&self.app, |_| crate::xtray::set_visible(false));
        }
    }

    /// Stays registered when the host restarts, such as after a GNOME Shell restart.
    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        if self.waiting {
            on_main(&self.app, |_| crate::xtray::set_visible(true));
        }
        true // keep waiting for a host
    }

    fn activate(&mut self, x: i32, y: i32) {
        // Where it was clicked, so that the window opens on that monitor. Some hosts send 0, 0.
        if (x, y) != (0, 0) {
            crate::app::clicked_at(x as f64, y as f64);
        }
        on_main(&self.app, crate::app::toggle);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut items: Vec<MenuItem<Self>> = vec![
            StandardItem { label: self.summary.clone(), enabled: false, ..Default::default() }.into(),
        ];
        // With the Jira window installed, the menu opens and minimizes it; a click on the icon still opens pr2bar.
        if pr2bar_desktop::launch::ui_installed() {
            items.push(StandardItem { label: "Open pr2bar-ui".into(), activate: Box::new(|t: &mut Self| crate::app::open_ui(&t.app)), ..Default::default() }.into());
            items.push(StandardItem { label: "Minimize pr2bar-ui".into(), activate: Box::new(|t: &mut Self| crate::app::minimize_ui(&t.app)), ..Default::default() }.into());
        } else {
            items.push(StandardItem { label: "Open pr2bar".into(), activate: Box::new(|t: &mut Self| on_main(&t.app, crate::app::show)), ..Default::default() }.into());
        }
        items.extend(vec![
            StandardItem {
                label: "Check now".into(),
                activate: Box::new(|t: &mut Self| crate::app::refresh(&t.app, false)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Settings…".into(),
                activate: Box::new(|t: &mut Self| on_main(&t.app, crate::app::show_settings)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit pr2bar".into(),
                activate: Box::new(|t: &mut Self| t.app.exit(0)),
                ..Default::default()
            }
            .into(),
        ]);
        items
    }

}

static HANDLE: Mutex<Option<Handle<SniTray>>> = Mutex::new(None);

/// Shows the icon. False if no host took it, so the caller can fall back to another kind.
/// `wait`: no host yet. The icon is made anyway and shows once one appears.
pub fn create(app: &AppHandle, rgba: &[u8], size: u32, wait: bool) -> bool {
    let tray = SniTray { app: app.clone(), waiting: wait, icon: argb(rgba, size), tooltip: "pr2bar".into(), summary: "Nothing ready to merge".into() };
    let result = if wait { tray.assume_sni_available(true).spawn() } else { tray.spawn() };
    if std::env::var_os("PR2BAR_DEBUG").is_some() {
        eprintln!("pr2bar: StatusNotifier icon {}: {}", if wait { "waiting for a host" } else { "with a host" }, if result.is_ok() { "started" } else { "failed" });
    }
    match result {
        Ok(handle) => {
            *HANDLE.lock().unwrap() = Some(handle);
            true
        }
        Err(e) => {
            eprintln!("pr2bar: no StatusNotifier icon: {e}");
            false
        }
    }
}

pub fn exists() -> bool {
    HANDLE.lock().unwrap().is_some()
}

pub fn update(rgba: Option<(&[u8], u32)>, tooltip: &str, summary: &str) {
    let Some(handle) = HANDLE.lock().unwrap().clone() else { return };
    let icon = rgba.map(|(rgba, size)| argb(rgba, size));
    let (tooltip, summary) = (tooltip.to_string(), summary.to_string());
    // Off the caller's thread: the update waits for the icon's own thread.
    std::thread::spawn(move || {
        handle.update(move |t| {
            if let Some(icon) = icon {
                t.icon = icon;
            }
            t.tooltip = tooltip;
            t.summary = summary;
        });
    });
}
