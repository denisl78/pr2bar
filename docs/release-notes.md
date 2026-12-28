New in this version:

- **Every agent groups the same way:** the grouping rules now come with pr2bar's MCP server, so agents such as Copilot
  follow them too, not only Claude Code: no group for a single pull request, one group per piece of work, named after
  the work. Agents get them when their pr2bar connection restarts.

**Linux:** download the `.deb` (Ubuntu 22.04 and later, Debian 12 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. To build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. It has not been tried on a
Mac yet.
