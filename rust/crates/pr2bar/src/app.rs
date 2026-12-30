//! The tray app: an icon in the panel or menu bar, and the page in a small window.
//!
//! The page sends actions with `webkit.messageHandlers.app.postMessage`, which build.rs maps to the
//! `message` command; the app answers by calling `app.update(...)`, `app.toast(...)` and so on in the page.
//! Opening sessions and updates are still to come.

use crate::credentials::Credentials;
use crate::{badge, notify};
use pr2bar_core::agent_setup::{self, AgentSetup};
use pr2bar_core::changes::ChangeEvent;
use pr2bar_core::claude::{self, ClaudeApp};
use pr2bar_core::client::{Client, Credential, ServiceError};
use pr2bar_core::discovery::{Discovery, Findings, Search};
use pr2bar_core::models::{Removed, now};
use pr2bar_core::refresher::{MergeOutcome, Refresher};
use pr2bar_core::{AppState, PrLink, Service, Status, Store};
use std::collections::{BTreeMap, BTreeSet};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent, Wry};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_clipboard_manager::ClipboardExt as _;
use tauri_plugin_opener::OpenerExt as _;

const WIDTH: f64 = 390.0;
const INSTRUCTIONS: &str = include_str!("../agent-instructions.md");
const LATER: &str = "This isn't on Linux yet.";
/// Set when pr2bar restarts itself after an update, so that it opens its window.
const RESTARTED: &str = "PR2BAR_RESTARTED";
const MAIN_HOSTS: [&str; 3] = ["bitbucket.org", "github.com", "gitlab.com"];

struct Shared {
    store: Store,
    credentials: Credentials,
    refresher: Refresher,
    discovery: Mutex<Discovery>,
    prefs: Mutex<Prefs>,
    ui: Mutex<Ui>,
}

/// The app's own choices, in preferences.json next to the list. The MCP server never reads them.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Prefs {
    /// Offer the user's own pull requests that aren't in the list.
    find_mine: bool,
    /// Add them without asking.
    add_found: bool,
    /// Look for pull requests that wait for the user's review.
    reviews: bool,
    review_notify: bool,
    /// Tell about new comments on the pull requests in the list.
    comment_notify: bool,
    /// Count reviews in the number on the icon.
    review_count: bool,
    /// Find only ones from the last so many days. 0 for all.
    find_days: u32,
    /// Take merged ones out of the list. Before keep_merged, the only choice: true for "after an hour", false for "never".
    clean_merged: bool,
    /// How long merged and closed ones stay in the list.
    keep_merged: Option<KeepMerged>,
    /// The workspace headings under No group that are folded, as "host owner".
    collapsed_owners: Vec<String>,
    scope_note_off: bool,
    /// How pull requests are ordered in a group: "status", or "recent" for the most recently changed first.
    order: String,
    /// Look for a newer version once a day.
    check_for_updates: bool,
    /// The Issues tab: issues assigned to the user that aren't done, from Jira, GitHub and GitLab.
    issues: bool,
    issue_notify: bool,
    /// Jira project keys to limit it to, such as "PROJ, OPS". Empty for all.
    jira_projects: String,
    /// Jira statuses to leave out, for finished ones that a workflow doesn't count as done.
    jira_hidden: String,
    /// Where an issue starts a new Claude session: a `ClaudeApp` id.
    claude_app: String,
    /// The folder to start in, for each Jira project or repository: {"acme.atlassian.net/PROJ": "/home/me/src/shop"}.
    claude_folders: BTreeMap<String, String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { find_mine: true, add_found: true, reviews: true, review_notify: true, comment_notify: true, review_count: false, find_days: 0, clean_merged: true, keep_merged: None, collapsed_owners: vec![], scope_note_off: false, order: "recent".into(), check_for_updates: true, issues: true, issue_notify: true, jira_projects: String::new(), jira_hidden: pr2bar_core::issues::HIDDEN_STATUSES.into(), claude_app: ClaudeApp::Terminal.id().into(), claude_folders: BTreeMap::new() }
    }
}

/// How long merged pull requests stay in the list: so many hours (0 for always), or "group": until each of their
/// group is merged or declined.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum KeepMerged {
    Hours(u32),
    Rule(GroupRule),
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
enum GroupRule {
    #[serde(rename = "group")]
    Group,
}

impl Prefs {
    /// For 1 hour by default. Before this choice, turning off "Remove merged ones" kept them.
    fn keep_merged(&self) -> KeepMerged {
        self.keep_merged.unwrap_or(KeepMerged::Hours(if self.clean_merged { 1 } else { 0 }))
    }

    fn path(store: &Store) -> std::path::PathBuf {
        store.directory.join("preferences.json")
    }
    fn load(store: &Store) -> Prefs {
        std::fs::read(Self::path(store)).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }
    fn save(&self, store: &Store) {
        if let Ok(data) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(Self::path(store), data);
        }
    }
}

/// An ignored or hidden pull request, until Undo.
enum UndoFound {
    Ignored(Vec<String>),
    Hidden(Vec<String>),
}

#[derive(Default)]
struct Ui {
    page_ready: bool,
    height: f64,
    hidden_at: Option<Instant>,
    /// Since it was last shown. A window opened from another process may get the focus late or not at all.
    had_focus: bool,
    /// A dropdown in the page is open. GTK shows it as a window of its own, which takes the focus.
    popup_open: bool,
    /// The folder chooser is open: the window stays while it has the focus.
    choosing_folder: bool,
    undo: Removed,
    ready_item: Option<MenuItem<Wry>>,
    /// The icon without a number, as RGBA, and its width.
    icon: Vec<u8>,
    icon_size: u32,
    shown_count: Option<usize>,
    refreshing: bool,
    refresh_again: bool,
    next_refresh: f64,
    /// The last "check now" from the MCP server that was acted on.
    handled_request: Option<f64>,
    finding: bool,
    find_again: bool,
    next_find: f64,
    undo_found: Option<UndoFound>,
    /// None until the Settings page first asks.
    agents: Option<Vec<agent_setup::Status>>,
    busy_agents: BTreeSet<String>,
    /// Set up since the app started, so not loaded there yet.
    restart_agents: BTreeSet<String>,
    /// Agents whose MCP server still runs a pr2bar from before an update, as said in the note: "Claude Code (2)".
    outdated_agents: Option<(usize, String)>,
    /// The version installed over this running one, once the package was updated.
    installed_version: Option<String>,
    next_outdated_check: f64,
    /// A newer version, once one is found.
    release: Option<pr2bar_core::updates::Release>,
    next_update_check: f64,
}

fn shared(app: &AppHandle) -> Arc<Shared> {
    app.state::<Arc<Shared>>().inner().clone()
}

fn ui(shared: &Shared) -> MutexGuard<'_, Ui> {
    shared.ui.lock().unwrap_or_else(|e| e.into_inner())
}

fn discovery(shared: &Shared) -> MutexGuard<'_, Discovery> {
    shared.discovery.lock().unwrap_or_else(|e| e.into_inner())
}

fn prefs(shared: &Shared) -> Prefs {
    shared.prefs.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn run(mut store: Store) -> ExitCode {
    // Also tells the MCP server that something checks what agents add.
    if !store.claim_running() {
        eprintln!("pr2bar is already running.");
        return ExitCode::SUCCESS;
    }
    let credentials = Credentials::load(store.directory.clone());
    let lookup = credentials.clone();
    let refresher = Refresher::new(Client::new(Arc::new(move |host: &str| lookup.get(host))));
    let handled_request = store.read().ok().and_then(|s| s.refresh_requested_at);
    // The first search waits for the first check, so the two don't hit a server at the same time.
    let next_find = now() + 60.0;
    let prefs = Prefs::load(&store);
    let mut discovery = Discovery::load(store.directory.clone());
    discovery.days = prefs.find_days;
    let (discovery, prefs) = (Mutex::new(discovery), Mutex::new(prefs));
    let shared = Arc::new(Shared {
        store,
        credentials,
        refresher,
        discovery,
        prefs,
        ui: Mutex::new(Ui { height: 200.0, handled_request, next_find, ..Ui::default() }),
    });
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, None))
        .manage(shared)
        .invoke_handler(tauri::generate_handler![message])
        .setup(|app| {
            let handle = app.handle();
            build_window(handle)?;
            build_tray(handle)?;
            #[cfg(target_os = "linux")]
            crate::desktop::follow_dark_style(handle);
            #[cfg(target_os = "linux")]
            crate::theme::watch(handle);
            watch(handle.clone());
            tick_every_10_seconds(handle.clone());
            list_changed(handle);
            // A first start: show where to paste links.
            // A first start shows where to paste links; a restart after an update shows that it came back.
            let restarted = std::env::var_os(RESTARTED).is_some();
            if state(handle).prs.is_empty() || restarted {
                let handle = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(800));
                    let shown = handle.clone();
                    let _ = handle.run_on_main_thread(move || show(&shown));
                });
            }
            Ok(())
        })
        .run(tauri::generate_context!());
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("pr2bar: {e}");
            ExitCode::FAILURE
        }
    }
}

// Window and tray

fn build_window(app: &AppHandle) -> tauri::Result<()> {
    let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("pr2bar")
        .inner_size(WIDTH, 200.0)
        .resizable(false)
        .decorations(false)
        .visible(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .build()?;
    let handle = app.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Focused(true) => {
            let shared = shared(&handle);
            let mut ui = ui(&shared);
            ui.had_focus = true;
            ui.popup_open = false; // the focus is back, so any dropdown has closed
        }
        // Like the macOS popover: it goes away when you click elsewhere. Only once it had the focus,
        // so that a window manager that hands the focus over late doesn't close it right away.
        // Not while one of its own dropdowns has the focus. The page says so a moment after the click,
        // so the decision waits that moment.
        WindowEvent::Focused(false) if ui(&shared(&handle)).had_focus => {
            let handle = handle.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                let main = handle.clone();
                let _ = handle.run_on_main_thread(move || {
                    let popup = { let shared = shared(&main); let ui = ui(&shared); ui.popup_open || ui.choosing_folder };
                    let focused = main.get_webview_window("main").is_some_and(|w| w.is_focused().unwrap_or(false));
                    if !popup && !focused {
                        hide(&main);
                    }
                });
            });
        }
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            hide(&handle);
        }
        _ => {}
    });
    Ok(())
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    // On Linux pr2bar makes its own icon, so that a left click opens the window: a StatusNotifier icon where the
    // desktop has a host for them, otherwise an X11 tray icon. Tauri's is the last resort.
    #[cfg(target_os = "linux")]
    {
        let icon = Image::from_bytes(include_bytes!("../icons/tray.png"))?;
        {
            let shared = shared(app);
            let mut ui = ui(&shared);
            ui.icon = icon.rgba().to_vec();
            ui.icon_size = icon.width();
        }
        if !crate::xtray::wanted() && crate::sni::create(app, icon.rgba(), icon.width(), false) {
            return Ok(());
        }
    }
    #[cfg(target_os = "linux")]
    if crate::xtray::wanted() {
        // No host yet. At login one may still come, such as GNOME loading its AppIndicator extension after pr2bar
        // started: a StatusNotifier icon waits for it, and the X11 one steps aside once it shows.
        let icon = Image::from_bytes(include_bytes!("../icons/tray.png"))?;
        crate::sni::create(app, icon.rgba(), icon.width(), true);
        let icon = Image::from_bytes(include_bytes!("../icons/tray.png"))?;
        let (left, check, settings, quit) = (app.clone(), app.clone(), app.clone(), app.clone());
        crate::xtray::create(
            icon.rgba(),
            icon.width(),
            move || toggle(&left),
            move || refresh(&check, false),
            move || show_settings(&settings),
            move || quit.exit(0),
        );
        return Ok(());
    }
    let open = MenuItem::with_id(app, "open", "Open pr2bar", true, None::<&str>)?;
    let ready = MenuItem::with_id(app, "ready", "Nothing ready to merge", false, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Settings…", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit pr2bar", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &ready, &settings, &PredefinedMenuItem::separator(app)?, &quit])?;
    let icon = Image::from_bytes(include_bytes!("../icons/tray.png"))?;
    {
        let shared = shared(app);
        let mut ui = ui(&shared);
        ui.ready_item = Some(ready);
        ui.icon = icon.rgba().to_vec();
        ui.icon_size = icon.width();
    }
    // On Linux a click always opens the menu. On macOS and Windows a left click opens the window.
    TrayIconBuilder::with_id("main")
        .icon(icon)
        .tooltip("pr2bar")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => toggle(app),
            "settings" => show_settings(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, position, .. } = event {
                clicked_at(position.x, position.y);
                toggle(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("main")
}

pub(crate) fn toggle(app: &AppHandle) {
    match window(app) {
        Some(w) if w.is_visible().unwrap_or(false) => hide(app),
        // This same click has just closed it, by taking the focus away.
        _ if ui(&shared(app)).hidden_at.is_some_and(|t| t.elapsed() < Duration::from_millis(300)) => {}
        _ => show(app),
    }
}

pub(crate) fn show(app: &AppHandle) {
    let Some(w) = window(app) else { return };
    let height = {
        let shared = shared(app);
        let mut ui = ui(&shared);
        ui.had_focus = false;
        ui.height
    };
    place(&w, height);
    let _ = w.show();
    let _ = w.set_focus();
    push(app);
    run_js(app, "app.opened()");
}

/// Opens the window on its Settings page.
pub(crate) fn show_settings(app: &AppHandle) {
    show(app);
    run_js(app, "showSettings()");
}

fn hide(app: &AppHandle) {
    if let Some(w) = window(app) {
        if w.is_visible().unwrap_or(false) {
            ui(&shared(app)).hidden_at = Some(Instant::now());
        }
        let _ = w.hide();
    }
}

/// Where the tray icon was last clicked, in pixels, for trays that tell.
static CLICKED_AT: Mutex<Option<(f64, f64)>> = Mutex::new(None);

pub(crate) fn clicked_at(x: f64, y: f64) {
    *CLICKED_AT.lock().unwrap_or_else(|e| e.into_inner()) = Some((x, y));
}

/// The monitor with the tray icon on it, else the one it was clicked on, else the primary one.
fn icon_monitor(w: &WebviewWindow) -> Option<tauri::Monitor> {
    #[cfg(target_os = "linux")]
    let icon = crate::xtray::center();
    #[cfg(not(target_os = "linux"))]
    let icon = None;
    let point = icon.or(*CLICKED_AT.lock().unwrap_or_else(|e| e.into_inner()));
    let holding = |(x, y): (f64, f64)| {
        w.available_monitors().ok()?.into_iter().find(|m| {
            let (p, s) = (m.position(), m.size());
            x >= p.x as f64 && x < p.x as f64 + s.width as f64 && y >= p.y as f64 && y < p.y as f64 + s.height as f64
        })
    };
    point.and_then(holding).or_else(|| w.primary_monitor().ok().flatten()).or_else(|| w.current_monitor().ok().flatten())
}

/// In the corner next to the panel, on the monitor with the tray icon: top right, or bottom right when the panel is at the bottom.
fn place(w: &WebviewWindow, height: f64) {
    let Some(monitor) = icon_monitor(w) else { return };
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let (width, height, margin) = ((WIDTH * scale) as i32, (height * scale) as i32, (6.0 * scale) as i32);
    let x = area.position.x + area.size.width as i32 - width - margin;
    let panel_below = area.position.y == monitor.position().y && area.size.height < monitor.size().height;
    let y = if panel_below { area.position.y + area.size.height as i32 - height - margin } else { area.position.y + margin };
    let _ = w.set_position(PhysicalPosition::new(x, y));
}

// The list

fn state(app: &AppHandle) -> AppState {
    shared(app).store.read().unwrap_or_default()
}

fn edit<T>(app: &AppHandle, change: impl FnOnce(&mut AppState) -> T) -> Option<T> {
    match shared(app).store.edit(|s| Ok::<_, std::io::Error>(change(s))) {
        Ok(result) => {
            list_changed(app);
            Some(result)
        }
        Err(e) => {
            toast(app, &format!("Couldn't save the list: {e}"), false);
            None
        }
    }
}

/// Notices edits made by the MCP server.
fn watch(app: AppHandle) {
    let file = shared(&app).store.directory.join("prs.json");
    std::thread::spawn(move || {
        let modified = || std::fs::metadata(&file).and_then(|m| m.modified()).ok();
        let mut last: Option<SystemTime> = modified();
        loop {
            std::thread::sleep(Duration::from_millis(500));
            let now = modified();
            if now != last {
                last = now;
                list_changed(&app);
            }
        }
    });
}

fn list_changed(app: &AppHandle) {
    let s = state(app);
    let ready = s.prs.iter().filter(|p| s.is_ready(p)).count();
    let shared = shared(app);
    let p = prefs(&shared);
    let reviews = {
        let mut d = discovery(&shared);
        d.remember(&s.prs.iter().map(|p| p.key.clone()).collect::<Vec<_>>());
        if p.reviews { d.waiting().len() } else { 0 }
    };
    let shown = ready + if p.review_count { reviews } else { 0 };
    let mut parts = vec![];
    if ready > 0 {
        parts.push(format!("{ready} ready to merge"));
    }
    if reviews > 0 {
        parts.push(format!("{reviews} to review"));
    }
    let summary = if parts.is_empty() { "Nothing ready to merge".to_string() } else { parts.join(", ") };
    let (picture, item) = {
        let mut ui = ui(&shared);
        let changed = ui.shown_count != Some(shown);
        ui.shown_count = Some(shown);
        (changed.then(|| (badge::draw(&ui.icon, ui.icon_size, shown), ui.icon_size)), ui.ready_item.clone())
    };
    let tooltip = if parts.is_empty() { "pr2bar".to_string() } else { summary.clone() };
    #[cfg(target_os = "linux")]
    {
        let (picture, tooltip, summary) = (picture.clone(), tooltip.clone(), summary.clone());
        if crate::sni::exists() {
            crate::sni::update(picture.as_ref().map(|(rgba, size)| (rgba.as_slice(), *size)), &tooltip, &summary);
        }
        let _ = app.run_on_main_thread(move || {
            if crate::xtray::exists() {
                crate::xtray::update(picture.as_ref().map(|(rgba, size)| (rgba.as_slice(), *size)), &tooltip, &summary);
            }
        });
    }
    if let Some(tray) = app.tray_by_id("main") {
        if let Some((rgba, size)) = picture {
            let _ = tray.set_icon(Some(Image::new_owned(rgba, size, size)));
        }
        let _ = tray.set_tooltip(Some(tooltip));
    }
    if let Some(item) = item {
        let _ = item.set_text(summary);
    }
    push(app);
    let asked = s.refresh_requested_at.filter(|asked| Some(*asked) > ui(&shared).handled_request);
    if let Some(asked) = asked {
        ui(&shared).handled_request = Some(asked);
        refresh(app, false);
    } else if s.prs.iter().any(|p| p.snapshot.is_none() && p.error.is_none()) {
        refresh(app, true);
    }
}

// Checking

fn tick_every_10_seconds(app: AppHandle) {
    std::thread::spawn(move || {
        loop {
            let (due, find_due, update_due) = {
                let shared = shared(&app);
                let updates = prefs(&shared).check_for_updates;
                let ui = ui(&shared);
                (now() >= ui.next_refresh, now() >= ui.next_find, updates && now() >= ui.next_update_check)
            };
            look_for_outdated_servers(&app);
            if update_due {
                look_for_update(&app, false);
            }
            if find_due {
                find(&app);
            }
            if due {
                refresh(&app, false);
            } else if window(&app).is_some_and(|w| w.is_visible().unwrap_or(false)) {
                push(&app); // "Checked 2 minutes ago"
            }
            std::thread::sleep(Duration::from_secs(10));
        }
    });
}

/// `only_new` checks just the pull requests that were never checked.
pub(crate) fn refresh(app: &AppHandle, only_new: bool) {
    let shared = shared(app);
    {
        let mut ui = ui(&shared);
        if ui.refreshing {
            ui.refresh_again |= !only_new;
            return;
        }
        ui.refreshing = true;
    }
    push(app);
    let app = app.clone();
    std::thread::spawn(move || {
        // The ones merged or closed long enough ago, or whose group is through: each shows as such for a while first.
        let (keep, at) = (prefs(&shared).keep_merged(), now());
        let leaving = move |s: &AppState| match keep {
            KeepMerged::Hours(0) => vec![],
            KeepMerged::Hours(hours) => s.finished_before(at - f64::from(hours) * 3600.0),
            KeepMerged::Rule(GroupRule::Group) => s.done(),
        };
        if !only_new && !leaving(&state(&app)).is_empty() {
            let _ = shared.store.edit(|s| {
                let done = leaving(s);
                s.remove_finished(&done);
                Ok::<_, std::io::Error>(())
            });
        }
        let outcome = shared.refresher.run(&shared.store, only_new);
        let s = state(&app);
        let again = {
            let mut ui = ui(&shared);
            ui.refreshing = false;
            if !only_new {
                ui.next_refresh = now() + Refresher::interval(&s);
            }
            std::mem::take(&mut ui.refresh_again)
        };
        if let Ok(Some(wait)) = outcome.as_ref().map(|o| o.check_again_in) {
            let mut ui = ui(&shared);
            ui.next_refresh = ui.next_refresh.min(now() + wait);
        }
        if let (true, Ok(outcome)) = (s.settings.notifications, &outcome) {
            notify_about(&app, &outcome.events);
        }
        if let (true, Ok(outcome)) = (prefs(&shared).comment_notify, &outcome) {
            notify_about(&app, &outcome.comments);
        }
        if again { refresh(&app, false) } else { list_changed(&app) }
    });
}

fn notify_about(app: &AppHandle, events: &[ChangeEvent]) {
    let opener = app.clone();
    let keys: BTreeMap<String, String> = events.iter().map(|e| (e.url.clone(), e.key.clone())).collect();
    notify::show(events, move |url| {
        let _ = opener.opener().open_url(&url, None::<&str>);
        if let Some(key) = keys.get(&url) {
            mark_read(&opener, key);
        }
    });
}

/// The user opened it, so its comments aren't new any more.
fn mark_read(app: &AppHandle, key: &str) {
    if state(app).prs.iter().any(|p| p.key == key && !p.unread().is_empty()) {
        edit(app, |s| s.prs.iter_mut().filter(|p| p.key == key).for_each(|p| p.mark_read()));
    }
}

// Finding pull requests

/// Looks for the user's own pull requests and the ones that wait for their review, on every connected server.
fn find(app: &AppHandle) {
    let shared = shared(app);
    {
        let mut ui = ui(&shared);
        if ui.finding {
            ui.find_again = true;
            return;
        }
        ui.finding = true;
    }
    let s = state(app);
    let p = prefs(&shared);
    let hosts: Vec<String> =
        if p.find_mine || p.reviews { shared.credentials.hosts().into_iter().filter(|h| shared.credentials.get(h).is_some()).collect() } else { vec![] };
    let services: BTreeMap<String, Service> = hosts.iter().map(|h| (h.clone(), service_of(app, h, &s))).collect();
    let searches: Vec<(String, Search)> = {
        let d = discovery(&shared);
        hosts.iter().map(|h| (h.clone(), d.search(&s, h, p.find_mine, p.reviews))).collect()
    };
    ui(&shared).next_find = now() + Discovery::interval(&searches.iter().map(|(_, s)| s.clone()).collect::<Vec<_>>());
    let app = app.clone();
    std::thread::spawn(move || {
        let mut results: BTreeMap<String, Result<Findings, ServiceError>> = BTreeMap::new();
        for (host, search) in &searches {
            // Status checks and this share each server's request limit.
            let paused = shared.refresher.paused_until.lock().unwrap().get(host).copied().filter(|u| *u > now());
            let result = match paused {
                Some(until) => Err(ServiceError::RateLimited(until - now())),
                None => shared.refresher.client.discover(services[host], host, search),
            };
            if let Err(ServiceError::RateLimited(wait)) = &result {
                let until = now() + wait;
                let mut ui = ui(&shared);
                ui.next_find = ui.next_find.max(until);
                let mut paused = shared.refresher.paused_until.lock().unwrap();
                let known = paused.get(host).copied().unwrap_or(0.0);
                paused.insert(host.clone(), known.max(until));
            }
            results.insert(host.clone(), result);
        }
        let tracked: BTreeSet<String> = state(&app).prs.into_iter().map(|p| p.key).collect();
        let asked = discovery(&shared).take(&results, &services, &tracked, p.reviews);
        if !asked.is_empty() && p.review_notify {
            notify_about(&app, &Discovery::events(&asked));
        }
        if p.find_mine && p.add_found {
            let keys: Vec<String> = discovery(&shared).new_ones().into_iter().map(|f| f.key).collect();
            add_found(&app, &keys, None);
        }
        if p.issues {
            let assigned = find_issues(&shared, &services, &p);
            if !assigned.is_empty() && p.issue_notify {
                notify_about(&app, &Discovery::issue_events(&assigned));
            }
        }
        let again = {
            let mut ui = ui(&shared);
            ui.finding = false;
            std::mem::take(&mut ui.find_again)
        };
        list_changed(&app);
        if again {
            find(&app);
        }
    });
}

fn add_found(app: &AppHandle, keys: &[String], group_id: Option<&str>) -> usize {
    let links: Vec<PrLink> =
        discovery(&shared(app)).new_ones().into_iter().filter(|f| keys.contains(&f.key)).flat_map(|f| PrLink::find(&f.url)).collect();
    if links.is_empty() {
        return 0;
    }
    edit(app, |s| s.add(&links, group_id, None).added.len()).unwrap_or(0)
}

/// Which service a server runs, for its token.
fn service_of(app: &AppHandle, host: &str, s: &AppState) -> Service {
    if host == "bitbucket.org" {
        return Service::Bitbucket;
    }
    if host == "github.com" || host.ends_with(".ghe.com") {
        return Service::Github;
    }
    if host == "gitlab.com" {
        return Service::Gitlab;
    }
    match s.prs.iter().find(|p| p.host == host) {
        Some(pr) => pr.service(),
        None => shared(app).credentials.service(host),
    }
}

// The page

pub(crate) fn run_js(app: &AppHandle, script: &str) {
    let ready = ui(&shared(app)).page_ready;
    if let (true, Some(w)) = (ready, window(app)) {
        let _ = w.eval(script);
    }
}

fn js(value: impl serde::Serialize) -> String {
    serde_json::to_string(&value).unwrap_or_else(|_| "null".into())
}

fn toast(app: &AppHandle, text: &str, undo: bool) {
    run_js(app, &format!("app.toast({}, {undo})", js(text)));
}

/// Sends the list to the page, in the shape it expects. What isn't ported yet is empty or off.
fn push(app: &AppHandle) {
    let s = state(app);
    let shared = shared(app);
    let used: BTreeSet<String> = s.prs.iter().map(|p| p.host.clone()).collect();
    let servers: BTreeSet<String> =
        used.iter().cloned().chain(shared.credentials.hosts()).filter(|h| !MAIN_HOSTS.contains(&h.as_str())).collect();
    let connections: Vec<Value> = MAIN_HOSTS
        .iter()
        .map(|h| h.to_string())
        .chain(servers)
        .map(|host| {
            let saved = shared.credentials.get(&host);
            let service = match service_of(app, &host, &s) {
                Service::Github => "github",
                Service::Gitlab => "gitlab",
                Service::Bitbucket => "bitbucket",
            };
            json!({"host": host, "service": service, "cloud": MAIN_HOSTS.contains(&host.as_str()), "connected": saved.is_some(),
                   "needed": used.contains(&host), "email": saved.map(|c| c.email)})
        })
        .collect();
    let (refreshing, agents, busy_agents, restart_agents) = {
        let ui = ui(&shared);
        (ui.refreshing, ui.agents.clone(), ui.busy_agents.clone(), ui.restart_agents.clone())
    };
    let p = prefs(&shared);
    let outdated = ui(&shared).outdated_agents.as_ref().map(|(count, names)| json!({"count": count, "names": names}));
    let installed = ui(&shared).installed_version.clone();
    // Once the new version is installed, only restarting is left: the note about it replaces the one about the release.
    let update = ui(&shared).release.as_ref().filter(|_| installed.is_none()).map(|r| json!({"version": r.version(), "installable": false, "installing": false, "problem": null, "command": r.update_command()}));
    let (issues, issue_problems) = {
        let d = discovery(&shared);
        (d.saved.issues.clone(), d.issue_problems.clone())
    };
    let jira = shared.credentials.jira_sites().into_iter().next().map(|site| json!({"site": site, "email": shared.credentials.get(&site).map(|c| c.email)}));
    let (found, reviews, repos, problems) = {
        let d = discovery(&shared);
        (if p.find_mine { d.new_ones() } else { vec![] }, d.reviews(), d.saved.repos.clone(), d.problems.clone())
    };
    let claude_apps = installed_claude_apps();
    let claude = json!({
        "app": ClaudeApp::choose(&p.claude_app, &claude_apps).map(|a| json!({"id": a.id(), "name": a.name()})),
        "apps": claude_apps.iter().map(|a| json!({"id": a.id(), "name": a.name()})).collect::<Vec<_>>(),
        "folders": p.claude_folders,
    });
    let model = json!({
        "groups": s.groups, "prs": s.prs, "settings": s.settings, "lastRefresh": s.last_refresh, "refreshing": refreshing,
        "connections": connections, "launchAtLogin": app.autolaunch().is_enabled().unwrap_or(false), "notificationsBlocked": false,
        "version": app.package_info().version.to_string(), "guide": false,
        "agents": agents, "busyAgents": busy_agents, "restartAgents": restart_agents, "update": update, "checkForUpdates": p.check_for_updates, "outdatedAgents": outdated, "installed": installed,
        "found": found, "reviews": reviews, "find": {"mine": p.find_mine, "add": p.add_found, "reviews": p.reviews, "notify": p.review_notify, "comments": p.comment_notify, "count": p.review_count, "days": p.find_days, "keepMerged": p.keep_merged(), "collapsedOwners": p.collapsed_owners,
                 "issues": p.issues, "issueNotify": p.issue_notify, "jiraProjects": p.jira_projects, "jiraHidden": p.jira_hidden},
        "issues": if p.issues { issues } else { vec![] }, "issueProblems": issue_problems, "jira": jira, "claude": claude,
        "repos": repos, "findProblems": problems, "scopeNote": !p.scope_note_off, "order": p.order,
    });
    run_js(app, &format!("app.update({model})"));
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn removed(app: &AppHandle, gone: Option<Removed>) {
    let Some(gone) = gone.filter(|g| !g.is_empty()) else { return };
    let text = format!("Removed {}", plural(gone.prs.len(), "pull request"));
    {
        let shared = shared(app);
        let mut ui = ui(&shared);
        ui.undo = gone;
        ui.undo_found = None; // Undo is for what was done last
    }
    toast(app, &text, true);
}

fn open_link(app: &AppHandle, url: &str) {
    if let Err(e) = app.opener().open_url(url, None::<&str>) {
        toast(app, &format!("Couldn't open the link: {e}"), false);
    }
}

fn copy(app: &AppHandle, text: &str, done: &str) {
    match app.clipboard().write_text(text) {
        Ok(()) => toast(app, done, false),
        Err(e) => toast(app, &format!("Couldn't copy: {e}"), false),
    }
}

#[tauri::command]
fn message(app: AppHandle, body: Value) {
    let text = |key: &str| body.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    let keys: Vec<String> = body.get("keys").and_then(Value::as_array).into_iter().flatten().filter_map(|k| k.as_str().map(String::from)).collect();
    let id = text("id");
    let group_id = Some(text("groupID")).filter(|g| !g.is_empty());
    let on = body.get("on").and_then(Value::as_bool).unwrap_or(false);
    let pr_url = |key: &str| state(&app).prs.into_iter().find(|p| p.key == key);

    match text("action").as_str() {
        "ready" => {
            ui(&shared(&app)).page_ready = true;
            #[cfg(target_os = "linux")]
            crate::theme::send(&app);
            push(&app);
            if window(&app).is_some_and(|w| w.is_visible().unwrap_or(false)) {
                run_js(&app, "app.opened()");
            }
        }
        "resize" => {
            let height = body.get("height").and_then(Value::as_f64).unwrap_or(200.0);
            ui(&shared(&app)).height = height;
            if let Some(w) = window(&app) {
                let _ = w.set_size(LogicalSize::new(WIDTH, height));
                place(&w, height);
            }
        }
        "close" => hide(&app),
        "restartApp" => restart_into_update(&app),
        "popup" => ui(&shared(&app)).popup_open = on,
        "quit" => app.exit(0),

        "add" => {
            let links = PrLink::find(&text("text"));
            if links.is_empty() {
                return toast(&app, "No supported pull request links found.", false);
            }
            let Some(result) = edit(&app, |s| {
                if let Some(g) = s.groups.iter_mut().find(|g| Some(&g.id) == group_id.as_ref()) {
                    g.collapsed = false;
                }
                s.add(&links, group_id.as_deref(), None)
            }) else {
                return;
            };
            let mut parts = vec![];
            if !result.added.is_empty() {
                parts.push(format!("Added {}", plural(result.added.len(), "pull request")));
            }
            if !result.moved.is_empty() {
                parts.push(format!("Moved {}", plural(result.moved.len(), "pull request")));
            }
            if !result.unchanged.is_empty() {
                parts.push(format!("{} already tracked", plural(result.unchanged.len(), "link")));
            }
            toast(&app, &parts.join(", "), false);
        }
        "open" => {
            if let Some(pr) = pr_url(&text("key")) {
                hide(&app);
                open_link(&app, &pr.url);
                mark_read(&app, &pr.key);
            }
        }
        "openBuild" => {
            // By its place in what was last read, so the page can't ask for any other address.
            let n = body.get("n").and_then(Value::as_u64).unwrap_or(u64::MAX) as usize;
            let url = pr_url(&text("key")).and_then(|p| p.snapshot?.build_runs.get(n)?.url.clone());
            if let Some(url) = url {
                hide(&app);
                open_link(&app, &url);
            }
        }
        "openComments" => {
            if let Some(pr) = pr_url(&text("key")) {
                hide(&app);
                // The first new one, else the first still unresolved.
                let first = pr.unread().first().or(pr.unresolved().first().copied()).map(|c| c.url.clone());
                open_link(&app, first.as_ref().unwrap_or(&pr.url));
                mark_read(&app, &pr.key);
            }
        }
        "readComments" => mark_read(&app, &text("key")),
        "copyResume" => {
            if let Some(command) = pr_url(&text("key")).and_then(|p| p.session).and_then(|s| s.resume_command()) {
                copy(&app, &command, "Copied. Paste it in a terminal.");
            }
        }
        "copy" => {
            let all = state(&app).prs;
            let urls: Vec<&str> = keys.iter().filter_map(|k| all.iter().find(|p| &p.key == k)).map(|p| p.url.as_str()).collect();
            copy(&app, &urls.join("\n"), &format!("Copied {}", plural(urls.len(), "link")));
        }
        "move" => {
            edit(&app, |s| s.move_prs(&keys, group_id.as_deref()));
        }
        "remove" => {
            let gone = edit(&app, |s| s.remove(&keys));
            removed(&app, gone);
        }
        "clearMerged" => {
            let gone = edit(&app, |s| {
                let merged: Vec<String> = s
                    .prs
                    .iter()
                    .filter(|p| p.status() == Some(Status::Merged) && (id.is_empty() || p.group_id.as_deref() == Some(&id)))
                    .map(|p| p.key.clone())
                    .collect();
                // A group this leaves empty goes too; Undo brings it back.
                s.remove_finished(&merged)
            });
            removed(&app, gone);
        }
        "undo" if ui(&shared(&app)).undo_found.is_some() => {
            let shared = shared(&app);
            let undo = ui(&shared).undo_found.take();
            match undo {
                Some(UndoFound::Ignored(keys)) => discovery(&shared).offer_again(&keys),
                Some(UndoFound::Hidden(keys)) => discovery(&shared).unhide(&keys),
                None => {}
            }
            list_changed(&app);
        }
        "undo" => {
            let back = std::mem::take(&mut ui(&shared(&app)).undo);
            edit(&app, |s| s.restore(back));
        }

        "newGroup" => {
            if let Some(Some(new)) = edit(&app, |s| s.group_id_named(&text("name"))) {
                run_js(&app, &format!("app.target({})", js(new)));
            }
        }
        "renameGroup" => {
            let name = text("name").trim().to_string();
            let taken = edit(&app, |s| {
                if s.group_named(&name).is_some_and(|other| other.id != id) {
                    return true;
                }
                if let Some(g) = s.groups.iter_mut().find(|g| g.id == id).filter(|_| !name.is_empty()) {
                    g.name = name.clone();
                }
                false
            });
            if taken == Some(true) {
                toast(&app, &format!("There is already a group called {name}"), false);
            }
        }
        "toggleOwner" => {
            let (owner, collapsed) = (text("owner"), body.get("collapsed").and_then(Value::as_bool).unwrap_or(false));
            let shared = shared(&app);
            {
                let mut p = shared.prefs.lock().unwrap();
                p.collapsed_owners.retain(|o| *o != owner);
                if collapsed && !owner.is_empty() {
                    p.collapsed_owners.push(owner);
                }
                p.save(&shared.store);
            }
            push(&app);
        }
        "toggleGroup" => {
            let collapsed = body.get("collapsed").and_then(Value::as_bool).unwrap_or(false);
            edit(&app, |s| s.groups.iter_mut().filter(|g| g.id == id).for_each(|g| g.collapsed = collapsed));
        }
        "removeGroup" => {
            let keep = body.get("keep").and_then(Value::as_bool).unwrap_or(true);
            if let Some(gone) = edit(&app, |s| s.remove_group(&id, keep)).filter(|g| !g.is_empty()) {
                let name = gone.groups.first().map(|g| g.name.clone()).unwrap_or_else(|| "group".into());
                {
                    let shared = shared(&app);
                    let mut ui = ui(&shared);
                    ui.undo = gone;
                    ui.undo_found = None;
                }
                toast(&app, &format!("Removed {name}"), true);
            }
        }
        "setAfter" => {
            let after = Some(text("after")).filter(|a| !a.is_empty());
            if edit(&app, |s| s.set_after(&text("key"), after.as_deref())) == Some(false) {
                toast(&app, "They would end up waiting for each other.", false);
            }
        }

        "setInterval" => {
            let seconds = body.get("seconds").and_then(Value::as_u64).unwrap_or(120).max(60) as u32;
            edit(&app, |s| s.settings.interval_seconds = seconds);
            ui(&shared(&app)).next_refresh = now() + Refresher::interval(&state(&app));
        }
        "refresh" => {
            refresh(&app, false);
            find(&app);
        }
        "addFound" => {
            let count = add_found(&app, &keys, group_id.as_deref());
            if count > 0 {
                toast(&app, &format!("Added {}", plural(count, "pull request")), false);
            }
        }
        "ignoreFound" => {
            let shared = shared(&app);
            discovery(&shared).ignore(&keys);
            ui(&shared).undo_found = Some(UndoFound::Ignored(keys.clone()));
            toast(&app, &format!("Ignored {}", plural(keys.len(), "pull request")), true);
            push(&app);
        }
        "hideReview" => {
            let shared = shared(&app);
            discovery(&shared).hide(&keys);
            ui(&shared).undo_found = Some(UndoFound::Hidden(keys.clone()));
            toast(&app, "Hidden until it no longer needs your review", true);
            list_changed(&app);
        }
        "openFound" => {
            let key = text("key");
            let url = {
                let shared = shared(&app);
                let d = discovery(&shared);
                d.saved.mine.iter().chain(d.saved.reviews.iter()).find(|f| f.key == key).map(|f| f.url.clone())
            };
            if let Some(url) = url {
                hide(&app);
                open_link(&app, &url);
            }
        }
        "setFind" => {
            let name = text("name");
            let shared = shared(&app);
            {
                let mut p = shared.prefs.lock().unwrap();
                match name.as_str() {
                    "findMine" => p.find_mine = on,
                    "addFound" => p.add_found = on,
                    "reviews" => p.reviews = on,
                    "reviewNotify" => p.review_notify = on,
                    "reviewCount" => p.review_count = on,
                    "issues" => p.issues = on,
                    "issueNotify" => p.issue_notify = on,
                    "commentNotify" => p.comment_notify = on,
                    _ => return,
                }
                p.save(&shared.store);
            }
            list_changed(&app);
            if !["reviewNotify", "reviewCount", "commentNotify"].contains(&name.as_str()) {
                find(&app);
            }
        }
        "setFindDays" => {
            let days = body.get("days").and_then(Value::as_u64).unwrap_or(0).min(3650) as u32;
            let shared = shared(&app);
            {
                let mut p = shared.prefs.lock().unwrap();
                p.find_days = days;
                p.save(&shared.store);
            }
            discovery(&shared).days = days;
            list_changed(&app);
        }
        "addRepo" => {
            let Some(repo) = Discovery::repo_in(&text("text")) else { return toast(&app, "That isn't a Bitbucket repository link.", false) };
            discovery(&shared(&app)).add_repo(&repo);
            push(&app);
            find(&app);
        }
        "removeRepo" => {
            discovery(&shared(&app)).remove_repo(&id);
            push(&app);
            find(&app);
        }
        "setUpdates" => {
            let shared = shared(&app);
            {
                let mut p = shared.prefs.lock().unwrap();
                p.check_for_updates = on;
                p.save(&shared.store);
            }
            if on {
                look_for_update(&app, false);
            } else {
                ui(&shared).release = None;
            }
            push(&app);
        }
        "checkUpdate" => look_for_update(&app, true),
        "openRelease" => {
            let page = ui(&shared(&app)).release.as_ref().map(|r| r.page());
            open_link(&app, &page.unwrap_or_else(|| format!("https://github.com/{}/releases", pr2bar_core::updates::REPOSITORY)));
        }
        "downloadUpdate" => {
            let release = ui(&shared(&app)).release.clone();
            if let Some(release) = release {
                // The package for this system, or the release page to choose one.
                let url = release.package_for_this_system().map(str::to_string).unwrap_or_else(|| release.page());
                open_link(&app, &url);
            }
        }
        "copyUpdateCommand" => {
            // Taken out first: `copy` shows a toast, which needs the same lock.
            let command = ui(&shared(&app)).release.as_ref().and_then(|r| r.update_command());
            if let Some(command) = command {
                copy(&app, &command, "Copied. Paste it in a terminal.");
            }
        }
        "saveJira" => save_jira(&app, text("site"), text("email"), text("token")),
        "removeJira" => {
            let shared = shared(&app);
            for site in shared.credentials.jira_sites() {
                shared.credentials.remove(&site);
            }
            push(&app);
            find(&app);
        }
        "setJiraProjects" => {
            let shared = shared(&app);
            {
                let mut p = shared.prefs.lock().unwrap();
                p.jira_projects = pr2bar_core::issues::project_keys(&[text("text")]).join(", ");
                p.save(&shared.store);
            }
            push(&app);
            find(&app);
        }
        "setJiraHidden" => {
            let shared = shared(&app);
            {
                let mut p = shared.prefs.lock().unwrap();
                p.jira_hidden = pr2bar_core::issues::statuses(&text("text")).join(", ");
                p.save(&shared.store);
            }
            push(&app);
            find(&app);
        }
        "openJiraTokenPage" => open_link(&app, "https://id.atlassian.com/manage-profile/security/api-tokens"),
        "openIssue" => {
            let key = text("key");
            let url = discovery(&shared(&app)).saved.issues.iter().find(|i| i.key == key).map(|i| i.url.clone());
            if let Some(url) = url {
                hide(&app);
                open_link(&app, &url);
            }
        }
        "changeFolder" => change_folder(&app, &text("key"), body.get("app").and_then(Value::as_str)),
        "chooseFolder" => choose_folder(&app, text("key"), body.get("app").and_then(Value::as_str).map(str::to_string), text("text")),
        "startClaude" => start_claude(&app, &text("key"), body.get("folder").and_then(Value::as_str), body.get("app").and_then(Value::as_str)),
        "setClaudeApp" => {
            let Some(chosen) = ClaudeApp::ALL.into_iter().find(|a| a.id() == id) else { return };
            let shared = shared(&app);
            {
                let mut p = shared.prefs.lock().unwrap();
                p.claude_app = chosen.id().into();
                p.save(&shared.store);
            }
            push(&app);
        }
        "forgetClaudeFolder" => {
            let shared = shared(&app);
            {
                let mut p = shared.prefs.lock().unwrap();
                p.claude_folders.remove(&id);
                p.save(&shared.store);
            }
            push(&app);
        }
        "setKeepMerged" => {
            let keep = match body.get("keep") {
                Some(Value::String(rule)) if rule == "group" => KeepMerged::Rule(GroupRule::Group),
                Some(hours) => KeepMerged::Hours(hours.as_u64().unwrap_or(1).min(24 * 365) as u32),
                None => return,
            };
            let shared = shared(&app);
            {
                let mut p = shared.prefs.lock().unwrap();
                p.keep_merged = Some(keep);
                p.save(&shared.store);
            }
            list_changed(&app);
        }
        "setOrder" => {
            let order = text("order");
            if order != "status" && order != "recent" {
                return;
            }
            let shared = shared(&app);
            {
                let mut p = shared.prefs.lock().unwrap();
                p.order = order;
                p.save(&shared.store);
            }
            push(&app);
        }
        "hideScopeNote" => {
            let shared = shared(&app);
            let mut p = shared.prefs.lock().unwrap();
            p.scope_note_off = true;
            p.save(&shared.store);
            drop(p);
            push(&app);
        }
        "merge" => {
            let head = body.get("head").and_then(Value::as_str).map(str::to_string);
            merge(&app, text("key"), head, text("target"));
        }
        "decline" => decline(&app, text("key")),
        "updateBranch" => {
            let head = body.get("head").and_then(Value::as_str).map(str::to_string);
            update_branch(&app, text("key"), head, text("target"));
        }
        "saveCredential" => save_credential(&app, text("host"), text("email"), text("token")),
        "removeCredential" => {
            shared(&app).credentials.remove(&text("host"));
            push(&app);
            find(&app);
        }
        "testNotification" => notify_about(&app, &[ChangeEvent {
            key: "pr2bar".into(),
            url: String::new(),
            title: "Ready to merge".into(),
            subtitle: "example-repo #1".into(),
            body: "This is a test. Notifications work.".into(),
        }]),
        "setNotifications" => {
            edit(&app, |s| s.settings.notifications = on);
        }
        "setLogin" => {
            let launcher = app.autolaunch();
            if let Err(e) = if on { launcher.enable() } else { launcher.disable() } {
                toast(&app, &format!("Couldn't change it: {e}"), false);
            }
            push(&app);
        }
        "copyMCP" => {
            let path = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
            if text("kind") == "command" {
                copy(&app, &format!("claude mcp add --scope user pr2bar -- \"{path}\" --mcp"), "Copied. Paste it in a terminal.");
            } else {
                let config = json!({"mcpServers": {"pr2bar": {"command": path, "args": ["--mcp"]}}});
                copy(&app, &serde_json::to_string_pretty(&config).unwrap_or_default(), "Copied. Paste it in your tool's MCP settings.");
            }
        }
        "copyInstructions" => copy(&app, INSTRUCTIONS, "Copied. Paste it in your agent's rules or instructions."),
        "openTokenPage" => {
            let host = text("host");
            // On a company's own GitHub or GitLab the page has the same address.
            let page = match service_of(&app, &host, &state(&app)) {
                Service::Github => format!("https://{host}/settings/tokens/new?scopes=repo&description=pr2bar"),
                Service::Gitlab => format!("https://{host}/-/user_settings/personal_access_tokens?name=pr2bar&scopes=api"),
                Service::Bitbucket => "https://id.atlassian.com/manage-profile/security/api-tokens".into(),
            };
            open_link(&app, &page);
        }
        "openSession" => {
            run_js(&app, &format!("app.sessionProblem({}, {})", js(text("key")), js("Opening sessions isn't on Linux yet.")));
        }
        "checkAgents" => check_agents(&app),
        "setUpAgents" => {
            let ids: Vec<String> = body.get("ids").and_then(Value::as_array).into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
            change_agents(&app, ids, true);
        }
        "removeAgent" => change_agents(&app, vec![id.clone()], false),
        // The guide asks for this when it closes. There is nothing to remember yet.
        "guideDone" => {}
        _ => toast(&app, LATER, false),
    }
}

/// Merges after the user confirmed it, then tells the page how it went.
fn merge(app: &AppHandle, key: String, head: Option<String>, target: String) {
    let app = app.clone();
    std::thread::spawn(move || {
        let shared = shared(&app);
        let outcome = shared.refresher.merge(&shared.store, &key, head.as_deref(), &target);
        let outcome = outcome.unwrap_or_else(|_| MergeOutcome::Stopped("Couldn't save the list".into()));
        let (mut problem, mut needs_scope) = (None, false);
        match outcome {
            MergeOutcome::Merged => toast(&app, &format!("Merged into {target}"), false),
            MergeOutcome::Accepted => {
                let service = state(&app).prs.iter().find(|p| p.key == key).map(|p| p.service().name()).unwrap_or("The server");
                toast(&app, &format!("{service} accepted the merge"), false);
                ui(&shared).next_refresh = now() + 10.0;
            }
            MergeOutcome::Stopped(reason) => problem = Some(reason),
            MergeOutcome::NeedsScope(reason) => {
                problem = Some(reason);
                needs_scope = true;
            }
        }
        list_changed(&app);
        run_js(&app, &format!("app.mergeResult({}, {}, {needs_scope})", js(&key), js(problem)));
    });
}

/// Declines a pull request after the user confirmed it, then tells the page how it went.
fn decline(app: &AppHandle, key: String) {
    let app = app.clone();
    std::thread::spawn(move || {
        let shared = shared(&app);
        let problem = shared.refresher.decline(&shared.store, &key).unwrap_or_else(|_| Some("Couldn't save the list".into()));
        if problem.is_none() {
            toast(&app, "Closed", false);
        }
        list_changed(&app);
        run_js(&app, &format!("app.mergeResult({}, {}, false)", js(&key), js(problem)));
    });
}

/// Brings a branch up to date after the user confirmed it, then tells the page how it went.
fn update_branch(app: &AppHandle, key: String, head: Option<String>, target: String) {
    let app = app.clone();
    std::thread::spawn(move || {
        let shared = shared(&app);
        let problem = shared.refresher.update(&shared.store, &key, head.as_deref(), &target);
        let problem = problem.unwrap_or_else(|_| Some("Couldn't save the list".into()));
        if problem.is_none() {
            toast(&app, &format!("Updating from {target}. It can be merged once its checks pass"), false);
            // The new commit and its checks take a moment to show up.
            ui(&shared).next_refresh = now() + 10.0;
        }
        list_changed(&app);
        run_js(&app, &format!("app.mergeResult({}, {}, false)", js(&key), js(problem)));
    });
}

/// Tries the token first, and keeps it only if the server accepts it.
fn save_credential(app: &AppHandle, host: String, email: String, token: String) {
    if host.is_empty() || token.is_empty() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let shared = shared(&app);
        let s = state(&app);
        let service = service_of(&app, &host, &s);
        let context_path = s.prs.iter().find(|p| p.host == host).and_then(|p| PrLink::find(&p.url).into_iter().next()).map(|l| l.context_path);
        let credential = Credential { email, token };
        let mut problem =
            shared.refresher.client.verify(service, &host, context_path.as_deref().unwrap_or(""), &credential).map(|e| e.message(service));
        if problem.is_none() {
            problem = shared.credentials.save(&host, &credential, service).err();
        }
        run_js(&app, &format!("app.credentialResult({}, {})", js(&host), js(&problem)));
        if problem.is_none() {
            edit(&app, |s| s.prs.iter_mut().filter(|p| p.host == host).for_each(|p| p.error = None));
            refresh(&app, false);
            find(&app);
        }
    });
}

// Coding agents

fn agent_setup() -> AgentSetup {
    let home = dirs::home_dir().unwrap_or_default();
    // A program replaced while it runs is "… (deleted)" on Linux.
    let binary = std::env::current_exe().map(|p| p.display().to_string().trim_end_matches(" (deleted)").to_string()).unwrap_or_default();
    AgentSetup {
        claude: AgentSetup::claude_runner(home.clone()),
        home,
        binary,
        instructions: INSTRUCTIONS.into(),
        app_settings: AgentSetup::default_app_settings(),
    }
}

/// Which agents are here, and what setting each up would change. Keeps what went wrong last time until the next attempt.
fn check_agents(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let found = agent_setup().status();
        let shared = shared(&app);
        {
            let mut ui = ui(&shared);
            let before = ui.agents.take().unwrap_or_default();
            ui.agents = Some(
                found
                    .into_iter()
                    .map(|mut new| {
                        if new.problem.is_none() && !new.todo.is_empty() {
                            new.problem = before.iter().find(|b| b.id == new.id).and_then(|b| b.problem.clone());
                        }
                        new
                    })
                    .collect(),
            );
        }
        push(&app);
    });
}

fn change_agents(app: &AppHandle, ids: Vec<String>, adding: bool) {
    let shared = shared(app);
    let ids: Vec<String> = {
        let mut ui = ui(&shared);
        let ids: Vec<String> = ids.into_iter().filter(|id| !ui.busy_agents.contains(id)).collect();
        ui.busy_agents.extend(ids.iter().cloned());
        ids
    };
    if ids.is_empty() {
        return;
    }
    push(app);
    let app = app.clone();
    std::thread::spawn(move || {
        let setup = agent_setup();
        let mut problems = BTreeMap::new();
        for id in &ids {
            let result = if adding { setup.set_up(id) } else { setup.remove(id) };
            if let Err(e) = result {
                problems.insert(id.clone(), e.message);
            }
        }
        let found = setup.status();
        {
            let mut ui = ui(&shared);
            for id in &ids {
                ui.busy_agents.remove(id);
                if adding && !problems.contains_key(id) {
                    ui.restart_agents.insert(id.clone());
                }
            }
            ui.agents = Some(
                found
                    .into_iter()
                    .map(|mut s| {
                        s.problem = problems.get(&s.id).cloned().or(s.problem);
                        s
                    })
                    .collect(),
            );
        }
        push(&app);
    });
}

// Updates

/// Asks GitHub for the newest release, at most once a day by itself. `asked`: the person clicked Check now, so say how it went.
fn look_for_update(app: &AppHandle, asked: bool) {
    ui(&shared(app)).next_update_check = now() + 24.0 * 3600.0;
    let app = app.clone();
    std::thread::spawn(move || {
        let latest = pr2bar_core::updates::Release::latest();
        let current = app.package_info().version.to_string();
        let newer = latest.clone().filter(|r| r.is_newer(&current));
        {
            let shared = shared(&app);
            let mut ui = ui(&shared);
            if latest.is_none() {
                ui.next_update_check = now() + 3600.0; // try again in an hour
            }
            ui.release = newer.clone();
        }
        push(&app);
        if asked {
            let text = match (&latest, &newer) {
                (None, _) => "Couldn't reach GitHub.".to_string(),
                (_, None) => "pr2bar is up to date.".to_string(),
                (_, Some(r)) => format!("Version {} is available.", r.version()),
            };
            toast(&app, &text, false);
        }
    });
}

// Agents still on a pr2bar from before an update

/// Once a minute: MCP servers that agents started before pr2bar was updated. They run the old program until their
/// session restarts, and can't keep what the new version saves.
fn look_for_outdated_servers(app: &AppHandle) {
    let shared = shared(app);
    if now() < ui(&shared).next_outdated_check {
        return;
    }
    ui(&shared).next_outdated_check = now() + 60.0;
    #[cfg(target_os = "linux")]
    notice_installed_update(app);
    // Those that can never move to this version would keep rewriting the list in their old way: they are ended.
    let ended = pr2bar_core::outdated::end_stranded();
    if !ended.is_empty() {
        let n: usize = ended.values().sum();
        let which = pr2bar_core::outdated::describe(&ended);
        let them = if n == 1 { "an old pr2bar MCP server" } else { "old pr2bar MCP servers" };
        toast(app, &format!("Stopped {them} of {which}. Reconnect pr2bar there to use this version (in Claude Code: /mcp)."), false);
    }
    let current = std::env::current_exe().map(|p| p.display().to_string().trim_end_matches(" (deleted)").to_string()).unwrap_or_default();
    let found = pr2bar_core::outdated::servers(&current);
    let count: usize = found.values().sum();
    let note = (count > 0).then(|| (count, pr2bar_core::outdated::describe(&found)));
    let changed = {
        let mut ui = ui(&shared);
        let changed = ui.outdated_agents != note;
        ui.outdated_agents = note;
        changed
    };
    if changed {
        push(app);
    }
}

// Restarting after the package was updated

/// The package was updated while pr2bar ran: Linux shows the running program as deleted. Asks the new one its version,
/// through its MCP server, which opens no window.
#[cfg(target_os = "linux")]
fn notice_installed_update(app: &AppHandle) {
    let shared = shared(app);
    if ui(&shared).installed_version.is_some() || !pr2bar_core::outdated::this_one_is_outdated() {
        return;
    }
    let Some(path) = updated_program() else { return };
    let Some(version) = version_of(&path) else { return };
    if version == app.package_info().version.to_string() {
        return;
    }
    if std::env::var_os("PR2BAR_DEBUG").is_some() {
        eprintln!("pr2bar: version {version} is installed over this one; offering to restart");
    }
    ui(&shared).installed_version = Some(version);
    push(app);
}

/// Where the program that replaced this one is: the same path.
#[cfg(target_os = "linux")]
fn updated_program() -> Option<String> {
    let exe = std::fs::read_link("/proc/self/exe").ok()?.to_string_lossy().into_owned();
    let path = exe.strip_suffix(" (deleted)")?.to_string();
    std::path::Path::new(&path).is_file().then_some(path)
}

#[cfg(target_os = "linux")]
fn version_of(path: &str) -> Option<String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new(path).arg("--mcp").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    child.stdin.take()?.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n").ok()?;
    // It answers, then ends when its input closes.
    let finished = std::thread::spawn(move || child.wait_with_output());
    let started = Instant::now();
    while !finished.is_finished() {
        if started.elapsed() > Duration::from_secs(10) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = finished.join().ok()?.ok()?;
    let answer: Value = serde_json::from_slice(output.stdout.split(|b| *b == b'\n').next()?).ok()?;
    answer["result"]["serverInfo"]["version"].as_str().map(str::to_string)
}

/// Replaces this process with the updated program. Its lock on the data folder closes with the old program, so the new
/// one starts as usual, and it opens its window to show that it is back.
fn restart_into_update(app: &AppHandle) {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let Some(path) = updated_program() else { return toast(app, "The updated pr2bar wasn't found. Quit pr2bar and open it again.", false) };
        let error = std::process::Command::new(path).args(std::env::args_os().skip(1)).env(RESTARTED, "1").exec();
        toast(app, &format!("Couldn't restart: {error}"), false);
    }
    #[cfg(not(target_os = "linux"))]
    toast(app, "Quit pr2bar and open it again to use the new version.", false);
}

// Issues

/// The Claude apps whose links open here.
#[cfg(target_os = "linux")]
fn installed_claude_apps() -> Vec<ClaudeApp> {
    ClaudeApp::ALL
        .into_iter()
        .filter(|a| match a.scheme() {
            Some(scheme) => gio::AppInfo::default_for_uri_scheme(scheme).is_some(),
            None => find_program("copilot").is_some(),
        })
        .collect()
}

/// A program on the PATH, or in ~/.local/bin and Homebrew's folders, which an app started from the menu or the Dock
/// may not have on its PATH.
fn find_program(name: &str) -> Option<std::path::PathBuf> {
    let mut dirs: Vec<std::path::PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend(dirs::home_dir().map(|h| h.join(".local/bin")));
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(std::path::PathBuf::from));
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// The system's own folder chooser: Finder's on macOS, Explorer's on Windows, and GTK's on Linux. It opens in the typed folder, else in ~/src or the home folder. The folder chosen starts
/// the issue, as if typed.
fn choose_folder(app: &AppHandle, key: String, chosen_app: Option<String>, typed: String) {
    use tauri_plugin_dialog::DialogExt;
    let home = dirs::home_dir();
    let start = claude::folder(&typed, home.as_deref())
        .ok()
        .map(std::path::PathBuf::from)
        .or_else(|| home.as_ref().map(|h| h.join("src")).filter(|d| d.is_dir()))
        .or(home);
    let mut dialog = app.dialog().file().set_title("Folder with the code");
    if let Some(start) = start {
        dialog = dialog.set_directory(start);
    }
    if let Some(w) = window(app) {
        dialog = dialog.set_parent(&w);
    }
    ui(&shared(app)).choosing_folder = true;
    let done = app.clone();
    dialog.pick_folder(move |picked| {
        ui(&shared(&done)).choosing_folder = false;
        match picked.and_then(|p| p.into_path().ok()) {
            Some(path) => start_claude(&done, &key, Some(&path.to_string_lossy()), chosen_app.as_deref()),
            // Back to the question, with the focus.
            None => {
                if let Some(w) = window(&done) {
                    let _ = w.set_focus();
                }
            }
        }
    });
}

/// Opens Copilot CLI in Terminal, in the folder, with the prompt on the clipboard to paste. Terminal runs a command
/// only as text for its shell: the folder and the program go in as AppleScript's `quoted form`, never as code.
#[cfg(target_os = "macos")]
fn start_copilot(app: &AppHandle, prompt: &str, folder: &str) {
    let Some(copilot) = find_program("copilot") else { return toast(app, "Copilot CLI isn't installed here.", false) };
    let _ = app.clipboard().write_text(prompt);
    let script = [
        "on run argv",
        "tell application \"Terminal\"",
        "do script \"cd \" & quoted form of (item 1 of argv) & \" && exec \" & quoted form of (item 2 of argv)",
        "activate",
        "end tell",
        "end run",
    ];
    let mut command = std::process::Command::new("osascript");
    for line in script {
        command.arg("-e").arg(line);
    }
    match command.arg(folder).arg(copilot).spawn() {
        Ok(_) => toast(app, "Copilot CLI is opening. The prompt is copied: paste it there, read it, then press Enter.", false),
        Err(e) => toast(app, &format!("Couldn't open Terminal: {e}"), false),
    }
}

/// Opens Copilot CLI in a terminal, in the folder, with the prompt on the clipboard to paste: Copilot would run a
/// prompt given at its start right away, and the issue's title is written by others, so the user sends it.
#[cfg(target_os = "linux")]
fn start_copilot(app: &AppHandle, prompt: &str, folder: &str) {
    let Some(copilot) = find_program("copilot") else { return toast(app, "Copilot CLI isn't installed here.", false) };
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let Some((terminal, args)) = claude::terminal_command(&desktop, |t| find_program(t).is_some(), folder) else {
        return toast(app, "No terminal was found to open Copilot CLI in.", false);
    };
    let _ = app.clipboard().write_text(prompt);
    match std::process::Command::new(terminal).args(args).arg(copilot).current_dir(folder).spawn() {
        Ok(_) => toast(app, "Copilot CLI is opening. The prompt is copied: paste it there, read it, then press Enter.", false),
        Err(e) => toast(app, &format!("Couldn't open {terminal}: {e}"), false),
    }
}

/// Not looked up here: the system says so itself if nothing opens the link.
/// On macOS the links are left to the system, and Copilot CLI is offered when it is installed. Not yet on Windows.
#[cfg(not(target_os = "linux"))]
fn installed_claude_apps() -> Vec<ClaudeApp> {
    ClaudeApp::ALL.into_iter().filter(|a| a.scheme().is_some() || (cfg!(target_os = "macos") && find_program("copilot").is_some())).collect()
}

/// The folders Claude Code and the Claude desktop app were used in, the most recent first.
fn known_claude_folders() -> Vec<claude::KnownFolder> {
    let Some(home) = dirs::home_dir() else { return vec![] };
    claude::known_folders(&home, dirs::config_dir().map(|c| c.join("Claude")).as_deref())
}

/// The folder question for an issue, filled with `text`, offering it and the folders Claude was used in.
fn ask_folder(app: &AppHandle, key: &str, issue: &pr2bar_core::issues::Issue, target: ClaudeApp, text: &str, problem: Option<String>, known: &[claude::KnownFolder]) {
    let choices = claude::choices(text, known);
    run_js(app, &format!("app.askFolder({}, {}, {}, {}, {}, {})", js(key), js(claude::project_label(issue)), js(text), js(problem), js(choices), js(target.id())));
}

/// "Other folder…" in the Start in… menu: the folder question, even when a folder is remembered or found, filled with
/// the one it would use now. The folder chosen there replaces the remembered one, and wins over a found one.
fn change_folder(app: &AppHandle, key: &str, chosen: Option<&str>) {
    let shared = shared(app);
    let Some(issue) = discovery(&shared).saved.issues.iter().find(|i| i.key == key).cloned() else { return };
    let p = prefs(&shared);
    let Some(target) = ClaudeApp::choose(chosen.unwrap_or(&p.claude_app), &installed_claude_apps()).filter(|t| t.needs_folder()) else { return };
    let known = known_claude_folders();
    let now = p.claude_folders.get(&claude::folder_key(&issue)).cloned().or_else(|| claude::folder_for(&issue, &known)).unwrap_or_default();
    ask_folder(app, key, &issue, target, &now, None, &known);
}

/// Opens a new Claude session about an issue, in `chosen` (from the button's menu) or else the last one used.
/// The folder is the one the user picks, else the one remembered for its project, else the one whose git origin is the
/// issue's repository. Without any, the page asks, offering the folders Claude was used in; the answer is remembered.
fn start_claude(app: &AppHandle, key: &str, typed: Option<&str>, chosen: Option<&str>) {
    let shared = shared(app);
    let Some(issue) = discovery(&shared).saved.issues.iter().find(|i| i.key == key).cloned() else { return };
    let p = prefs(&shared);
    let Some(target) = ClaudeApp::choose(chosen.unwrap_or(&p.claude_app), &installed_claude_apps()) else {
        return toast(app, "Claude isn't installed here.", false);
    };
    if p.claude_app != target.id() {
        let mut p = shared.prefs.lock().unwrap();
        p.claude_app = target.id().into();
        p.save(&shared.store);
    }
    let mut folder = None;
    if target.needs_folder() {
        let project = claude::folder_key(&issue);
        let remembered = p.claude_folders.get(&project).cloned();
        let known = known_claude_folders();
        let ask = |text: &str, problem: Option<String>| ask_folder(app, key, &issue, target, text, problem, &known);
        let Some(text) = typed.map(str::to_string).or(remembered.clone()).or_else(|| claude::folder_for(&issue, &known)) else {
            return ask("", None);
        };
        match claude::folder(&text, dirs::home_dir().as_deref()) {
            Ok(path) => {
                // Only what the user picked is remembered: a repository's folder is found again by itself.
                if typed.is_some() && remembered.as_ref() != Some(&path) {
                    let mut p = shared.prefs.lock().unwrap();
                    p.claude_folders.insert(project, path.clone());
                    p.save(&shared.store);
                }
                folder = Some(path);
            }
            // Also for a remembered one that is gone.
            Err(problem) => return ask(&text, Some(problem)),
        }
    }
    run_js(app, "app.folderDone()");
    push(app);
    hide(app);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if target == ClaudeApp::Copilot {
        return start_copilot(app, &claude::prompt(&issue), folder.as_deref().unwrap_or("."));
    }
    open_link(app, &target.link(&claude::prompt(&issue), folder.as_deref()));
}

/// Issues assigned to the user from every connected source: Jira sites, and the GitHub and GitLab servers with a token.
/// Returns the newly assigned ones.
fn find_issues(shared: &Shared, services: &BTreeMap<String, Service>, p: &Prefs) -> Vec<pr2bar_core::issues::Issue> {
    let client = &shared.refresher.client;
    let mut results = BTreeMap::new();
    let projects = [p.jira_projects.clone()];
    let hidden = pr2bar_core::issues::statuses(&p.jira_hidden);
    for site in shared.credentials.jira_sites() {
        let result = client.jira_issues(&site, &projects, &hidden);
        results.insert(site, result);
    }
    for host in shared.credentials.hosts() {
        let result = match services.get(&host).copied().unwrap_or_else(|| shared.credentials.service(&host)) {
            Service::Github => client.github_issues(&host),
            Service::Gitlab => client.gitlab_issues(&host),
            Service::Bitbucket => continue, // Bitbucket's issues are rarely used
        };
        results.insert(host, result);
    }
    discovery(shared).take_issues(&results)
}

/// Tries the Jira token first, and keeps it only if Jira accepts it. Only one Jira site.
fn save_jira(app: &AppHandle, site: String, email: String, token: String) {
    let Some(site) = pr2bar_core::issues::jira_site(&site) else {
        return run_js(app, &format!("app.credentialResult(\"jira\", {})", js("That isn't a Jira site, such as your-company.atlassian.net.")));
    };
    if email.is_empty() || token.is_empty() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let shared = shared(&app);
        let credential = Credential { email, token };
        let client = &shared.refresher.client;
        let mut problem = client.jira_verify(&site, &credential).map(|e| match e {
            // The likeliest mistake: a site name that isn't the company's.
            _ if client.jira_site_exists(&site) == Some(false) => {
                format!("{site} isn't a Jira site. Open Jira in your browser and copy the address before /browse.")
            }
            pr2bar_core::client::ServiceError::BadCredential => "Jira rejected the email or token".to_string(),
            pr2bar_core::client::ServiceError::NotFound | pr2bar_core::client::ServiceError::Offline => format!("Couldn't reach Jira at {site}"),
            e => e.message(Service::Bitbucket).replace("Bitbucket", "Jira"),
        });
        if problem.is_none() {
            for old in shared.credentials.jira_sites().into_iter().filter(|s| *s != site) {
                shared.credentials.remove(&old);
            }
            problem = shared.credentials.save_jira(&site, &credential).err();
        }
        run_js(&app, &format!("app.credentialResult(\"jira\", {})", js(&problem)));
        if problem.is_none() {
            push(&app);
            find(&app);
        }
    });
}

#[cfg(test)]
mod keep_merged_tests {
    use super::*;

    #[test]
    fn saved_as_hours_or_group() {
        let read = |json: &str| serde_json::from_str::<Prefs>(json).unwrap().keep_merged();
        assert!(read("{}") == KeepMerged::Hours(1), "an hour by default");
        assert!(read(r#"{"cleanMerged": false}"#) == KeepMerged::Hours(0), "kept, as before");
        assert!(read(r#"{"keepMerged": 24}"#) == KeepMerged::Hours(24));
        assert!(read(r#"{"keepMerged": "group"}"#) == KeepMerged::Rule(GroupRule::Group));
        let saved = serde_json::to_value(Prefs { keep_merged: Some(KeepMerged::Rule(GroupRule::Group)), ..Prefs::default() }).unwrap();
        assert_eq!(saved["keepMerged"], "group");
    }
}
