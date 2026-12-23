New in this version:

- **Merged pull requests now leave the list by themselves**, at the check after the one that found them merged. In a group they
  stay until all of it is merged. To keep them, turn off "Remove merged ones from the list" in Settings.

**Linux:** download the `.deb` (Ubuntu 24.04 and later, Debian 13 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. On Ubuntu 22.04 or Debian 12, or to build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. This version has not been tried on a
Mac yet. The Swift app, 1.8.1, is the last version made for it.

Not in this version yet: opening sessions in Orca and T3 Code, and updates from the app.
