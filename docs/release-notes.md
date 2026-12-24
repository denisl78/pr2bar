New in this version:

- **When each pull request last changed:** every row now says it, as 10m, 3h, 2d or a date. Hover over it for the exact time.
- **Most recently changed first:** in Settings, Order pull requests can now put the latest activity at the top of each group,
  instead of ordering by status.
- **pr2bar tells you about new versions.** Once a day it looks for a newer release and shows a note with What's new and a
  Download link for your system. Settings has Check now, and a switch to turn it off.
- **Fixed:** opening a dropdown in the window, such as Check every or the group picker, closed the window.

**Linux:** download the `.deb` (Ubuntu 24.04 and later, Debian 13 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. On Ubuntu 22.04 or Debian 12, or to build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. This version has not been tried on a
Mac yet. The Swift app, 1.8.1, is the last version made for it.

Not in this version yet: opening sessions in Orca and T3 Code, and installing updates from the app.
