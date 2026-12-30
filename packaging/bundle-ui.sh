#!/bin/bash
# Makes pr2bar-ui's package, a .deb or an .rpm, that needs pr2bar of the same version: the two share the Jira
# connection and pr2bar's files, so apt and dnf always update them together.
#   bash packaging/bundle-ui.sh deb|rpm
set -euo pipefail
kind=${1:?deb or rpm}
cd "$(dirname "$0")/../rust"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
test -n "$version"
case $kind in
  deb) config="{\"bundle\":{\"linux\":{\"deb\":{\"depends\":[\"libc6 (>= 2.35)\",\"pr2bar (= $version)\"]}}}}" ;;
  rpm) config="{\"bundle\":{\"linux\":{\"rpm\":{\"depends\":[\"pr2bar = $version\"]}}}}" ;;
  *) echo "deb or rpm" >&2; exit 2 ;;
esac
cd crates/pr2bar-ui
cargo tauri build --bundles "$kind" --config "$config"
