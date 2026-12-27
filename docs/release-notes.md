New in this version:

- **Unresolved comments stay:** a comment by someone else stays on the pull request until its thread is resolved, even
  after you read it. The row shows a grey comment count, and the comment shows in grey when you open the row. New
  comments keep the blue count. This works for Bitbucket Cloud, Bitbucket Data Center 8.9 and later, and GitLab. GitHub
  comes later.

**Linux:** download the `.deb` (Ubuntu 22.04 and later, Debian 12 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. To build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. It has not been tried on a
Mac yet.
