#!/bin/sh
# Build dependencies on Debian/Ubuntu (used by CI).
set -eu
SUDO=$([ "$(id -u)" -eq 0 ] && echo "" || echo sudo)
$SUDO apt-get update -q
$SUDO apt-get install -yq --no-install-recommends \
    build-essential pkg-config curl ca-certificates git \
    libdbus-1-dev \
    libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libx11-xcb-dev libx11-dev \
    libwayland-dev libvulkan-dev libfontconfig-dev libfreetype-dev
