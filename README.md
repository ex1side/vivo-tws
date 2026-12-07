# vivo-tws

Control vivo TWS earbuds live from Linux: noise cancellation, transparency, battery, EQ,
game mode and more. One small background service holds the earbuds' control connection.
The tray icon, a settings window, the `vivo-tws` CLI and the
[Noctalia plugin](https://github.com/ex1side/noctalia-vivo-tws) all talk to that service.

- **Service** (`vivo-tws daemon`): finds the paired earbuds, connects when they connect,
  reconnects on its own, shows low-battery notifications.
- **Tray icon** (StatusNotifierItem: KDE, Noctalia, waybar, XFCE, … and GNOME with an extension):
  icon by mode, battery in the tooltip, mode switching in the menu. Middle-click cycles modes.
- **Settings window** (`vivo-tws-gui`, GPUI): every setting in one place.
- **CLI** (`vivo-tws`, also installed as `vivo-anc`).

Works on any desktop running BlueZ. Supported models: **vivo TWS 4** (verified). Other vivo /
iQOO earbuds that use the same control protocol will probably work. Reports are welcome.

## Install

Needs Rust (stable), BlueZ, and the D-Bus development headers on some distros.

```sh
make install                 # into ~/.local (PREFIX=... to change)
systemctl --user daemon-reload
systemctl --user enable --now vivo-tws
vivo-tws status
```

The earbuds must be paired and connected in your normal Bluetooth settings. The service only
opens the control channel; audio stays with your sound server.

### GNOME

GNOME has no tray by default. Install the *AppIndicator and KStatusNotifierItem Support*
extension, or skip the tray and open **vivo TWS** from the app launcher.

### Noctalia

Plugin 2.x uses this service. If you use the plugin's bar widget, you can hide the tray icon
with `tray = false` (see below). Plugin 1.x talks to the earbuds directly; only one program can
hold the connection at a time, so don't run plugin 1.x and this service together.

## CLI

```
vivo-tws                     # same as status
vivo-tws status [--json]     # mode + battery, or the full state as JSON
vivo-tws battery
vivo-tws anc | transparency | off      # aliases: on/nc, tr/aware, normal
vivo-tws toggle [modes...]   # cycle, e.g. `vivo-tws toggle anc transparency`
vivo-tws set <key> <value>
vivo-tws watch               # one JSON line per state change
vivo-tws open                # open the settings window
vivo-tws daemon [--no-tray]  # the service itself (started by systemd)
```

`set` keys and values:

| key | values |
|-----|--------|
| `mode` | `anc`, `transparency`, `off` |
| `anc-level` | `adaptive`, `mild`, `standard`, `deep`, `plane`, `metro`, `bus` |
| `transparency` | `standard`, `voice` |
| `eq` | `standard`, `vocal`, `bass`, `treble`, `audiobook` |
| `game` | `on`, `off` |
| `wear-detection` | `on`, `off` |
| `cycle` (long-press) | `all`, `anc_transparency`, `anc_off`, `transparency_off` |
| `find` | `on`, `off` (plays a sound on the earbuds) |

Exit codes: 0 ok, 1 service or earbud error, 2 usage error.

## Configuration

`~/.config/vivo-tws/config.toml` (all keys optional). Run `systemctl --user reload-or-restart vivo-tws`
or send `SIGHUP` to apply changes.

```toml
mac = "1C:7A:43:85:F6:34"    # default: the paired device named vivo… / iQOO…
tray = true
toggle_modes = ["anc", "transparency", "off"]
low_battery = 15             # percent; 0 disables the warning
notify_mode = false          # notify on every noise-mode change
```

## Socket protocol

Newline-delimited JSON on `$XDG_RUNTIME_DIR/vivo-tws.sock`:
`{"cmd":"status"}`, `{"cmd":"set","key":"eq","value":"bass"}`, `{"cmd":"toggle","modes":["anc","off"]}`,
`{"cmd":"subscribe"}` (state now, then one line per change), `{"cmd":"open-window"}`.
Replies: `{"ok":true,"state":{...}}` or `{"ok":false,"error":"..."}`.

## Uninstall

```sh
make uninstall
```

## License

MIT
