#!/bin/bash
# Runs install.sh the way the app's Update button does: started by the running app, which it has to quit and replace.
# Needs a Mac. It closes a running pr2bar, so it is meant for the build server.
set -euo pipefail
cd "$(dirname "$0")/.."
[ "$(uname -s)" = Darwin ] || { echo "Only on a Mac"; exit 1; }
[ -n "${CI:-}" ] || { echo "This closes a running pr2bar. Run it with CI=1 if that is fine."; exit 1; }
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
OLD="$T/home/Applications/pr2bar.app/Contents/MacOS/pr2bar"
mkdir -p "$(dirname "$OLD")" "$T/bin"

# Stands in for the old app: starts the installer and waits for it, like the real one.
cat > "$T/old.c" <<'C'
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
int main(void) {
  int code = system("bash install.sh > \"$UPDATE_LOG\" 2>&1");
  printf("still running\n"); fflush(stdout);
  sleep(30);
  return code;
}
C
xcrun clang "$T/old.c" -o "$OLD"
# Records the new app being opened, instead of opening it.
printf '#!/bin/bash\necho "$1" >> "%s/opened"\n' "$T" > "$T/bin/open"; chmod +x "$T/bin/open"

HOME="$T/home" PATH="$T/bin:$PATH" UPDATE_LOG="$T/log" "$OLD" > "$T/old.out" &
pid=$!
for _ in $(seq 1 300); do kill -0 "$pid" 2>/dev/null || break; [ -s "$T/old.out" ] && break; sleep 1; done
for _ in 1 2 3 4 5 6 7 8 9 10; do [ -s "$T/opened" ] && break; sleep 1; done

fail() { echo "FAIL: $1"; cat "$T/log"; kill "$pid" 2>/dev/null || true; exit 1; }
[ -s "$T/old.out" ] && fail "the old app was not quit"
kill -0 "$pid" 2>/dev/null && fail "the old app is still running"
[ -s "$T/opened" ] || fail "the new app was not opened"
[ -f "$T/home/Applications/pr2bar.app/Contents/Resources/popover.html" ] || fail "the new app is not in place"
[ "$(wc -l < "$T/opened")" -eq 1 ] || fail "opened more than once"
echo "Updating from the app works"
