#!/bin/sh
# Install vivo-tws from a release tarball into ~/.local (or PREFIX) and start it.
#   ./install.sh              install and start the service
#   ./install.sh --uninstall  stop and remove everything
set -eu

PREFIX=${PREFIX:-"$HOME/.local"}
BINDIR="$PREFIX/bin"
UNITDIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
AUTOSTART="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/vivo-tws.desktop"
HERE=$(cd "$(dirname "$0")" && pwd)

has_systemd_user() {
    command -v systemctl >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1
}

if [ "${1:-}" = "--uninstall" ]; then
    if has_systemd_user; then systemctl --user disable --now vivo-tws 2>/dev/null || true; fi
    pkill -x vivo-tws 2>/dev/null || true
    rm -f "$BINDIR/vivo-tws" "$BINDIR/vivo-tws-gui" "$BINDIR/vivo-anc" "$UNITDIR/vivo-tws.service" "$AUTOSTART" \
        "$PREFIX/share/applications/vivo-tws-gui.desktop" "$PREFIX/share/icons/hicolor/scalable/apps/vivo-tws.svg"
    if has_systemd_user; then systemctl --user daemon-reload; fi
    echo "vivo-tws removed."
    exit 0
fi

install -Dm755 "$HERE/vivo-tws" "$BINDIR/vivo-tws"
install -Dm755 "$HERE/vivo-tws-gui" "$BINDIR/vivo-tws-gui"
ln -sf vivo-tws "$BINDIR/vivo-anc"
install -Dm644 "$HERE/vivo-tws-gui.desktop" "$PREFIX/share/applications/vivo-tws-gui.desktop"
install -Dm644 "$HERE/vivo-tws.svg" "$PREFIX/share/icons/hicolor/scalable/apps/vivo-tws.svg"

if has_systemd_user; then
    mkdir -p "$UNITDIR"
    sed "s|/usr/bin/vivo-tws|$BINDIR/vivo-tws|" "$HERE/vivo-tws.service" > "$UNITDIR/vivo-tws.service"
    systemctl --user daemon-reload
    systemctl --user enable --now vivo-tws
    echo "vivo-tws installed and running (systemctl --user status vivo-tws)."
else
    mkdir -p "$(dirname "$AUTOSTART")"
    sed "s|^Exec=vivo-tws|Exec=$BINDIR/vivo-tws|" "$HERE/vivo-tws-autostart.desktop" > "$AUTOSTART"
    nohup "$BINDIR/vivo-tws" daemon >/dev/null 2>&1 &
    echo "vivo-tws installed; it starts at login (no systemd user session found)."
fi
case ":$PATH:" in *":$BINDIR:"*) ;; *) echo "Note: add $BINDIR to your PATH to use the vivo-tws command." ;; esac
