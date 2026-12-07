#!/bin/sh
# Build release artifacts into ./out: tarball, .deb and .rpm for this machine's architecture.
# Needs cargo-deb and cargo-generate-rpm (cargo install cargo-deb cargo-generate-rpm).
set -eu
cd "$(dirname "$0")/.."

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ARCH=$(uname -m)
NAME="vivo-tws-$VERSION-$ARCH-linux"

cargo build --release --workspace --locked

rm -rf out && mkdir -p "out/$NAME"
cp target/release/vivo-tws target/release/vivo-tws-gui \
   dist/vivo-tws.service dist/vivo-tws-gui.desktop dist/vivo-tws.svg dist/vivo-tws-autostart.desktop \
   dist/install.sh LICENSE README.md "out/$NAME/"
tar -C out -czf "out/$NAME.tar.gz" "$NAME"
rm -rf "out/$NAME"

cargo deb -p vivo-tws --no-build --no-strip -o out/
cargo generate-rpm -p crates/daemon -o out/
ls -l out
