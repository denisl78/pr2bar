#!/bin/bash
# Makes a disk image of pr2bar to send to other people. Run it on a Mac.
#
# Optional, with a paid Apple Developer account (removes the "can't verify" warning):
#   SIGN_ID         "Developer ID Application: Name (TEAMID)"
#   NOTARY_PROFILE  a profile saved with: xcrun notarytool store-credentials
set -uo pipefail
cd "$(dirname "$0")"
LOG="$(pwd)/dmg.log"
fail() { echo "$1"; echo "FAILED: $1" >> "$LOG"; echo "Details are in $LOG"; exit 1; }
{ date; sw_vers; } > "$LOG" 2>&1
xcrun --find swiftc >> "$LOG" 2>&1 || fail "Apple's command line tools are needed: xcode-select --install"

VERSION="$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' Resources/Info.plist)"
DMG="$(pwd)/pr2bar-$VERSION.dmg"
BUILD="$(mktemp -d)"; trap 'rm -rf "$BUILD"' EXIT
STAGE="$BUILD/stage"; APP="$STAGE/pr2bar.app"; BIN="$APP/Contents/MacOS/pr2bar"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

BUILT=()
for ARCH in arm64 x86_64; do
  echo "Building for $ARCH..."
  if xcrun swiftc -O -swift-version 5 -target "$ARCH-apple-macos13.0" \
      Sources/main.swift Sources/Core/*.swift Sources/App/*.swift -o "$BUILD/$ARCH" >> "$LOG" 2>&1; then
    BUILT+=("$BUILD/$ARCH")
  else
    echo "  Could not build for $ARCH, leaving it out."
  fi
done
[ ${#BUILT[@]} -gt 0 ] || fail "The build failed."
xcrun lipo -create "${BUILT[@]}" -output "$BIN" >> "$LOG" 2>&1 || fail "Could not combine the builds."
xcrun strip -x "$BIN" >> "$LOG" 2>&1

cp Resources/Info.plist "$APP/Contents/Info.plist"
cp Resources/popover.html Resources/agent-instructions.md Resources/AppIcon.icns get.sh "$APP/Contents/Resources/"
cp "Resources/How to install.txt" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
xattr -cr "$APP"

# Nothing from this Mac may end up in what gets sent.
if grep -raqF "$HOME" "$STAGE/pr2bar.app"; then fail "The app contains a path from this Mac, so no disk image was made."; fi

if [ -n "${SIGN_ID:-}" ]; then
  codesign --force --options runtime --timestamp --sign "$SIGN_ID" "$APP" >> "$LOG" 2>&1 || fail "Signing failed."
else
  codesign --force --sign - "$APP" >> "$LOG" 2>&1 || fail "Signing failed."
fi
codesign --verify --strict --verbose=2 "$APP" >> "$LOG" 2>&1 || fail "The signature check failed."

echo "Making the disk image..."
hdiutil create -volname "pr2bar" -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$DMG" >> "$LOG" 2>&1 || fail "Could not make the disk image."
if [ -n "${SIGN_ID:-}" ]; then
  codesign --force --timestamp --sign "$SIGN_ID" "$DMG" >> "$LOG" 2>&1 || fail "Signing the disk image failed."
  if [ -n "${NOTARY_PROFILE:-}" ]; then
    echo "Waiting for Apple's check..."
    xcrun notarytool submit "$DMG" --keychain-profile "$NOTARY_PROFILE" --wait >> "$LOG" 2>&1 || fail "Notarization failed."
    xcrun stapler staple "$DMG" >> "$LOG" 2>&1 || fail "Apple didn't approve the app."
  fi
fi
hdiutil verify "$DMG" >> "$LOG" 2>&1 || fail "The disk image is damaged."
{ lipo -archs "$BIN"; ls -l "$DMG"; shasum -a 256 "$DMG"; echo DONE; } >> "$LOG" 2>&1
echo "Ready: $DMG ($(lipo -archs "$BIN"))"
open -R "$DMG"
