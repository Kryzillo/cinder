#!/bin/sh
# Makes dist/Cinder-<version>-linux-x86_64.tar.gz from a release build (cargo build --release).
set -eu
cd "$(dirname "$0")/.."
ver=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
bin="${CARGO_TARGET_DIR:-target}/release"
name="Cinder-$ver-linux-x86_64"
rm -rf "dist/$name" "dist/$name.tar.gz"
mkdir -p "dist/$name"
cp "$bin/cinder" "$bin/cinder-helper" packaging/linux/install.sh packaging/linux/README.txt LICENSE THIRD-PARTY-LICENSES.txt assets/fonts/Geist-LICENSE.txt "dist/$name/"
chmod 755 "dist/$name/cinder" "dist/$name/cinder-helper" "dist/$name/install.sh"
tar -C dist -czf "dist/$name.tar.gz" "$name"
echo "dist/$name.tar.gz"
