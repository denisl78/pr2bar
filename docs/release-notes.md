New in this version:

- **Builds with links:** open a pull request's merge checks to see each build of its newest commit, failed ones first.
  Click one to open it on Bitbucket Pipelines, Jenkins, GitHub Actions or GitLab. Agents get the builds in `list_prs`.
- **Deleted pull requests leave:** one whose repository is gone, or that the token can no longer see, stops counting as
  ready and shows no old status. After a day of that it leaves the list like a closed one, unless it comes back.
- **Most recent first:** pull requests, groups and workspace headings are ordered by their most recent change, unless
  you chose By status in Settings.
- **Clear merged tidies up:** Clear N merged also removes a group it leaves empty. Undo brings it back.

**Linux:** download the `.deb` (Ubuntu 22.04 and later, Debian 12 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. To build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. It has not been tried on a
Mac yet.
