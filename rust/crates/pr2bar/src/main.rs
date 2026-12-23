//! `pr2bar --mcp` is the MCP server. Without arguments it will be the tray app; until that is ported,
//! use the macOS app, which shares the same list.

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
        return match McpServer::new(store, AgentSession::current()).run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("pr2bar: {e}");
                ExitCode::FAILURE
            }
        };
    }
    eprintln!("The pr2bar tray app isn't ported yet. Run `pr2bar --mcp` for the MCP server.");
    eprintln!("The list is in {}", store.directory.display());
    ExitCode::FAILURE
}
