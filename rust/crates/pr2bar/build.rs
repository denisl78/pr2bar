//! Makes the page from the macOS app's `Resources/popover.html`, so both apps share one page.
//! The page talks to WKWebView's `webkit.messageHandlers.app`; a few lines map that to Tauri.

use std::{env, fs, path::Path};

/// Runs before the page's own script.
const BRIDGE: &str = r#"<script>
window.webkit = { messageHandlers: { app: { postMessage: m => window.__TAURI_INTERNALS__.invoke("message", { body: m }) } } };
</script>
<style>
html { background: var(--menu); box-shadow: inset 0 0 0 1px var(--line); }
/* Like macOS: a thin scrollbar that shows only under the pointer. */
::-webkit-scrollbar { width: 6px; background: transparent; }
::-webkit-scrollbar-thumb { background: transparent; border-radius: 3px; }
:hover::-webkit-scrollbar-thumb { background: var(--faint); }
</style>
"#;

fn main() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Resources/popover.html");
    println!("cargo:rerun-if-changed={}", source.display());
    let mut html = fs::read_to_string(&source).expect("Resources/popover.html");
    // Tauri's calls go through its own ipc: address.
    html = html.replacen("default-src 'none';", "default-src 'none'; connect-src ipc: http://ipc.localhost;", 1);
    html = html.replacen("<script>", &format!("{BRIDGE}<script>"), 1);
    // Until the app checks statuses, a new pull request isn't "Checking".
    // TODO: remove with the Bitbucket and GitHub clients.
    let checking = r#"s ? s.summary : "Checking""#;
    assert!(html.contains(checking), "popover.html changed: update build.rs");
    html = html.replacen(checking, r#"s ? s.summary : "Not checked yet""#, 1);
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        for (mac, here) in [("⌘V", "Ctrl+V"), ("your Mac's Keychain", "the system keyring"), ("this Mac", "this computer")] {
            html = html.replace(mac, here);
        }
    }
    let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("dist");
    fs::create_dir_all(&dist).unwrap();
    fs::write(dist.join("index.html"), html).unwrap();
    tauri_build::build();
}
