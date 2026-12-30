//! Opening Claude and Copilot from an issue: which are installed, the folders Claude was used in, where the folder
//! chooser opens, and Copilot CLI in a terminal.

use pr2bar_core::claude::{self, ClaudeApp};
use std::path::PathBuf;

/// The Claude apps whose links open here, and Copilot CLI when it is installed.
#[cfg(target_os = "linux")]
pub fn installed_claude_apps() -> Vec<ClaudeApp> {
    ClaudeApp::ALL
        .into_iter()
        .filter(|a| match a.scheme() {
            Some(scheme) => gio::AppInfo::default_for_uri_scheme(scheme).is_some(),
            None => find_program("copilot").is_some(),
        })
        .collect()
}

/// Not looked up here: the system says so itself if nothing opens the link.
/// On macOS the links are left to the system, and Copilot CLI is offered when it is installed. Not yet on Windows.
#[cfg(not(target_os = "linux"))]
pub fn installed_claude_apps() -> Vec<ClaudeApp> {
    ClaudeApp::ALL.into_iter().filter(|a| a.scheme().is_some() || (cfg!(target_os = "macos") && find_program("copilot").is_some())).collect()
}

/// A program on the PATH, or in ~/.local/bin and Homebrew's folders, which an app started from the menu or the Dock
/// may not have on its PATH.
pub fn find_program(name: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend(dirs::home_dir().map(|h| h.join(".local/bin")));
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// The folders Claude Code and the Claude desktop app were used in, the most recent first.
pub fn known_claude_folders() -> Vec<claude::KnownFolder> {
    let Some(home) = dirs::home_dir() else { return vec![] };
    claude::known_folders(&home, dirs::config_dir().map(|c| c.join("Claude")).as_deref())
}

/// Where the folder chooser opens: the typed folder, else ~/src, else the home folder.
pub fn chooser_start(typed: &str) -> Option<PathBuf> {
    let home = dirs::home_dir();
    claude::folder(typed, home.as_deref())
        .ok()
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|h| h.join("src")).filter(|d| d.is_dir()))
        .or(home)
}

/// Opens Copilot CLI in a terminal, in the folder. The caller puts the prompt on the clipboard: Copilot would run a
/// prompt given at its start right away, and an issue's title is written by others, so the user sends it.
/// Err says why it didn't open.
#[cfg(target_os = "linux")]
pub fn open_copilot(folder: &str) -> Result<(), String> {
    let copilot = find_program("copilot").ok_or("Copilot CLI isn't installed here.")?;
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let (terminal, args) = claude::terminal_command(&desktop, |t| find_program(t).is_some(), folder).ok_or("No terminal was found to open Copilot CLI in.")?;
    std::process::Command::new(terminal).args(args).arg(copilot).current_dir(folder).spawn().map(|_| ()).map_err(|e| format!("Couldn't open {terminal}: {e}"))
}

/// In Terminal. It runs a command only as text for its shell: the folder and the program go in as AppleScript's
/// `quoted form`, never as code.
#[cfg(target_os = "macos")]
pub fn open_copilot(folder: &str) -> Result<(), String> {
    let copilot = find_program("copilot").ok_or("Copilot CLI isn't installed here.")?;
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
    command.arg(folder).arg(copilot).spawn().map(|_| ()).map_err(|e| format!("Couldn't open Terminal: {e}"))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn open_copilot(_folder: &str) -> Result<(), String> {
    Err("Copilot CLI can't be opened from here yet.".into())
}
