#!/bin/bash
# Builds pr2bar on this computer and installs it for this user: the program in ~/.local/bin,
# a menu entry, and the icon. Then it restarts the app, so it shows in the panel.
# Usage: bash install-linux.sh            build, install and open
#        bash install-linux.sh --remove   quit and delete it (keeps your list)
set -euo pipefail
cd "$(dirname "$0")"
BIN="$HOME/.local/bin/pr2bar"
APPS="$HOME/.local/share/applications"
ICON="$HOME/.local/share/icons/hicolor/256x256/apps/pr2bar.png"

quit_app() {
  # Only the app. The MCP servers that agents started (pr2bar --mcp) keep running.
  pkill -x -f "$BIN" 2>/dev/null || true
  for _ in 1 2 3 4 5 6 7 8 9 10; do pgrep -x -f "$BIN" >/dev/null || break; sleep 0.3; done
}

if [ "${1:-}" = "--remove" ]; then
  quit_app
  rm -f "$BIN" "$APPS/pr2bar.desktop" "$ICON" "$HOME/.config/autostart/pr2bar.desktop"
  echo "Removed pr2bar. Your list is still in ${XDG_DATA_HOME:-$HOME/.local/share}/pr2bar"
  exit 0
fi

if ! command -v cargo >/dev/null || ! cargo --version | awk '{split($2, v, "."); exit !(v[1] > 1 || v[2] >= 92)}'; then
  echo "Rust 1.92 or later is needed. Install it from https://rustup.rs, then run this again."
  exit 1
fi
has_libraries() {
  pkg-config --exists webkit2gtk-4.1 || return 1
  pkg-config --exists ayatana-appindicator3-0.1 || pkg-config --exists appindicator3-0.1
}
if ! has_libraries 2>/dev/null; then
  echo "Some libraries are missing. Install them, then run this again:"
  echo "    Ubuntu, Debian: sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev pkg-config"
  echo "    Fedora:         sudo dnf install webkit2gtk4.1-devel libappindicator-gtk3-devel librsvg2-devel libxdo-devel"
  exit 1
fi

echo "Building..."
cargo build --release --locked
quit_app
install -Dm755 target/release/pr2bar "$BIN"
install -Dm644 crates/pr2bar/icons/icon.png "$ICON"
mkdir -p "$APPS"
cat > "$APPS/pr2bar.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=pr2bar
Comment=Follow your Bitbucket and GitHub pull requests from the panel
Exec=$BIN
Icon=pr2bar
Categories=Development;
StartupNotify=false
DESKTOP
echo "Installed $BIN"
setsid "$BIN" >/dev/null 2>&1 < /dev/null &
echo "pr2bar is in your panel."
