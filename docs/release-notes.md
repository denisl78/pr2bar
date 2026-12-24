New in this version:

- **Ubuntu 22.04 and Debian 12:** the `.deb` now works there too, and so does the `apt` repository. It is the same package
  and the same address for every Ubuntu and Debian. See "With updates" in `rust/README.md`.

**Linux:** download the `.deb` (Ubuntu 22.04 and later, Debian 12 and later) or the `.rpm` (Fedora 40 and later), then
install it with `sudo apt install ./pr2bar_*_amd64.deb` or `sudo dnf install ./pr2bar-*.x86_64.rpm`, and open pr2bar
from the menu. To build it yourself, see `rust/README.md`.

**macOS:** there is no download. Build it from source with the steps in `README.md`. It has not been tried on a
Mac yet.
