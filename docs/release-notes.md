New in this version:

- **Browse for the folder:** when pr2bar asks which folder an issue's code is in, **Browse…** opens the system's own
  folder chooser.
- **Copilot CLI on macOS:** Start in… offers Copilot CLI on macOS too. It opens in Terminal, in the issue's folder, with
  the prompt copied to paste.
- **A group for every agent's pull request:** agents now put each pull request they create in a group named after its
  work, even a single one. No group keeps what pr2bar found by itself. Agents get the new rule when their pr2bar
  connection restarts; to update the instructions in their files too, press Update next to them under Coding agents.

**Linux:** download the `.deb` (Ubuntu 22.04 and later, Debian 12 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. To build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. It has not been tried on a
Mac yet.
