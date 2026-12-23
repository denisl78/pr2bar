New in this version:

- **How far back:** in Settings, leave out pull requests older than a number of days when pr2bar finds your own and the ones
  to review. By default it finds every open one.
- **Your own pull requests are now added to the list by themselves.** To choose each time, set "When it finds one" to "Ask me
  first" in Settings. If you changed a finding or notification setting before, yours stays as it was.

**Linux:** download the `.deb` (Ubuntu 24.04 and later, Debian 13 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. On Ubuntu 22.04 or Debian 12, or to build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. This version has not been tried on a
Mac yet. The Swift app, 1.8.1, is the last version made for it.

Not in this version yet: opening sessions in Orca and T3 Code, and updates from the app.
