New in this version:

- **No more stale MCP servers:** an agent's pr2bar MCP server whose program was removed, such as an old copy in
  ~/.local/bin, can't move to the new version, and it kept rewriting the list in its old way, dropping things like the
  build links. pr2bar now stops such servers and says which agent to reconnect (in Claude Code: `/mcp`).

**Linux:** download the `.deb` (Ubuntu 22.04 and later, Debian 12 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. To build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. It has not been tried on a
Mac yet.
