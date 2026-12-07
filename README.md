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

The [Noctalia plugin](https://github.com/ex1side/noctalia-vivo-tws) comes in two editions:

- **2.x** uses this service: it follows `vivo-tws watch --follow`, so the bar and panel update
  the moment something changes, and sends changes through the CLI. Install this service first.
  If the plugin's bar widget is enough, hide the tray icon with `tray = false` (see below).
- **[1.0.0](https://github.com/ex1side/noctalia-vivo-tws/releases/tag/v1.0.0)** is the
  standalone edition: a bundled Python helper that polls every 30 s, no service needed.

Only one program can hold the earbuds' control connection, so don't run plugin 1.x and this
service together.

## CLI

```
vivo-tws                     # same as status
vivo-tws status [--json]     # mode + battery, or the full state as JSON
vivo-tws battery
vivo-tws anc | transparency | off      # aliases: on/nc, tr/aware, normal
vivo-tws toggle [modes...]   # cycle, e.g. `vivo-tws toggle anc transparency`
vivo-tws set <key> <value>
vivo-tws watch [--follow]    # one JSON line per state change; --follow keeps running and
                             # prints {"serviceDown":true} while the service is unavailable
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
