# pr2bar in Rust

The cross-platform port of pr2bar, for macOS, Linux and Windows. It shares its list with the Swift app: same `prs.json`,
same locks, so both can run at once while the port is under way.

| Crate | What |
| --- | --- |
| `pr2bar-core` | The list on disk, pull request links, coding agent sessions, the MCP server. Bitbucket and GitHub clients to come. |
| `pr2bar` | The program: the tray app (Tauri), and with `--mcp` the MCP server. Its page is `Resources/popover.html`, shared with the macOS app. |

## Install on Linux

Needs Rust 1.89 or later (https://rustup.rs) and, on Ubuntu or Debian:

    sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev pkg-config

Then `bash install-linux.sh`. It puts `pr2bar` in `~/.local/bin`, adds it to the applications menu, and opens it.
`bash install-linux.sh --remove` takes it out again and keeps your list.

The icon shows in the panel's notification area on MATE, Xfce and KDE. GNOME has no tray of its own: Ubuntu adds
one, and on Fedora install the "AppIndicator and KStatusNotifierItem Support" extension
(`sudo dnf install gnome-shell-extension-appindicator`, then log out and in).
On Wayland the app runs through XWayland, so its window can open by the panel; set `GDK_BACKEND` to choose otherwise.
It follows GNOME's dark style.

On Fedora the libraries are `sudo dnf install webkit2gtk4.1-devel libappindicator-gtk3-devel librsvg2-devel libxdo-devel`.
On Linux a click on it opens a menu: choose Open pr2bar for the list. Open at login is in Settings.

## Build and test

    cargo test                   # the service tests need python3: they use ../Tests/mock_server.py
    cargo build --release        # target/release/pr2bar

## Use the MCP server

    claude mcp add --scope user pr2bar -- "$PWD/target/release/pr2bar" --mcp

The list is in `~/.local/share/pr2bar` on Linux, `~/Library/Application Support/pr2bar` on macOS, or `$PR2BAR_HOME`.
Tokens are in the system keyring (GNOME Keyring or KWallet on Linux), never in that folder.

## Troubleshooting

`PR2BAR_DEBUG=1 pr2bar` writes each answer's status and rate limit headers to stderr, never a token.

Bitbucket Cloud allows only a few merge-check requests a minute per token. When it says no, pull requests keep their
last status and are checked again a minute later, the ones that waited longest first.

## Still to port

- Agent setup, with each agent's config path per system (Claude desktop: `~/.config/Claude` on Linux)
- Opening sessions in Orca (`orca-ide` on Linux) and T3 Code
- Updates from the app
