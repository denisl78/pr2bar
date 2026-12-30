//! Makes the window's page from `ui/index.html`, as pr2bar does: the page talks to `webkit.messageHandlers.app`,
//! and a few lines map that to Tauri.

use std::{fs, path::Path};

/// Runs before the page's own script.
const BRIDGE: &str = r#"<script>
window.webkit = { messageHandlers: { app: { postMessage: m => window.__TAURI_INTERNALS__.invoke("message", { body: m }) } } };
</script>
"#;

fn main() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/index.html");
    println!("cargo:rerun-if-changed={}", source.display());
    let mut html = fs::read_to_string(&source).expect("ui/index.html");
    // Tauri's calls go through its own ipc: address.
    html = html.replacen("default-src 'none';", "default-src 'none'; connect-src ipc: http://ipc.localhost;", 1);
    html = html.replacen("<script>", &format!("{BRIDGE}<script>"), 1);
    let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("dist");
    fs::create_dir_all(&dist).unwrap();
    fs::write(dist.join("index.html"), html).unwrap();
    tauri_build::build();
}
