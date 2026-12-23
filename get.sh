#!/bin/bash
# Installs or updates pr2bar: downloads the source of the newest release, builds it on this Mac, and opens it.
#
#   curl -fsSL https://raw.githubusercontent.com/idanso/pr2bar/master/get.sh | bash
#
# Optional: a version to install, for example  bash get.sh v1.6.0
set -euo pipefail

REPO="https://github.com/idanso/pr2bar"

main() {
  local tag="${1:-}" dir
  if [ "$(uname -s)" != Darwin ]; then echo "pr2bar is a Mac app."; exit 1; fi
  if [ "$(sw_vers -productVersion | cut -d. -f1)" -lt 13 ]; then echo "pr2bar needs macOS 13 or later."; exit 1; fi
  if ! xcrun --find swiftc >/dev/null 2>&1; then
    echo "Apple's command line tools are needed to build pr2bar. Run this, wait for it to finish, then try again:"
    echo "    xcode-select --install"
    exit 1
  fi

  if [ -z "$tag" ]; then
    # The "latest" page forwards to the newest version.
    tag="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$REPO/releases/latest")" || { echo "Couldn't reach GitHub."; exit 1; }
    tag="${tag##*/}"
  fi
  if ! [[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then echo "Couldn't find the newest version of pr2bar."; exit 1; fi

  dir="$(mktemp -d)"
  echo "Downloading pr2bar ${tag#v}..."
  curl -fsSL "$REPO/archive/refs/tags/$tag.tar.gz" -o "$dir/pr2bar.tar.gz" || { echo "Couldn't download pr2bar $tag."; exit 1; }
  mkdir "$dir/source"
  LC_ALL=C tar -xzf "$dir/pr2bar.tar.gz" -C "$dir/source" --strip-components 1
  # On a failure the folder stays, so build.log can be read.
  bash "$dir/source/install.sh" || exit 1
  rm -rf "$dir"
}

# Runs only once the whole script has arrived.
main "$@"
