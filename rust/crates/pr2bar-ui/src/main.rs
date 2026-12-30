//! pr2bar-ui: a Jira window that uses pr2bar's connection.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;

use pr2bar_core::Store;
use std::process::ExitCode;

fn main() -> ExitCode {
    if std::env::args().any(|a| a == "--version") {
        println!("pr2bar-ui {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    // Nothing to minimize when it isn't running.
    if std::env::args().any(|a| a == "--minimize") && !app::is_running() {
        return ExitCode::SUCCESS;
    }
    let store = match Store::open_default() {
        Ok(store) => store,
        Err(e) => {
            eprintln!("pr2bar-ui could not open pr2bar's data folder: {e}");
            return ExitCode::FAILURE;
        }
    };
    app::run(store)
}
