New in this version:

- **How long merged ones stay:** Settings, Keep merged ones: for 1 hour (the default), 1 day or 1 week, until their
  group is through, or until you remove them. Before, a merged pull request in a group stayed until all of the group was
  merged, which could be never. A group is through once each one is merged or declined.
- **Comments for agents:** the MCP server has `list_comments`, with the comments pr2bar keeps for tracked pull
  requests, which are unread, and which are unresolved. Agents see it after their MCP server restarts.

**Linux:** download the `.deb` (Ubuntu 22.04 and later, Debian 12 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. To build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. It has not been tried on a
Mac yet.
