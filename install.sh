#!/bin/bash
# Builds pr2bar on this Mac and installs it in ~/Applications, or in /Applications if it is already there.
# Usage: bash install.sh            build, install and open
#        bash install.sh --remove   quit and delete the app (keeps your list and tokens)
set -uo pipefail
cd "$(dirname "$0")"
APP="$HOME/Applications/pr2bar.app"
if [ ! -d "$APP" ] && [ -d /Applications/pr2bar.app ] && [ -w /Applications/pr2bar.app ]; then APP=/Applications/pr2bar.app; fi
OLD="$HOME/Applications/PR Tracker.app"   # the app's name before version 1.3
quit_app() {
  # Only the app itself. The MCP servers that agents started keep running.
  # -a, because during an update from the app it is the app that runs this script, and pkill skips those by default.
  local app='/pr2bar.app/Contents/MacOS/pr2bar$' i
  pkill -a -f "$app" 2>/dev/null
  for i in 1 2 3 4 5 6 7 8 9 10; do pgrep -a -f "$app" >/dev/null 2>&1 || break; sleep 0.5; done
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
cp Resources/popover.html Resources/agent-instructions.md Resources/AppIcon.icns get.sh "$NEW/Contents/Resources/"
# Tells the app that it can update itself by building the next version here.
/usr/libexec/PlistBuddy -c "Add :BuiltOnThisMac bool true" "$NEW/Contents/Info.plist" >> build.log 2>&1
if ! codesign --force --sign - "$NEW" >> build.log 2>&1; then echo "Signing failed, see build.log"; exit 1; fi

rm -rf "$APP"
mv "$NEW" "$APP"
if [ -d "$OLD" ] && grep -q prtracker "$OLD/Contents/Info.plist"; then
  rm -rf "$OLD"
  echo "Removed the old $OLD. Your list and tokens move to pr2bar." | tee -a build.log
fi
echo "Installed $APP" | tee -a build.log
# In a process group of its own, so that it also finishes when quitting the app ends this script.
restart() { quit_app; open "$APP"; }
set -m
restart < /dev/null &
set +m
wait $!
echo "pr2bar is in your menu bar."
