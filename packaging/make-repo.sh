#!/bin/bash
# Makes a signed dnf and apt repository out of .rpm and .deb files.
# Usage: make-repo.sh <folder with packages> <new folder> <address it will be served at>
# Signs with the only secret key in GNUPGHOME. Needs createrepo-c, rpm, apt-utils and gnupg (Ubuntu's names).
set -euo pipefail
in=$(realpath "$1") url=${3%/}
mkdir "$2"
out=$(realpath "$2")

IFS=: read -r key created < <(gpg --batch --with-colons --list-secret-keys |
  awk -F: '$1 == "sec" { c = $6 } $1 == "fpr" { print $10 ":" c; exit }')
gpg --batch --armor --export "$key" > "$out/pr2bar.asc"

# dnf
mkdir "$out/rpm"
cp "$in"/*.rpm "$out/rpm/"
for f in "$out"/rpm/*.rpm; do
  # The same date each time, so that signing a version again gives the same file. dnf keeps its index for up to two days,
  # and would refuse a file that changed since. A signature can't be older than its key.
  built=$(rpm -qp --nosignature --qf '%{BUILDTIME}' "$f")
  date=$((built > created ? built : created + 1))
  rpmsign --define "__gpg $(command -v gpg)" --define "_gpg_name $key" \
    --define "_gpg_sign_cmd_extra_args --batch --faked-system-time $date!" --addsign "$f"
done
createrepo_c --quiet "$out/rpm"
gpg --batch --local-user "$key" --armor --detach-sign "$out/rpm/repodata/repomd.xml"
cat > "$out/pr2bar.repo" <<EOF
[pr2bar]
name=pr2bar
baseurl=$url/rpm
enabled=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=$url/pr2bar.asc
metadata_expire=6h
EOF

# apt
index=dists/stable/main/binary-amd64
mkdir -p "$out/deb/pool" "$out/deb/$index/by-hash/SHA256"
cp "$in"/*.deb "$out/deb/pool/"
cd "$out/deb"
apt-ftparchive packages pool > "$index/Packages"
gzip -9nk "$index/Packages"
for f in "$index"/Packages*; do
  cp "$f" "$index/by-hash/SHA256/$(sha256sum < "$f" | cut -d' ' -f1)"
done
o=APT::FTPArchive::Release
apt-ftparchive -o $o::Origin=pr2bar -o $o::Label=pr2bar -o $o::Suite=stable -o $o::Codename=stable \
  -o $o::Architectures=amd64 -o $o::Components=main -o $o::Acquire-By-Hash=yes release dists/stable > "$out/Release"
mv "$out/Release" dists/stable/Release
gpg --batch --local-user "$key" --clearsign --output dists/stable/InRelease dists/stable/Release
gpg --batch --local-user "$key" --armor --detach-sign --output dists/stable/Release.gpg dists/stable/Release
{
  printf 'Types: deb\nURIs: %s/deb\nSuites: stable\nComponents: main\nArchitectures: amd64\nSigned-By:\n' "$url"
  sed 's/^$/./; s/^/ /' "$out/pr2bar.asc"
} > "$out/pr2bar.sources"
