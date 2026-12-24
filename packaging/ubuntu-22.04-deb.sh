#!/bin/bash
# Turns the .deb that Tauri made on Ubuntu 22.04 into the package for Ubuntu 22.04.
# Usage: ubuntu-22.04-deb.sh <.deb> <folder for the new one>
# Needs dpkg-deb and objdump.
# Versions up to 2.4.2 download the first .deb of a release, by name: the new name has to sort after pr2bar_*_amd64.deb.
set -euo pipefail
glibc=2.35   # Ubuntu 22.04's
deb=$(realpath "$1")
mkdir -p "$2"
out=$(realpath "$2")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
dpkg-deb -R "$deb" "$work/root"

needs=$(objdump -T "$work/root/usr/bin/pr2bar" | grep -oE 'GLIBC_[0-9.]+' | sed 's/GLIBC_//' | sort -V | tail -1)
[[ -n $needs ]] || { echo "Can't tell which glibc the program needs." >&2; exit 1; }
if [[ $(printf '%s\n' "$needs" "$glibc" | sort -V | tail -1) != "$glibc" ]]; then
  echo "The program needs glibc $needs, and Ubuntu 22.04 has $glibc. Build it on Ubuntu 22.04." >&2
  exit 1
fi

# "~" sorts before the plain version, so after an upgrade of Ubuntu the usual package replaces this one.
control=$work/root/DEBIAN/control
sed -i -e 's/^Version: .*/&~ubuntu22.04/' -e "s/^Depends: /&libc6 (>= $glibc), /" "$control"
grep -q "^Depends: libc6 (>= $glibc), " "$control"
version=$(dpkg-deb -f "$deb" Version)
dpkg-deb --root-owner-group -b "$work/root" "$out/pr2bar_${version}_ubuntu22.04_amd64.deb"
