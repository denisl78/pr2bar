New in this version:

- **Copilot in JetBrains IDEs and VS Code:** Settings, Coding agents, now also sets up the Copilot plugin of IntelliJ
  IDEA and the other JetBrains IDEs, and VS Code, so their agents can use pr2bar. Your other servers and settings stay
  as they are, and Remove takes out only what pr2bar added. Restart the IDE's agent afterwards.

**Linux:** download the `.deb` (Ubuntu 22.04 and later, Debian 12 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. To build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. It has not been tried on a
Mac yet.
