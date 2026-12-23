New in this version:

- **Comments:** a notification when someone comments on a pull request in your list, and a count of the unread ones. On
  Bitbucket Cloud your token needs `read:user:bitbucket` for this.
- **Update:** when a pull request is behind its target branch and has to be up to date, bring it up to date from the list, on
  GitHub and GitLab.
- The instructions for coding agents have the right path for the `.deb` and `.rpm`.

**Linux:** download the `.deb` (Ubuntu 24.04 and later, Debian 13 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. On Ubuntu 22.04 or Debian 12, or to build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. This version has not been tried on a
Mac yet. The Swift app, 1.8.1, is the last version made for it.

Not in this version yet: opening sessions in Orca and T3 Code, and updates from the app.
