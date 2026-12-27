New in this version:

- **The right monitor:** with several monitors, the window opens on the one whose panel shows the pr2bar icon. Before, it
  could open on another monitor.
- **How to update:** when a new version is out, Settings shows the `apt` or `dnf` command for your system, with Copy.
  If pr2bar's package repository isn't set up yet, the command adds it first, so later versions come with your system's
  updates.

**Linux:** download the `.deb` (Ubuntu 22.04 and later, Debian 12 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. To build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. It has not been tried on a
Mac yet.
