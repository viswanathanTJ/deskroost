# DeskRoost backend design (Rust)

Status: approved 23 Dec 2026. Wave 1 is built (`crates/`). Screens: `design/prototype/`.

## Intent

Replace kitty + ssh + tmux with one app that feels native, for a laptop (Ubuntu) and a desktop PC
(Fedora). Existing tmux sessions and Claude chats keep running whatever happens to DeskRoost.

**Failure, even if it works:** a chat is lost or started twice, a kitty window is reshaped, typing
feels slower than ssh, or DeskRoost itself becomes a RAM problem.

## Approaches

| Option | Trade-off |
| --- | --- |
| Extend claude-deck | Fastest start. Rejected: tried and not good enough, one PC only, does not see ordinary tmux windows. |
| Separate hub and agent programs | Clear split, but two builds and two upgrades. |
| **One `deskroost` program with roles** | `deskroost serve --hub --agent`. One build, and the hub can move to another PC by changing config. **Chosen (proposal).** |

Remote terminal: a pseudo-terminal per browser tab running `tmux attach` shows one shared window and
the tmux status bar. **tmux control mode** sends each pane separately, which real tabs and splits need.
Chosen.

## Shape

```
browser / deskroost client --WSS over Tailscale--> hub --WSS opened by the agent--> agent (each PC)
                                                |                                 |- tmux (control mode)
                                              SQLite                              |- Claude chats and usage
                                              (login, PCs)                        |- metrics + local SQLite history
```

- Agents connect out to the hub. No PC exposes an agent port.
- Each agent stores its own history, so a hub or network outage leaves no hole in the charts.
- The web app is static files served by the hub.

| Crate | Job |
| --- | --- |
| `proto` | Message types and traits. No I/O. Frozen before other work starts. |
| `tmux` | Control-mode client, input, first screen, resync |
| `claude` | Finds chats in all profiles, state, tokens, limits |
| `metrics` | CPU, RAM, swap, disks, network, processes, GPU where readable; history |
| `hub` | Login, PC enrolment, routing, static files |
| `deskroost` | The program: config, roles, wiring |

## Rules that protect running work

1. The tmux socket is a required argument. Tests use `tmux -L <own name>` with `TMUX` unset and never
   the default socket.
2. DeskRoost never kills a tmux server or session on exit, crash or upgrade.
3. **Size:** the window shown in DeskRoost takes the size of the screen that shows it. DeskRoost marks it with
   `@deskroost-size` and uses `resize-window`; no other window changes. The size is given back when nobody
   shows the window, when someone types in an ordinary terminal showing it, and when DeskRoost ends, even if
   it is killed. Windows with a `window-size` other than `latest` are left alone. "Fit terminals to this
   screen" in Settings turns it off. `refresh-client -C` is not used: it resized other windows too.
4. A chat already running in any pane is opened, never resumed again. "Resume" is refused while a live
   process holds that session ID.
5. DeskRoost never types into a pane unless the user did.

## Terminal

- One control client per tmux session. Tested: a client gets no output from other sessions.
- Output is octal-escaped bytes. Decode to bytes; a character may be split between two lines.
- First screen: capture the pane with colours, cursor, alternate-screen and mouse state, then live
  output, with no gap and no repeat. The method must be proven by a test that writes numbered lines
  during the capture.
- Slow viewers: bounded queue per viewer. When it is full, drop it and send a fresh screen. Never slow
  tmux or other viewers. `pause-after` did not trigger in a first test and needs a proper one.
- Terminal traffic is binary frames on their own channel, never mixed with metrics.

## Claude

- Profiles: every config folder found through `CLAUDE_CONFIG_DIR` of running processes, plus configured
  ones. Never only `~/.claude`.
- State (running, waiting, idle) comes from hooks, checked against live processes. Hooks also record
  `TMUX_PANE`, to be verified, so a chat maps to its pane.
- Without hooks, state and name come from Claude Code's own `sessions/<pid>.json`, used only when its
  `procStart` matches the process. `idle` and `busy` were seen; `waiting` is assumed. Any other value,
  or no file, gives "unknown". This file is not a documented interface and may change.
- Installing hooks or the status-line wrapper changes Claude settings: only when the user asks, with a
  backup and a clean uninstall. The wrapper passes its input on to the existing status-line command.
- Tokens: read incrementally from chat files. One reply spans several rows with the same message ID;
  keep the last. Input, output, cache read and cache write stay separate.
- Limits: `rate_limits.five_hour` and `seven_day` from the status line, each optional. Also from
  `cachedUsageUtilization` in `.claude.json`, which Claude Code fills when it asks for the limits, for
  example after `/usage`. The newest wins. It can be hours old, so the page shows its age.
- Chat text is never stored or logged by DeskRoost.

## Metrics

Live every 2 s while someone watches, otherwise every 10 s. History: raw for 1 h, 1-minute averages
for 7 days, 15-minute averages for 90 days, set in config. Gaps stay gaps. The top processes are kept
with each 1-minute row. Temperatures and fans come from `/sys/class/hwmon`; only sensors with a
name a person knows are kept. Network per process is reported as "not available" at first.

## Security

- Listens on a Unix socket only this user and root can use: `$XDG_RUNTIME_DIR/deskroost/hub.sock`.
  `tailscale serve unix:<path>` gives HTTPS. A loopback port is optional, for a browser on the same PC.
  Reason: with a port, another account on the PC could take it during a restart and control the terminals.
- An agent on another PC accepts only an `https://` hub.
- Password login (Argon2id), random session cookie (`HttpOnly`, `Secure` over HTTPS, `SameSite=Strict`).
  First setup needs a one-time code printed on the hub PC.
- WebSockets check login and `Origin` before upgrading. Login attempts are rate limited.
- Each agent has its own key, approved once and revocable. The hub stores only a hash.
- No general "run a command" endpoint. A logged-in terminal is full access to that user account, so
  login protects everything.
- HTML previews (later) come from a separate origin.

## Budgets, measured on the laptop

| What | Target |
| --- | --- |
| Agent, idle | under 30 MB RAM, under 1% CPU |
| Key press to echo, added by DeskRoost on the same PC | under 10 ms at the 95th percentile |
| One pane flooding output | other panes stay within that target |

## Power, keep awake and wake (wave 4)

Checked on the laptop (Ubuntu, 23 Dec 2026). Fedora not checked yet.

- **Keep awake:** hold a systemd-logind inhibitor for `sleep:idle`. Taking one from the user's session
  worked without a password. From a background service the policy may ask for admin rights for `sleep`
  (`implicit any: auth_admin_keep`), so test it from the real service first. Lid handling needs its own
  inhibitor (`handle-lid-switch`), off by default. The lock ends if the agent stops; the screen then shows that.
- Keep awake blocks sleep only. It does not cancel a power-off schedule.
- **Wake at a time:** the hardware clock has a wake alarm, but only root can set it. Needs one small
  root-owned helper that accepts a time and nothing else, or a systemd timer with `WakeSystem=`.
  The laptop offers only `s2idle` sleep. Waking from sleep and from fully off are both untested.
- **Wake from another device:** Wake-on-LAN, sent by another PC on the same network. It cannot travel
  over Tailscale to a sleeping PC. The laptop's cable port is unplugged and wake is disabled on both
  its cable and Wi-Fi, so this is not available there now.
- Suspend and power off from a background service also need a policy rule. Installing that rule is a
  `sudo` step the user runs.

## Order

| Wave | Contents |
| --- | --- |
| **1 (this swarm)** | `tmux`, `claude`, `metrics`, `hub`, then wired together and tested end to end. Read-only except typing in terminals. |
| 2 | Real web app from the approved screens, first use on the laptop, then Fedora |
| 3 | Files and disk analysis, ending processes, cleanup with dry run |
| 4 | Alerts and bots, power schedule, keep awake, wake |
| 5 | Remote desktop, `deskroost` Linux client, Android |

Wave 1 installs nothing on Fedora and creates no services.

## Done, wave 1

One run of the real program against a separate tmux server shows: two windows stream separately; typing
reaches the right pane; reconnecting restores the screen; killing DeskRoost leaves tmux and its programs
running; no login or a wrong `Origin` is refused; budgets measured and reported.

## Left to the builder

Internal module layout, SQLite schema, exact message names, log format.

## Known effects of viewing a pane

- A bare `tmux attach` afterwards goes to the session viewed last.
- A program that asked for focus reports is told that it has focus. With `focus-events on` it may keep
  believing so.
- Typed keys, passwords included, stay in tmux's `show-messages` log until newer entries push them out.

## Rules for the web app

- The terminal must not answer queries (`ESC [ c` and the like). tmux already did, so a second answer
  would be typed into the program.
- Pastes go as `Paste` frames, never as `Input`. Otherwise a multi-line paste may run line by line.
- Ask for the current state after `Watch` and after a PC comes back. Events carry changes only.
- The page cannot see WebSocket pings, so it needs its own sign of life.
- `HistoryPage.resolution` does not give the spacing. Take gaps from the usual distance between points.
- Answers above 2 MB are refused. Split long `Usage` ranges.
- New tabs and splits are the requests `NewWindow` and `SplitPane`. They open in the folder of the
  named pane and never change what an attached terminal shows. `CloseWindow` and `ClosePane` close them.
- `crates/proto/samples.json` holds one of every message. The Rust test writes it (`UPDATE_SAMPLES=1`)
  and the web tests read it, so the two sides cannot drift apart.
- Past limit readings are not stored, so the forecast uses the average since the limit began.
- On a phone the pane keeps its tmux size: the view follows the cursor and a drag moves it.
- Memory per app adds up RSS, so shared pages count more than once. Say so, or measure PSS.
- PC names, titles and paths come from other programs: show them as text, never as HTML.

## Added 2026-12-23: chat alerts, push, addresses

- Rule `done`: a chat that was `busy` for at least `lasts` minutes and is `idle` now. A question in between belongs
  to the same task. `waiting` is told after 1 minute. Chats are asked for every 15 s.
- Web Push (`crates/alerts/src/push.rs`, `web/public/sw.js`): RFC 8291 encryption and RFC 8292 signing with `ring`.
  Each browser has its own place in the message list. 404/410 removes it. Only browsers get chat names; Telegram,
  Discord and the others never do. The key pair and the browsers are in `alerts.sqlite` (`push key`, `push devices`).
- Addresses are `#/PC/screen`. The PC in the address wins over the last one used. The last place is kept per browser tab.

## Added 2026-12-23: remote desktop (`crates/screen`, `web/src/remote.ts`, `web/src/screens/Remote.tsx`)

- Opened like a terminal: the pane id `screen:` or `screen:NAME`. The hub does not know the difference. Snapshot = about
  the screens plus a key frame, output = video and copied text in parts with a length. A resync restarts the encoder.
- Picture and input come from GNOME's own service (`org.gnome.Mutter.ScreenCast` and `RemoteDesktop` on the user's
  session bus), one connection per viewer. Closing it releases held keys. GNOME shows its orange sharing mark.
- Video is H.264 (VP8 as the last choice) made by a `gst-launch-1.0` process per viewer: Intel/AMD chip, NVIDIA, x264,
  openh264, vp8, the first that works. The browser decodes with WebCodecs, which needs https or localhost.
- `pace.rs`: the viewer reports each picture. Too much delay narrows what may be on its way; a connection that holds the
  encoder back for 2 s gets a lower data rate. The rate goes up again only when the user picks a quality.
- Not done: sound, files, the login screen, desktops other than GNOME.

## Added 2026-12-23: more than one hub, service, demo

- `[agent] more_hubs` adds links next to the first one, each with its own key file. `Seat` (`crates/deskroost/src/agent.rs`)
  counts which hubs have viewers, so one hub cannot switch off events the other needs. A hub that ends or revokes this PC
  does not affect the others.
- `[hub] alerts_after` makes a hub the reserve for alerts. Its deliveries get the state `other` while the first hub answers
  `/api/session`. After 45 s without an answer it sends what was held since the last one. A rare double is accepted, a lost
  alert is not.
- `packaging/deskroost.service` uses `KillMode=process`: tmux started from DeskRoost and the sleep lock (60 s of grace) outlive it.
- `demo/` runs two pretend PCs with bubblewrap for pictures and trying out.
