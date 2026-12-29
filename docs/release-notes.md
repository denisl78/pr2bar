New in this version:

- **Start an issue in Claude or Copilot:** in the Issues tab, click **Start in…** on an issue and pick Claude Code, the
  Claude desktop app (a code session or a chat) or Copilot CLI. A new session opens with the issue's key, title and
  link; nothing is sent until you press Enter. Copilot CLI opens in a terminal with the prompt copied, to paste.
- **The right folder by itself:** a GitHub or GitLab issue starts in the folder whose git origin is its repository,
  among the folders you used Claude Code and the Claude desktop app in. For a Jira issue, pick one of those folders
  once per project; pr2bar remembers it.

**Linux:** download the `.deb` (Ubuntu 22.04 and later, Debian 12 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. To build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. It has not been tried on a
Mac yet.
