# vivo-tws — design

Date: 2026-12-07 · Status: approved

## Intent

Control vivo TWS earbuds (noise mode, ANC strength, EQ, game mode, …) from any
Linux desktop — KDE, GNOME, Noctalia, Sway, COSMIC — with **live** state:
pressing the stem, taking an earbud out or a battery change shows up at once,
not on the next poll. Today this exists only as a Noctalia plugin whose Python
helper reconnects over RFCOMM for every read (~600 ms, polled every 30 s).

One background service owns the earbud connection; everything else — a tray
icon, a GPUI window, the Noctalia plugin and a CLI — is a client of it.

## Goals

- A headless user service that keeps one RFCOMM connection to the earbuds,
  reconnects automatically when they connect, and pushes state changes to
  clients as they happen.
- A system tray icon (StatusNotifierItem) that shows the noise mode and
  battery, switches modes from its menu, and opens the window.
- A GPUI window with the same controls as the Noctalia panel.
- A CLI (`vivo-tws`, with `vivo-anc` kept as an alias) for terminals,
  shortcuts and scripts, including a streaming `watch` command.
- The Noctalia plugin (ex1side/noctalia-vivo-tws) switches to this service and
  drops `vivo_tws.py`.
- Works on KDE, GNOME (+ AppIndicator extension, or without a tray via the
  launcher entry), Noctalia, wlroots compositors; Wayland and X11.

## Non-goals

- Windows / macOS.
- Firmware updates, multipoint switching or unpairing, changing double-tap
  actions (TWS 4 ignores the command), spatial audio (payload unknown).
- Brands other than vivo / iQOO.
- Verifying models other than TWS 4 (they get a best-effort profile table).

## Anti-goals (a failure even if it "works")

- The service keeps the earbuds busy or drains them: no polling faster than
  once a minute; rely on pushed notifications.
- Opening the control channel disturbs audio playback or the phone's
  connection.
- Needing root, a running GUI, or GNOME extensions for basic control.
- The tray or window crashing takes the connection (and Noctalia) down.

## Constraints and known facts

Protocol (verified on vivo TWS 4, DPD2327A, QCC3081, firmware 2.60.1, in the
Noctalia plugin work):

- Classic Bluetooth RFCOMM, service UUID
  `00000837-d102-11e1-9b23-00025b00a5a5`; channel 11 on TWS 4 (13 on others).
  The earbuds accept **one** RFCOMM client at a time.
- Frame: `FF ver flags len vendor(2) cmd(2) payload`; flags bit0 = trailing XOR
  byte, bit1 = 16-bit length. Vendor `0x000A` (GAIA) for the handshake, `0x001B`
  (vivo) otherwise. Reply/notification command = request `| 0x8000`; payload
  byte 0 is a status (`00` = ok).
- Handshake `0x0300` v4 → `0x8300`. After it the earbuds send `0x8509`
  (time request; answer `0x0509` with century, year%100, month, day, h, m, s).
- Push notifications start after registering `0x0202`–`0x0206` (v4, empty).
  Unsolicited `0x8207` (battery), `0x820D` (wear), `0x8230`, `0x8224`
  (telemetry JSON, field `V` = firmware) were seen.
- Commands (v3, all verified with read-back on TWS 4 unless noted):

  | Feature | Query → report | Set (payload) |
  |---|---|---|
  | Noise | `0230` → `[00 mode lvl tr]` | `0130 [mode lvl tr]`; mode 0 ANC / 1 off / 2 transparency; lvl used only in ANC, tr only in transparency |
  | ANC level | — | 3 adaptive, 1 mild, 0 standard, 2 deep, 5 plane, 6 metro, 7 bus |
  | Transparency | — | 1 standard, 2 voice |
  | Battery | `0207` (v4) → `[00 L R case chg]`, >100 = unknown, chg bits 0/1/2 | — |
  | Wear | `020D` → `[00 flags]` 01 L-case, 02 R-case, 04 L-worn, 08 R-worn | — |
  | EQ | `0218` → `[00 eq]` | `0118 [eq]` 0,1,2,3,5 (0x0B accepted, not exposed) |
  | Game mode | `0251` → `[00 on]` | `0151 [0/1]` |
  | Wear detection | `0203` → `[00 on]` | `0103 [0/1]` |
  | Long-press cycle | `0231 [05]` → `[00 05 L R]` | `0131 [05 c c]` 0x0B/0A/08/09 |
  | Double tap | `0202` → `[00 L R]` | read-only |
  | Model / chip | `021B` → `[00 n model m chip]` | — |
  | Devices | `0249` → `[g count]{mac6 ?3 state nlen name}` | read-only |
  | Find | — | `0120 [1/0]` (**unverified on hardware**) |

- The current JSON state shape (output of `vivo_tws.py json status`) is what the
  Noctalia plugin renders; keep it field-compatible.
- GPUI: the official crate (docs.rs/gpui, 0.2.x) is a year old; Zed is
  splitting GPUI into its own repo. Community snapshots (`gpui-ce`, `gpui-pre`)
  and `gpui-component` exist; APIs break between versions. Rust 1.100 is
  installed.
- GNOME has no tray without the AppIndicator / Status Tray extension; tooltips
  are not shown there.

## Approaches considered

- **A. One process** (connection + tray + window). Simplest, but GPUI/wgpu stays
  resident (~80–150 MB) just to sit in the tray, and a GUI crash drops the
  connection for every client.
- **B. Service + separate window program — chosen.** `vivo-tws daemon` is small,
  headless, holds the connection, serves clients over a Unix socket and draws
  the tray (ksni, no GPU). The GPUI window is a separate binary started on
  demand. GPUI cost is paid only while the window is open; the service runs as
  a systemd user unit identically on every desktop.
- **C. Service, tray and window as three programs.** Cleanest split, but the
  tray is small and dependency-light; a third autostarted process buys nothing.

## Design

### Repository and binaries

New public repo `ex1side/vivo-tws`, MIT, Cargo workspace:

- `crates/proto` — frame codec, command builders, report parsers, device
  profiles, `State` model. Pure, no I/O; unit-tested against captured bytes.
- `crates/ipc` — serde message types and the socket path; shared by all.
- `crates/daemon` → binary **`vivo-tws`**: subcommand `daemon` runs the
  service + tray; every other subcommand is the CLI client.
- `crates/gui` → binary **`vivo-tws-gui`**.
- `dist/`: `vivo-tws.service` (systemd user unit), `vivo-tws-gui.desktop`,
  icons, later a PKGBUILD. `vivo-anc` is installed as a symlink to `vivo-tws`
  (argv[0] = `vivo-anc` behaves like the old CLI).

### Service (`vivo-tws daemon`)

- Async runtime: tokio. Bluetooth via `bluer` (BlueZ D-Bus): find the device
  (config MAC, else the paired device whose name contains "vivo"/"iqoo"),
  watch its `Connected` property.
- On connect: open RFCOMM. Preferred: register a BlueZ client profile for the
  UUID and let BlueZ resolve the channel via SDP; fallback: cached channel,
  then 11, 13, 1–30 (as the Python helper does). Then handshake, answer the
  time request, register notifications, run the initial queries, publish state.
- Reading loop decodes frames and updates `State`; every change is broadcast
  to subscribers. A battery query once every 5 min as a safety net (pushes do
  the real work); no other polling.
- Writes are serialized through one command queue; each set waits for its ack
  (`0x81xx`) with a timeout, then re-queries the affected value. `mode` keeps
  the current ANC level / transparency type (same rule as the plugin).
- On disconnect / error: state becomes `connected: false`, close the socket,
  wait for BlueZ `Connected` again (backoff 2 s → 30 s if the RFCOMM open fails
  while connected).
- Desktop notifications (freedesktop, `notify-rust`): low battery (threshold,
  hysteresis 5 %), optional mode-change notice. Settings in
  `~/.config/vivo-tws/config.toml`: `mac`, `tray`, `toggle_modes`,
  `low_battery`, `notify_mode`; reloaded on SIGHUP / file change.
- Caches channel and firmware in `~/.cache/vivo-tws/`.
- Single instance: refuse to start if the socket is live.

### IPC

Unix socket `$XDG_RUNTIME_DIR/vivo-tws.sock`, newline-delimited JSON.

- Requests: `{"cmd":"status"}`, `{"cmd":"set","key":"eq","value":"bass"}`,
  `{"cmd":"toggle","modes":["anc","transparency"]}`, `{"cmd":"subscribe"}`,
  `{"cmd":"open-window"}`.
- Replies: `{"ok":true,"state":{…}}` or `{"ok":false,"error":"…"}`. A
  subscription first sends the full state, then one line per change.
- Keys/values: exactly the ones `vivo_tws.py json set` accepts today (`mode`,
  `anc-level`, `transparency`, `eq`, `game`, `wear-detection`, `cycle`, `find`).
- State JSON: field-compatible with today's plugin snapshot (`connected`,
  `found`, `name`, `mac`, `mode`, `ancLevel`, `transparency`, `battery{left,
  right,case:{level,charging}}`, `wear`, `eq`, `game`, `wearDetection`,
  `cycle`, `doubleTap`, `model`, `chip`, `firmware`, `devices`) plus `pending`
  and `error`.

### CLI

`vivo-tws status [--json] | battery | anc | transparency | off | toggle [modes]
| set <key> <value> | watch | open`. `watch` prints one state JSON per line until
killed (for Noctalia's `runStream`). If the service is not running, print how to
start it (`systemctl --user enable --now vivo-tws`) and exit non-zero; the CLI
never opens RFCOMM itself.

### Tray (inside the service, `ksni`)

- Icon: the current mode (ANC / transparency / normal / disconnected), shipped
  as embedded pixmaps so it doesn't depend on the icon theme.
- Tooltip (KDE, Noctalia): mode and L/R/case battery.
- Menu: battery line(s) (disabled items) · ANC / Transparency / Normal (radio)
  · Game mode (check) · Open window · Quit.
- Left click (Activate): open the window. Middle click: toggle mode.
- `tray = false` (config) or `--no-tray` turns it off (Noctalia users who use
  the plugin widget).

### Window (`vivo-tws-gui`)

- GPUI + gpui-component, ~430 px wide, content height (no hidden scroll).
  Same sections as the Noctalia panel: header (name, model, firmware, find,
  refresh) · battery + wear per earbud and case · noise modes, ANC strength,
  transparency type · sound & controls (EQ, game mode, wear detection,
  long-press cycle, double tap read-only) · paired devices.
- Subscribes to the service; renders state; sends commands; shows `pending`
  and `error`. If the service is down, says so with the start command.
- Started by the tray / `vivo-tws open` / the launcher entry. Single
  instance: a second launch asks the running one (via the service) to come
  forward, then exits.
- Follows the system light/dark preference.

### Noctalia plugin migration (repo ex1side/noctalia-vivo-tws)

- `service.luau`: replace polling with `noctalia.runStream("vivo-tws watch")`;
  `set` / `toggle` via `runAsync({"vivo-tws", …})`; restart the stream if it
  ends. Bar and panel stay as they are (same JSON).
- Remove `vivo_tws.py`; dependency becomes `vivo-tws`.
- Done after the service is usable, as the last milestone.
- **Before changing the plugin**, release the current standalone version
  (Python helper, no backend needed) so users can keep installing it: tag the
  current commit `v1.0.0` and publish a GitHub release describing it as the
  standalone edition. The migrated plugin becomes `2.0.0` (`version` in
  `plugin.toml`), and both READMEs say which to pick: 1.x needs only
  `python3`, 2.x needs the `vivo-tws` service and gets live updates.

### Testing

- `proto`: unit tests from the hex captured on TWS 4 (handshake, noise, battery,
  wear, EQ, devices, telemetry, 16-bit length and XOR frames, garbage resync).
- `daemon`: integration tests with a fake earbud over a socket pair
  (reconnect, ack timeout, pushed changes reach subscribers, set keeps levels).
- Manual checklist on real hardware: every control, stem press reflected live,
  earbud out/in, case open/close, reconnect after BT off/on, audio unaffected,
  Noctalia plugin, KDE and GNOME trays.

## Calls I made (correct me)

- Names: repo `vivo-tws`, binaries `vivo-tws` + `vivo-tws-gui`, `vivo-anc`
  alias kept; repo public, MIT (like the plugin).
- Repo lives at `~/Projects/vivo-tws`.
- tokio + bluer + ksni + notify-rust; GPUI from a pinned community snapshot
  (gpui-ce or gpui-pre, whichever builds) with gpui-component.
- Tray lives in the service process; window is on demand.
- Battery safety-net query every 5 min; otherwise push-driven.
- On GNOME without a tray extension the launcher entry is the way in; no
  in-app nagging about extensions beyond a README note.
- Installation: `cargo install` + `dist/` files and a README; AUR package later.
- The service starts the window by running `vivo-tws-gui` from its own
  executable's directory first, then `$PATH`. On Wayland "come forward" is
  best effort (compositors may only flash the window).
- Several vivo earbuds paired: use the one that is connected; if more than one
  is, the first; `mac` in the config overrides.
- Tray is on by default; the Noctalia plugin README tells its users to set
  `tray = false` if they don't want both.

## Left to the builder

- Exact GPUI snapshot/version and gpui-component version.
- BlueZ profile registration vs channel probing details.
- Icon artwork; window styling within "matches the Noctalia panel's layout".
- Internal module layout.
