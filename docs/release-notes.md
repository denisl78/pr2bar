New in this version:

- **Looks like the rest of your desktop on Linux:** the window takes its colors and font from your GTK theme, and follows a
  change of theme or font right away. Colors used for text are kept readable on the theme's background.
- **Says which agent sessions to restart after an update:** agents keep running the previous pr2bar until their session
  restarts. A note now names them, such as "Claude Code (2) and the Claude desktop app", and goes away once they are
  restarted. From the next update on, the agents themselves also say so.
- **Fixed:** an agent session still on an older pr2bar could erase dates, comments and read markers when it changed the
  list. Each version now keeps what a newer one saved. Merged and closed pull requests that have no date yet get one.

**Linux:** download the `.deb` (Ubuntu 24.04 and later, Debian 13 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. On Ubuntu 22.04 or Debian 12, or to build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. This version has not been tried on a
Mac yet. The Swift app, 1.8.1, is the last version made for it.

Not in this version yet: opening sessions in Orca and T3 Code, and installing updates from the app.
