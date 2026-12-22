#!/bin/bash
# Builds pr2bar on this Mac and installs it in ~/Applications.
# Usage: bash install.sh            build, install and open
#        bash install.sh --remove   quit and delete the app (keeps your list and tokens)
set -uo pipefail
cd "$(dirname "$0")"
APP="$HOME/Applications/pr2bar.app"
OLD="$HOME/Applications/PR Tracker.app"   # the app's name before version 1.3
quit_app() {
  pkill -x pr2bar 2>/dev/null && sleep 1
  pkill -f 'PR Tracker.app/Contents/MacOS/PRTracker$' 2>/dev/null && sleep 1
  return 0
}

if [ "${1:-}" = "--remove" ]; then quit_app; rm -rf "$APP"; echo "Removed $APP"; exit 0; fi

if ! xcrun --find swiftc >/dev/null 2>&1; then
  echo "Apple's command line tools are needed. Run this, wait for it to finish, then run install.sh again:"
  echo "    xcode-select --install"
  exit 1
fi

BUILD="$(mktemp -d)"; trap 'rm -rf "$BUILD"' EXIT
NEW="$BUILD/pr2bar.app"
mkdir -p "$NEW/Contents/MacOS" "$NEW/Contents/Resources" "$HOME/Applications"
{ sw_vers; xcrun swiftc --version; } > build.log 2>&1

echo "Building..."
if ! xcrun swiftc -O -swift-version 5 -target "$(uname -m)-apple-macos13.0" \
    Sources/main.swift Sources/Core/*.swift Sources/App/*.swift -o "$NEW/Contents/MacOS/pr2bar" >> build.log 2>&1; then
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
if [ -d "$OLD" ] && grep -q prtracker "$OLD/Contents/Info.plist"; then
  rm -rf "$OLD"
  echo "Removed the old $OLD. Your list and tokens move to pr2bar." | tee -a build.log
fi
echo "Installed $APP" | tee -a build.log
open "$APP"
echo "pr2bar is in your menu bar."
