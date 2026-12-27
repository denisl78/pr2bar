New in this version:

- **The panel icon on GNOME after login:** when pr2bar starts before GNOME has loaded its AppIndicator extension, the
  icon now appears once the extension is up, instead of staying hidden until pr2bar was started again.

**Linux:** download the `.deb` (Ubuntu 22.04 and later, Debian 12 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. To build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. It has not been tried on a
Mac yet.
