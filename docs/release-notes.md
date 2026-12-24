New in this version:

- **Only open Jira issues:** issues that are resolved, or in a finished status your Jira workflow doesn't count as done
  (such as Completed), no longer show. Settings, under Issues, has Hide these Jira statuses to adjust the list.
- **Easier to connect Jira:** the Issues tab shows even before Jira is connected, with a Connect Jira button. A wrong site
  name now says that the site doesn't exist, and how to find the right address.

**Linux:** download the `.deb` (Ubuntu 24.04 and later, Debian 13 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. On Ubuntu 22.04 or Debian 12, or to build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. This version has not been tried on a
Mac yet. The Swift app, 1.8.1, is the last version made for it.

Not in this version yet: opening sessions in Orca and T3 Code, and installing updates from the app.
