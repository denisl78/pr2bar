New in this version:

- **Close button:** open a pull request's merge checks and click Close pull request, then confirm, to end it without
  merging. Bitbucket declines it, GitHub and GitLab close it. The token needs the same write scope as for Merge on
  Bitbucket and GitLab, and Pull requests write access for a fine-grained GitHub token.
- **Closed ones leave the list too:** Keep merged and closed ones, in Settings, now covers declined and closed pull
  requests, with the same choices as merged ones.

**Linux:** download the `.deb` (Ubuntu 22.04 and later, Debian 12 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. To build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. It has not been tried on a
Mac yet.
