New in this version:

- **No more restarting agent sessions after an update** (Linux): each agent's pr2bar connection switches to the new version
  by itself at its next request, and the agent notices nothing.

  This starts with this version. Sessions still running 2.3.0 or older need one last restart: in Claude Code, type `/mcp`,
  choose pr2bar and Reconnect; quit the Claude desktop app from its tray icon and open it again.

**Linux:** download the `.deb` (Ubuntu 24.04 and later, Debian 13 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. On Ubuntu 22.04 or Debian 12, or to build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. This version has not been tried on a
Mac yet. The Swift app, 1.8.1, is the last version made for it.

Not in this version yet: opening sessions in Orca and T3 Code, and installing updates from the app.
