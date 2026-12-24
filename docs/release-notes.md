New in this version:

- **Issues tab:** next to Mine and To review, the open issues assigned to you, from Jira Cloud, GitHub and GitLab, the most
  recently updated first. Connect Jira in Settings, under Accounts, with your site, email and an Atlassian API token. In the
  new Issues section of Settings you can turn the tab off, get notified when an issue is assigned to you, and limit Jira to
  some projects.
- **Filter at the top:** type to show only matching pull requests and issues, by title, repo, number, author, branch or
  status. Esc clears it.
- **Add PR/MR:** the button next to the filter opens the field to paste links and choose a group. Ctrl+V with links still
  adds them from anywhere in the window.

**Linux:** download the `.deb` (Ubuntu 24.04 and later, Debian 13 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. On Ubuntu 22.04 or Debian 12, or to build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. This version has not been tried on a
Mac yet. The Swift app, 1.8.1, is the last version made for it.

Not in this version yet: opening sessions in Orca and T3 Code, and installing updates from the app.
