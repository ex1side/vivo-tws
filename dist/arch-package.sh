#!/bin/sh
# Build pacman packages (.pkg.tar.zst) from the release tarballs in DIR, for every
# architecture whose tarball is present. Runs on Arch Linux (makepkg); the packages
# only repackage the prebuilt binaries, so both architectures build on x86_64.
#   dist/arch-package.sh DIR VERSION
set -eu
DIR=$(cd "$1" && pwd)
VERSION=$2
TEMPLATE=$(cd "$(dirname "$0")" && pwd)/aur

for ARCH in x86_64 aarch64; do
    TARBALL="vivo-tws-$VERSION-$ARCH-linux.tar.gz"
    [ -f "$DIR/$TARBALL" ] || continue
    WORK=$(mktemp -d)
    cp "$DIR/$TARBALL" "$TEMPLATE/vivo-tws.install" "$WORK/"
    SUM=$(sha256sum "$DIR/$TARBALL" | cut -d' ' -f1)
    # local source instead of the release URL; only this architecture's checksum matters
    # shellcheck disable=SC2016  # $url and $pkgver are PKGBUILD text, not shell variables
    sed -e "s/@VERSION@/$VERSION/" -e "s/@SHA256_X86_64@/$SUM/" -e "s/@SHA256_AARCH64@/$SUM/" \
        -e 's|"\$url/releases/download/v\$pkgver/|"|' \
        "$TEMPLATE/PKGBUILD.in" > "$WORK/PKGBUILD"
    sed "s/^CARCH=.*/CARCH=\"$ARCH\"/" /etc/makepkg.conf > "$WORK/makepkg.conf"
    (cd "$WORK" && PKGDEST="$DIR" makepkg --config "$WORK/makepkg.conf" --nodeps --force --noconfirm)
    rm -rf "$WORK"
done
ls -l "$DIR"/*.pkg.tar.zst
