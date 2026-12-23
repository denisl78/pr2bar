//! The tray app: an icon in the panel or menu bar, and the same page as the macOS app in a small window.
//!
//! The page sends actions with `webkit.messageHandlers.app.postMessage`, which build.rs maps to the
//! `message` command; the app answers by calling `app.update(...)`, `app.toast(...)` and so on in the page.
//! Checking statuses, notifications, merging, tokens and agent setup come with the Bitbucket and GitHub clients.

use pr2bar_core::models::Removed;
use pr2bar_core::{AppState, PrLink, Status, Store};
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
const INSTRUCTIONS: &str = include_str!("../../../../Resources/agent-instructions.md");
const LATER: &str = "This comes to Linux with status checks, in the next version.";

struct Shared {
    store: Store,
    ui: Mutex<Ui>,
}

struct Ui {
    page_ready: bool,
    height: f64,
    shown_at: Instant,
    undo: Removed,
    ready_item: Option<MenuItem<Wry>>,
}

fn shared(app: &AppHandle) -> Arc<Shared> {
    app.state::<Arc<Shared>>().inner().clone()
}

fn ui(shared: &Shared) -> MutexGuard<'_, Ui> {
    shared.ui.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn run(mut store: Store) -> ExitCode {
    // Its own lock, not `.running`: that one tells the MCP server to wait for status checks,
    // which this app doesn't do yet.
    if !store.claim(".tray") {
        eprintln!("pr2bar is already running.");
        return ExitCode::SUCCESS;
    }
    let shared = Arc::new(Shared {
        store,
        ui: Mutex::new(Ui { page_ready: false, height: 200.0, shown_at: Instant::now(), undo: Removed::default(), ready_item: None }),
    });
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, None))
        .manage(shared)
        .invoke_handler(tauri::generate_handler![message])
        .setup(|app| {
            let handle = app.handle();
            build_window(handle)?;
            build_tray(handle)?;
            #[cfg(target_os = "linux")]
            crate::desktop::follow_dark_style(handle);
            watch(handle.clone());
            list_changed(handle);
            // A first start: show where to paste links.
            if state(handle).prs.is_empty() {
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
        // Like the macOS popover: it goes away when you click elsewhere.
        WindowEvent::Focused(false) if ui(&shared(&handle)).shown_at.elapsed() > Duration::from_millis(400) => hide(&handle),
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            hide(&handle);
        }
        _ => {}
    });
    Ok(())
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open pr2bar", true, None::<&str>)?;
    let ready = MenuItem::with_id(app, "ready", "Nothing ready to merge", false, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit pr2bar", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &ready, &PredefinedMenuItem::separator(app)?, &quit])?;
    ui(&shared(app)).ready_item = Some(ready);
    // On Linux a click always opens the menu. On macOS and Windows a left click opens the window.
    TrayIconBuilder::with_id("main")
        .icon(Image::from_bytes(include_bytes!("../icons/tray.png"))?)
        .tooltip("pr2bar")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => toggle(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                toggle(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("main")
}

fn toggle(app: &AppHandle) {
    match window(app) {
        Some(w) if w.is_visible().unwrap_or(false) => hide(app),
        _ => show(app),
    }
}

fn show(app: &AppHandle) {
    let Some(w) = window(app) else { return };
    let height = {
        let shared = shared(app);
        let mut ui = ui(&shared);
        ui.shown_at = Instant::now();
        ui.height
    };
    place(&w, height);
    let _ = w.show();
    let _ = w.set_focus();
    push(app);
    run_js(app, "app.opened()");
}

fn hide(app: &AppHandle) {
    if let Some(w) = window(app) {
        let _ = w.hide();
    }
}

/// In the corner next to the panel: top right, or bottom right when the panel is at the bottom.
fn place(w: &WebviewWindow, height: f64) {
    let Some(monitor) = w.current_monitor().ok().flatten().or_else(|| w.primary_monitor().ok().flatten()) else { return };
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
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_title(Some(if ready > 0 { format!(" {ready}") } else { String::new() }));
        let _ = tray.set_tooltip(Some(if ready > 0 { format!("{ready} ready to merge") } else { "pr2bar".into() }));
    }
    if let Some(item) = &ui(&shared(app)).ready_item {
        let _ = item.set_text(if ready > 0 { format!("{ready} ready to merge") } else { "Nothing ready to merge".into() });
    }
    push(app);
}

// The page

fn run_js(app: &AppHandle, script: &str) {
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

/// Sends the list to the page, in the shape the macOS app sends it. What isn't on Linux yet is empty or off.
fn push(app: &AppHandle) {
    let s = state(app);
    let model = json!({
        "groups": s.groups, "prs": s.prs, "settings": s.settings, "lastRefresh": s.last_refresh, "refreshing": false,
        "connections": [], "launchAtLogin": app.autolaunch().is_enabled().unwrap_or(false), "notificationsBlocked": false,
        "version": app.package_info().version.to_string(), "guide": false,
        "agents": [], "busyAgents": [], "restartAgents": [], "update": null, "checkForUpdates": false,
        "found": [], "reviews": [], "find": {"mine": false, "add": false, "reviews": false, "notify": false, "count": false},
        "repos": [], "findProblems": [], "scopeNote": false,
    });
    run_js(app, &format!("app.update({model})"));
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn removed(app: &AppHandle, gone: Option<Removed>) {
    let Some(gone) = gone.filter(|g| !g.is_empty()) else { return };
    let text = format!("Removed {}", plural(gone.prs.len(), "pull request"));
    ui(&shared(app)).undo = gone;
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
            }
        }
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
                s.remove(&merged)
            });
            removed(&app, gone);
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
        "toggleGroup" => {
            let collapsed = body.get("collapsed").and_then(Value::as_bool).unwrap_or(false);
            edit(&app, |s| s.groups.iter_mut().filter(|g| g.id == id).for_each(|g| g.collapsed = collapsed));
        }
        "removeGroup" => {
            let keep = body.get("keep").and_then(Value::as_bool).unwrap_or(true);
            if let Some(gone) = edit(&app, |s| s.remove_group(&id, keep)).filter(|g| !g.is_empty()) {
                let name = gone.groups.first().map(|g| g.name.clone()).unwrap_or_else(|| "group".into());
                ui(&shared(&app)).undo = gone;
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
        }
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
            if host == "bitbucket.org" {
                open_link(&app, "https://id.atlassian.com/manage-profile/security/api-tokens");
            } else {
                open_link(&app, &format!("https://{host}/settings/tokens/new?scopes=repo&description=pr2bar"));
            }
        }
        "openSession" => {
            run_js(&app, &format!("app.sessionProblem({}, {})", js(text("key")), js("Opening sessions comes to Linux in a later version.")));
        }
        // The settings page asks for these each time it opens.
        "checkAgents" | "guideDone" => {}
        _ => toast(&app, LATER, false),
    }
}
