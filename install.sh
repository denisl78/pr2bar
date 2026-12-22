#!/bin/bash
# Builds PR Tracker on this Mac and installs it in ~/Applications.
# Usage: bash install.sh            build, install and open
#        bash install.sh --remove   quit and delete the app (keeps your list and tokens)
set -uo pipefail
cd "$(dirname "$0")"
APP="$HOME/Applications/PR Tracker.app"
quit_app() { pkill -x PRTracker 2>/dev/null && sleep 1; return 0; }

if [ "${1:-}" = "--remove" ]; then quit_app; rm -rf "$APP"; echo "Removed $APP"; exit 0; fi

if ! xcrun --find swiftc >/dev/null 2>&1; then
  echo "Apple's command line tools are needed. Run this, wait for it to finish, then run install.sh again:"
  echo "    xcode-select --install"
  exit 1
fi

BUILD="$(mktemp -d)"; trap 'rm -rf "$BUILD"' EXIT
NEW="$BUILD/PR Tracker.app"
mkdir -p "$NEW/Contents/MacOS" "$NEW/Contents/Resources" "$HOME/Applications"
{ sw_vers; xcrun swiftc --version; } > build.log 2>&1

echo "Building..."
if ! xcrun swiftc -O -swift-version 5 -target "$(uname -m)-apple-macos13.0" \
    Sources/main.swift Sources/Core/*.swift Sources/App/*.swift -o "$NEW/Contents/MacOS/PRTracker" >> build.log 2>&1; then
  grep -E "error:" build.log | head -20
  echo "The build failed. The full output is in $(pwd)/build.log"
  exit 1
fi
cp Resources/Info.plist "$NEW/Contents/Info.plist"
cp Resources/popover.html Resources/AppIcon.icns "$NEW/Contents/Resources/"
if ! codesign --force --sign - "$NEW" >> build.log 2>&1; then echo "Signing failed, see build.log"; exit 1; fi

quit_app
rm -rf "$APP"
mv "$NEW" "$APP"
echo "Installed $APP" | tee -a build.log
open "$APP"
echo "PR Tracker is in your menu bar."
