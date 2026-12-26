#!/usr/bin/env bash
# Pack a release file for install.sh.
# Usage: deploy/package.sh BINARY ARCH OUT_DIR
set -euo pipefail
cd "$(dirname "$0")/.."
bin=$1 arch=$2 out=$3
v=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name="rspanel-$v-linux-$arch"
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/$name" "$out"
install -m755 "$bin" "$tmp/$name/rspanel"
install -m644 deploy/rspanel.service config.example.toml LICENSE "$tmp/$name/"
install -m755 install.sh "$tmp/$name/install.sh"
cp -R web "$tmp/$name/web"
tar --owner=0 --group=0 --sort=name -C "$tmp" -czf "$out/$name.tar.gz" "$name"
echo "$out/$name.tar.gz"
