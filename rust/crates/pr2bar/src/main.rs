//! `pr2bar --mcp` is the MCP server; without arguments it is the tray app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

pub(crate) mod app;
mod badge;
mod credentials;
#[cfg(target_os = "linux")]
mod desktop;
mod notify;
#[cfg(target_os = "linux")]
mod sni;
#[cfg(target_os = "linux")]
mod theme;
#[cfg(target_os = "linux")]
mod xtray;

use pr2bar_core::{AgentSession, Store, mcp::McpServer};
use std::process::ExitCode;

fn main() -> ExitCode {
    let store = match Store::open_default() {
        Ok(store) => store,
        Err(e) => {
            eprintln!("pr2bar could not open its data folder: {e}");
            return ExitCode::FAILURE;
        }
    };
    if std::env::args().any(|a| a == "--mcp") {
        // Before anything of the app starts: agents start this often and need it fast.
        return match McpServer::new(store, AgentSession::current()).run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("pr2bar: {e}");
                ExitCode::FAILURE
            }
        };
    }
    #[cfg(target_os = "linux")]
    desktop::prefer_x11();
    app::run(store)
}
