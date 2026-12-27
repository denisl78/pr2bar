New in this version:

- **Fixed a freeze:** clicking Copy command in Settings, next to a new version, stopped pr2bar for good in 2.4.4 and
  2.4.5. If that happened to you, end it with `pkill -xf /usr/bin/pr2bar`, which leaves the agents' pr2bar
  alone. Then update and open it again.

**Linux:** download the `.deb` (Ubuntu 22.04 and later, Debian 12 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. To build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. It has not been tried on a
Mac yet.
