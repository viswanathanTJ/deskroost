# DeskRoost design notes

Design for DeskRoost, a self-hosted app that replaces kitty + ssh + tmux for running several Claude Code chats on two Linux PCs over Tailscale. Web first, as an installed Chrome app window. Android and Linux clients come later and reuse the same screens.

`index.html` in this folder is a clickable prototype of the design. It is one file with no network requests and invented sample data. Nothing in it talks to a real PC.

## Naming

- **DeskRoost** is the product name. It is used wherever a person reads it: window title (`DeskRoost`, or `(3) DeskRoost` when three chats wait), top-left of the app, phone "More" sheet, Settings, notifications, bot messages ("Open DeskRoost"), the shortcut sheet.
- The `#` is drawn in the accent colour. There is no logo.
- **deskroost** stays for technical names only: the folder, file paths, the CLI, service names such as `deskroost-agent`, and the sample hub address `deskroost.tail-example.ts.net`. A shell or URL cannot hold `#` safely, so these keep the plain name.

## Principles

1. **One PC at a time.** The current PC scopes every screen: terminal, chats, resources, disk, remote desktop, alert rules. The other PC shows only as a row in the PC menu and as a waiting count on the PC button, and as a notification whose button switches PC and opens the chat. There is no all-PCs dashboard.
2. **The terminal owns the keyboard.** The app uses a short fixed list of shortcuts. Every other key goes to the terminal that has focus, including Ctrl+A (tmux prefix), Ctrl+W and Ctrl+K.
3. **Comfortable first.** Interface text is 15 px, secondary text 13 px, nothing smaller. Controls are 40 px tall on desktop and at least 44 px on a phone. Essential values come first and detail sits behind one click. The interface carries no text that explains the design.
4. **Calm surfaces.** Sections are separated by space and a slightly different surface tone, not by lines. One primary button per screen.
5. **Nothing destructive runs by itself.** Delete, clean up, stop a process and clear history always ask first and say what will happen.
6. **The phone is its own layout** with all functions, not a shrunken desktop.

## Layout

### Desktop

| Area | Content |
|---|---|
| Top bar, 52 px | "DeskRoost", readings (CPU, RAM, Disk, Net, Claude "5h" and "Week"), waiting button, keep-awake chip while it is on, alerts, theme switch, Commands, PC button |
| Left sidebar, 216 px | Terminal, Chats, Resources, Disk, Remote desktop, Claude usage, Alerts, Power. At the bottom: Settings, Collapse. No PC list |
| Main | The current screen |
| Status bar, 30 px | Current PC and address, chat count, last key sent, phone preview switch, prototype label |

- The sidebar shows icon and label. It collapses to 64 px icons with the Collapse button, and by itself below 1180 px wide. Settings has Auto, Labels, Icons.
- The PC button is the last item of the top bar, directly after Commands, built like an account button: round avatar with the PC's initial, an online dot on the avatar, the PC name (hidden below 1100 px), then the waiting count of the other PCs beside the name, never over it. That count is the one sign of the other PC while the menu is closed. An amber ring on the avatar means the PC is kept awake.
- The PC menu lists every PC with name, kind and OS, online with response time or offline with last seen, chat count and waiting count, a tick on the current one and its Go-to number. PCs that are off stay in the list, greyed, with a hollow dot. If the current PC drops it reads "reconnecting". Below the list: a keep-awake switch for the current PC, "Add a PC" and "Manage PCs". Up, Down, Home and End move, Enter picks, Esc closes and puts focus back on the PC button.
- Manage PCs is the PCs section of Settings: Rename and Remove (asks first; the hub PC cannot be removed) per PC, and a new PC that asked to join with its 6-digit code. It joins only after Approve, and the confirmation repeats the code to compare with the new PC's screen.
- Top bar readings are label and value pairs in one 14 px size on a shared baseline, with tabular digits. Each value has a reserved width with the spare room after the pair, so changing values never move anything. The Claude reading is two pairs, "5h 62%" and "Week 71%". Amber from 75%, red from 90% (Claude limits: 80% and 95%), each with a `!` so colour is not the only signal. Any reading opens one popover with a row per reading, a sparkline or bar and one line of detail; a row opens the matching Resources page (or Claude usage).
- The top bar drops parts as the window narrows: shortcut hints first (1560 px), the "Commands" label (1480 px), the weekly figure (1400 px, still in the popover), the unit (1180 px), the PC name (1100 px), the word "waiting" (1000 px), the theme button (900 px). If the readings still do not fit, Net goes first, then whole readings from the right; they stay in the popover. The right-hand buttons are never pushed out.
- The disk reading is the fullest drive of the current PC that is larger than 5 GB.

### Phone

- Top: screen title (the PC name on the terminal), a four-bar readings button that opens the same readings as a bottom sheet, waiting button, Commands, then the PC button as a 44 px avatar with the other PC's waiting count on its corner. It opens the same PC menu as a bottom sheet: two taps to switch.
- Bottom navigation with five items: Terminal, Chats, Disk, Desktop, More. "More" holds Resources, Claude usage, Alerts, Power, Settings, Commands, Shortcuts.
- Terminal: swipe left or right for the next chat. Accessory key row with Esc, Tab, sticky Ctrl, Alt, Shift (tap arms once, second tap locks), arrows and common symbols.
- Lists replace tables. Menus and editors open as bottom sheets. Long-press on a file starts select mode.
- Safe-area insets are respected. No horizontal page scroll at 360 px. Landscape hides the bottom labels and keeps the key row.

## Screens

**Terminal.** Slanted tab bar with number, state mark and name. Splits side by side or below, zoom, focus ring on the active pane. Tab states: running (spinner), waiting for you (amber diamond), idle (ring).

**Chats.** Chats of the current PC: state, name with folder on a second line, model and account, RAM, context, tokens for 7 days, last activity. Filter by state, search, New chat. Recently ended chats can be resumed. A single row says the other PC is not shown and offers the switch.

**Resources.** A list on the left, one page on the right, in the manner of a desktop system monitor.
- List: Apps, Processes, Processor, Memory, GPU, one entry per drive, one per network connection (Wi-Fi, Ethernet, Tailscale). Each hardware entry has a small live graph in its own colour (processor blue, memory purple, GPU red, drives amber, network cyan) and the current value. An entry appears only if the PC has it; a missing reading says "not available".
- The main sidebar collapses to icons on this screen, so there is one labelled list, not two. The other option, tabs across the top of the content, would have had no room for the mini graphs.
- Apps: one row per app with processor, memory, network and drive use. Sortable and searchable. Each Claude chat is its own entry, with the processes it started. Selecting a row shows Open chat (for chats), Details and End app.
- Processes: the same table per process, with multi-select. Actions: Pause or Continue, End, Force stop, Details (command, user, running time, started by, folder). End and Force stop always ask and list what will be ended. Protected processes cannot be ended and say why.
- Hardware pages: a "Usage" group with large graphs and the value under each, then "Properties" as label and value rows. Processor has Total or Each thread. Memory has RAM and swap. A drive has activity, space used and "Open in Disk". A connection has receiving and sending, totals and address.
- Stored history is on the same pages: a range picker (Live, 1 h, 24 h, 7 d, 30 d) above the graphs. Offline time is a hatched gap and alerts are markers. Clicking a moment lists what was using it then. There is no separate history screen.
- "Set alert" on each page opens the matching rule.
- Phone: the list with mini graphs is the first screen; tapping opens the page; back returns. Row actions appear in a bar at the bottom.

**Disk.** Files and disk analysis are one screen, with the drive list and places on the left.
- *Browse*: breadcrumb, sortable list with size and modified time, multi-select, search. Upload is the primary action. New folder, hidden files, select all and "open terminal here" are in the More menu. A selection bar offers Download, Copy to, Move to, Rename, Delete. HTML files preview on the right with a private link that opens only on the user's own devices.
- *Analyze*: treemap plus size-sorted list of the same folder. Click selects, a second click goes deeper, the breadcrumb goes back. Shows when sizes were last scanned, with Rescan and progress.
- *Clean up*: pick categories, run a dry run that lists exactly what would be removed, then confirm. Nothing is automatic.
- Folder and selection carry over between Browse and Analyze.
- Delete always asks and shows the size. It moves to the trash unless "delete permanently" is ticked.
- A slow drive is labelled, shows placeholder rows while a folder loads, and scans slowly with a cancel button.

**Remote desktop.** Lists the screens of the current PC only. The remote picture always belongs to the current PC; switching PC returns to that PC's picker or session. Toolbar: view only, quality, fit, special keys (Ctrl+Alt+Del, Alt+Tab, Super), clipboard, full screen. Phone: pinch zoom, drag to pan, two-finger tap for right-click, key row. While the remote picture has focus all keys go to the remote PC.

**Claude usage.** Two tabs.
- *Limits*: per account, a 5-hour and a weekly meter with percent, reset countdown and "updated … ago". A mark on the bar shows how much of the window has passed. Pace in plain words ("Using 1.4x the sustainable pace"). Forecast chart with the used line, a projected line, a likely range and the 100% line, plus one sentence with the result. It is labelled an estimate. Below: which running chats drain the limit now.
- *Tokens*: tokens over time by model (24 h, 7 d, 30 d), hour-by-weekday heatmap, top chats and projects with a jump to the chat. Can be narrowed to the current PC. "Estimated API price" is off by default and labelled as not the bill.
- Limits belong to the account, so this screen counts both PCs together and says so.

**Alerts.** Four tabs: Rules, Channels, History, Bot and privacy. Rules list on the left, editor on the right (bottom sheet on a phone). The editor shows threshold, duration and channels; repeat time and "back to normal" are under "More options". Channels has "Add channel", a guided setup (see Alerts below).

**Power.** For the current PC: Now, Schedules, Turning on again, bot setting, History (see Power below).

**Settings.** PCs (rename, remove, approve a new PC by its code, add), Keymap (every app shortcut can be changed), Appearance, Notifications, History.

## Sizes and density

| Token | Comfortable | Compact | Phone |
|---|---|---|---|
| Interface text `--fs` | 15 px | 15 px | 15 px |
| Secondary text `--fs2` | 13 px | 13 px | 13 px |
| Terminal text `--term-fs` | 16 px | 16 px | 15 px |
| Control height `--hit` | 40 px | 32 px | 44 px |
| Row height `--row` | 44 px | 34 px | 52 px |
| Screen padding `--pad` | 20 px | 14 px | 16 px |
| Corner radius | 8 px, 12 px for panels | same | same |

- Spacing moves in 8 px steps (4 px inside small controls).
- Line height 1.5 for text, 1.4 in terminals.
- Interface font: the system sans-serif. Monospace only for terminals, paths, code and aligned numbers.
- Settings has Density (Comfortable, Compact) and two sliders: interface size 13 to 19 px, terminal size 12 to 24 px. Both apply while dragging. Secondary text never goes under 13 px.

## Themes

All colours come from semantic tokens. Charts, the treemap, terminal colours and state marks use the same tokens, so every theme covers them.

| Token | Use |
|---|---|
| `--bg`, `--bar` | Main surface; bars and sidebar |
| `--s1`, `--s2`, `--s3` | Raised surface, hover or selected, tracks |
| `--bd`, `--bd2` | Quiet separators |
| `--ctl` | Border of inputs, buttons and switches (3:1 against surfaces) |
| `--fg`, `--fg2`, `--mut` | Text, secondary text, hints (all 4.5:1) |
| `--blue` | Accent, focus, links, primary button |
| `--amber`, `--red`, `--green` | Waiting or warning, error or critical, ok |
| `--purple`, `--cyan` | Claude and limits; live graphs |
| `--on` | Text on an accent fill |

| Theme | Kind | Note |
|---|---|---|
| Tokyo Night | dark | Default |
| Tokyo Day | light | Clean light, cool grey surfaces |
| Graphite | dark | Neutral, no colour cast |
| Ember | dark | Warm |
| Paper | light | Soft warm light |
| High contrast | dark | Black surfaces, white control borders |
| Follow system | | Uses a chosen light theme and a chosen dark theme |

- Settings › Appearance has a picker with a live preview tile per theme. The top bar has a quick switch, and the command palette has "Theme: …" entries.
- A change applies at once and is remembered on the device.
- Terminals follow the app theme. A separate terminal theme can be chosen; it applies to terminal panes only.
- Light themes use darker accent colours of their own, so diffs, waiting marks and chart lines keep their contrast.
- Two fixed-colour exceptions: the drawn picture of the remote PC's screen, and the white page inside the HTML preview. Both show someone else's content.

## Motion

- Two durations: 150 ms for hover, pressed and selection changes, 200 ms for screen and PC changes, sheets, popovers and dialogs. Only transform and opacity move, and a new change interrupts a running one.
- Hover, pressed and focus states on every control. Focus ring is 2 px in the cyan token.
- Terminal output and typing are never animated.
- Placeholder rows show while something loads.
- With "reduce motion" set, all transitions are off.

## Shortcuts

App shortcuts, active everywhere:

| Keys | Action |
|---|---|
| Ctrl+1 … Ctrl+9 | Chat N on the current PC |
| Ctrl+[, Ctrl+] or Shift+←, Shift+→ | Previous, next chat |
| Ctrl+Shift+←, Ctrl+Shift+→ | Switch PC |
| Ctrl+Shift+T | New tab |
| Ctrl+Shift+Enter | Split side by side |
| Ctrl+Shift+\ | Split below |
| Ctrl+Shift+W | Close the split |
| Ctrl+Shift+Q | Close the tab |
| Ctrl+Shift+Z | Zoom the pane |
| Ctrl+O, Ctrl+Q | Next, previous pane |
| Ctrl+Shift+P | Command palette |
| Ctrl+F | Find in the terminal with its history; the browser's own find on other screens |
| Ctrl+; | Labels on everything that can be pressed, from anywhere; pressed twice it leaves the terminal or text field |
| Ctrl+A, then a key | The user's tmux keys (`web/src/prefix.ts`): c new tab, z zoom, s/v split, x close, n/p tab |
| Ctrl+Shift+Esc | Takes the keyboard back from the remote desktop |
| Ctrl+Shift+= / - / 0 | Terminal text larger, smaller, normal; per PC when it has its own text |
| Ctrl+Shift+G | Go to |
| Ctrl+Shift+B | Collapse or expand the sidebar |
| Alt+J | Next waiting chat on the current PC |
| Ctrl+Shift+/ | Shortcut sheet |

Go to (Ctrl+Shift+G) shows a letter on each sidebar item and waits for one key:

| Key | Opens |
|---|---|
| T, C, R, D, M, U, A, P, S | Terminal, Chats, Resources, Disk, Remote desktop, Claude usage, Alerts, Power, Settings |
| 1 … 9 | PC number N. The Go to hint lists the numbers with the PC names, and the PC menu shows the same number on each row |
| R, then 1 … 9 | An item of the Resources list |
| Esc | Cancel; focus returns to where it was |

The letters are live only while Go to is open, and every key pressed then is swallowed, so nothing reaches the terminal. With focus in the sidebar, Up, Down, Home and End move and Enter opens. Hovering a sidebar item shows its keys.

Keys the app must not use, because the desktop takes them on the user's PCs: Ctrl+Shift+Space (GNOME overview), Alt+number (GNOME dock), Ctrl+Shift+1 … 4 (GNOME workspaces).

Keys that work only while one view has focus:

| View | Keys |
|---|---|
| A graph in Resources | ← → move the time marker, Enter show what was using it then, Esc back to now |
| Disk file list | ↑ ↓ move, Shift+↑ ↓ extend, Space select, Enter open, Backspace parent, F2 rename, Delete (asks first), Ctrl+A select all |

When a terminal has focus, none of the view keys do anything; they are typed into the terminal.

## Decisions

| Decision | Reason |
|---|---|
| PC button at the end of the top bar, like an account button | The user asked for it there. One PC at a time makes the PC closer to an identity than to a screen; the sidebar then holds only screens and reads the same when collapsed |
| Each PC keeps its own last chat, screen and splits | Switching back continues where the user left off |
| Alt+J stays on the current PC | Jumping to another PC without asking would move the user off the PC they are working on; the notification makes that jump a choice |
| Readings in the top bar, removed from the status bar | One place for live values |
| One popover for all readings | The bar stays short; detail is one click away |
| Files merged into Disk | "What is in this folder" and "what takes the space" are the same question |
| Trash by default | A wrong delete can be undone |
| Usage split into Limits and Tokens | The first answers "can I keep working", the second "where did it go"; together they were too much for one screen |
| No single-model weekly meter | The documented data has no such value |
| Token kinds are never added up | Cache reads are about 100 times larger than output and would hide everything else |
| Advanced alert fields folded away | Threshold and duration are what people change |
| Sans-serif interface, monospace for terminals and numbers | Easier to read at normal sizes; aligned figures stay aligned |
| Resources as list plus page, not one dense screen | The user wants to manage apps and processes easily; a calm page per item reads better than everything at once |
| History on the hardware pages | The graph the user is looking at is where they expect its past |
| Go to with one more key, not a key per screen | Nine more global shortcuts would collide with the desktop and the terminal; one chord leaves the letters free |
| Scheduled power off waits for Claude chats by default | Work is never lost silently |
| Power actions cannot be started from the bot | A stolen chat account must not be able to turn PCs off |

## Alerts

### Rule fields

Each rule has: on/off, threshold, "it must last" duration, repeat time (cooldown), "back to normal" message on/off, channels. Rules are per PC, with "Apply to both PCs" on by default. Claude limit rules are per account.

### Suggested defaults

| Rule | Default | Reason |
|---|---|---|
| RAM is nearly full | above 90% for 5 min, repeat 30 min | Short peaks during builds are normal; five minutes at 90% means swap is next |
| One process uses a lot of RAM | above 8 GB for 10 min, repeat 30 min | Larger than any one chat should be; points at a runaway test, a VM or a leak. Ten minutes skips short builds |
| CPU is busy | off (90% for 10 min) | All cores busy is normal during builds and training |
| A drive is nearly full | above 90%, repeat 6 h | Below 10% free, builds and containers start to fail; a full disk stays full, so repeat rarely |
| Swap is filling up | above 50% for 5 min | The PC is already slow and Linux may stop a process next |
| CPU is hot | above 85 °C for 2 min, repeat 15 min | Under the point where most CPUs slow down, high enough to suggest a fan or dust problem |
| Upload is unusually high | off (50 Mbit/s for 10 min) | Uploads vary a lot; useful to catch a runaway sync |
| PC is offline | 2 min, repeat 10 min | Longer than a Wi-Fi change, short enough to matter while chats run |
| Scheduled power off is about to run | on, at the warning time of the schedule | The default warning of 10 min is enough to save work or postpone |
| PC turned off or on unexpectedly | on | Usually power loss or a crash; a PC that turns on by itself is worth knowing |
| A Claude chat waits | 10 min, repeat 15 min | At the desk the in-app alert is seen at once; after ten minutes the user is away |
| 5-hour limit nearly used | 80% | Leaves about an hour to finish or switch account |
| Weekly limit nearly used | 80%, again at 95% | First is a planning signal; second means do not start big tasks |
| Forecast: runs out before reset | 6 h early | Smaller gaps usually close with a break |
| Limit was reset | on | Sent only after a limit was hit |

### Channels

Telegram, Discord, ntfy, email, webhook, this browser or phone. "Add channel" first asks for the service, then shows numbered steps with one action each; finished steps are ticked.

| Service | Steps |
|---|---|
| Telegram | Send /newbot to @BotFather. Paste the token (a wrong token is refused with a plain message). Press Start in the new bot: DeskRoost waits for that message and shows the chat it found for confirmation, so nobody looks up a chat ID ("no message received yet" until then). Send test. |
| Discord | Choice of Webhook (quickest, alerts only: Server settings › Integrations › Webhooks › New webhook › Copy URL) or Bot (also commands, more steps). |
| ntfy | Server and a hard-to-guess topic (with "make a random topic"), a QR code for the phone app, test. |
| Email | Server, port, user, app password; address; test. |
| Webhook | URL, a sample of the JSON that is sent, optional signing secret, test. |
| Browser or phone | Allow notifications, test. |

A connected channel shows: which alerts go to it, whether it follows quiet hours, Mute (1 h, 8 h, until tomorrow), Edit setup, Replace token, Send test, Remove. Tokens are masked after saving and never shown again. A rule whose channels are all missing or broken says "no working channel" and offers "Add a channel".

### Privacy

Messages pass through outside services. By default they carry only numbers and process names, never chat text, commands or file paths. "Hide process names too" replaces names with "process 1". The Alerts screen shows the exact Telegram and Discord message for each kind.

### Bot

- Commands `/status`, `/top`, `/disk`, `/usage`. All read-only. The bot answers only the user's own chat ID.
- "Stop" in bot messages is off by default. When on, it needs a second confirm button in the chat, and the setting carries a plain warning.

### Quiet hours

Alerts are held and arrive as one summary afterwards. PC offline and a drive above 95% still come through.

## Power

For the current PC. Every row on this screen uses one pattern: title and one short help line on the left, one control in a shared right-aligned column, and a toggle always last, so all toggles line up. Alerts rules and Settings follow the same pattern. A control that cannot work yet is not drawn disabled; the row shows the one button that moves it forward ("Set up", "Test wake").

- **Keep awake** (first section; the same idea as `caffeinate`). Choices: 30 min, 1 h, 2 h, until a time, until all Claude chats finish, until I turn it off. Picking a choice starts it.

| Option | Default | Note |
|---|---|---|
| Keep awake while a Claude chat is running | Off | Automatic: starts and stops by itself |
| Also keep the screen on | Off | Without it the screen may still dim and lock |
| Keep awake with the lid closed | Off | Laptops only. Says that the PC gets hot in a bag and the battery drains faster |
| On battery, stop below 20% | On | Laptops only |

  - While it is on: the row has an amber edge and the time left, the top bar shows a chip with the time left, the PC avatar has an amber ring, and the PC menu shows the time left next to a switch. The command palette has every choice and "turn off".
  - It blocks sleep only. A scheduled power off still runs, unless its own "wait while a Claude chat runs" rule holds it. The screen says this in one line.
  - If something else already keeps the PC awake (a media player, a download), the screen names it. DeskRoost does not stop it.
- **Now:** Power off, Restart, Suspend, Lock. Each asks first and lists what will be interrupted: running Claude chats by name, an open remote desktop session, a file copy or drive scan in progress. On a phone the confirm button must be held for one second.
- **Schedules:** each row shows the action and time, the next run, and short tags for its conditions ("waits for chats", "skips while in use", "warns 10 min before"). Clicking the row opens Edit. Run now and Delete are in the row menu. The toggle is last.

| Schedule field | Choices | Default |
|---|---|---|
| Action | Power off, Restart, Suspend | Power off |
| When | Once at a date and time; every day; chosen weekdays; after N minutes; when all Claude chats have finished | Every day |
| Wake again | Stay off; wake at a set time. Offered only when wake at a set time has been tested on this PC | Stay off |
| A Claude chat is running | Wait, Skip this run, Run anyway | Wait |
| Someone is using the PC | Wait, Skip this run, Run anyway | Wait |
| The processor is busy | Wait, Skip this run, Run anyway | Run anyway |
| Wait at most | Minutes, then the run is skipped | 120 |
| Warn before it runs | Minutes | 10 |
| Also warn in | Connected alert channels | This browser or phone |

- **Before it runs:** a countdown bar on every screen, and a message in the chosen channels, with Postpone 30 min and Cancel.
- **From the bot:** Postpone and Cancel in bot messages are off by default. A power action can never be started from the bot.
- **Hub warning:** if the PC runs the DeskRoost hub, the screen and every confirmation say that DeskRoost goes offline for every PC and cannot turn it back on.
- **History:** each power action with who or what started it; skipped runs with the reason; wake tests; unexpected off and on.

### Turning on again

Two ways, and the screen says honestly what each needs.

**Wake at a set time** uses the PC's hardware clock (the real-time clock alarm; on Linux `rtcwake`). The PC sets the alarm before it sleeps, so nothing else has to be on. It works from sleep on nearly every PC. From fully off it depends on the firmware, so DeskRoost does not trust it until it has been tested:

| Status | Meaning | Control shown |
|---|---|---|
| Not set up | DeskRoost has not looked for a wake clock yet | Set up |
| Not tested | A wake clock exists | Test wake: the PC sleeps now and wakes after 2 minutes |
| Works from sleep | The sleep test passed | Time field (only while on), toggle, menu with "Test wake from off" |
| Works from sleep and off | Both tests passed | The same |

**Wake from another device** (Wake-on-LAN) sends a wake signal on the home network. It normally needs a network cable on the PC to wake, and a second PC that is on in the same home network to send the signal. Tailscale alone cannot wake a PC: a PC that is off is not on the tailnet. The row names the PC that would send the signal, and when it is not possible it says why in one line ("Cable not connected: lark is on Wi-Fi."). A PC that is off shows a Wake button here only when another PC can send the signal.

A schedule can pair both: "Suspend every day at 23:30, wake at 07:30". Pairing with Power off is offered only after the from-off test passed.

## Per-process network

Linux gives exact traffic totals per network connection, but per-process traffic only for the user's own processes unless the agent gets an extra permission. The Network column shows "not available" for the rest. It is never estimated.

## Claude usage data

- Source: the status-line JSON of Claude Code, fields `rate_limits.five_hour` and `rate_limits.seven_day`, each with `used_percentage` and `resets_at`. Present for Pro, Max and Ultra accounts only.
- A reading arrives only while a chat is active, so each meter shows when it was last updated.
- Each window can be missing by itself.

| State | Shown |
|---|---|
| Value present | Percent, reset countdown, pace, forecast |
| Window missing | "not available" |
| Reset passed, no new reply yet | "reset, waiting for the next reply" (not 0%) |
| Too little of the window used | "not enough data yet" instead of a forecast |

- Pace: sustainable pace is (100 − used) ÷ time left. The multiple is the recent rate ÷ sustainable pace. Time to the limit is (100 − used) ÷ recent rate. The likely range uses the slowest and fastest recent rates.
- Token counts come from the chat files. Input, output, cache write and cache read are four separate numbers.
- Claude Code deletes chat files after 30 days by default, so DeskRoost keeps its own hourly token totals (counts by model, account, project and chat; never chat text).

## History retention

| Samples | Kept for (default) |
|---|---|
| Every 2 s | 1 hour |
| 1-minute averages | 7 days |
| 15-minute averages | 90 days |
| Top processes, once a minute | 7 days |
| Hourly token totals | Until cleared |

Each PC stores its own stats (about 13 MB per PC with the defaults), so history has data from hours when no browser was open. Settings shows the space used and can clear it.

## What the prototype fakes

- All data: PCs, chats, processes, files, charts, limits, alerts. The clock is fixed at 23 Dec 2026 14:07.
- Terminals echo typed text and a few canned replies.
- The remote desktop is a drawing that reacts to clicks and keys.
- Upload, download, delete, clean up, channel setup and tests, ending processes and power actions change only the sample data. A "powered off" PC is shown as offline.
- Hardware names, addresses and properties are invented. The GPU graph is derived from the processor sample.
- Both sample PCs are on. To see an offline PC in the PC menu, use "Prototype · sample data" in the status bar.
- Live values move by a random walk every 2 s.
- Keep awake only counts down; nothing is held awake. The wake test shows the PC offline for 5 s and then marks it as passed; it always passes. "Check again" and "Test" for wake from another device only show a message.
- Rename and Remove of a PC ask and then change nothing. Approving the waiting PC marks it approved; it never connects, so it never joins the PC menu.

## Open questions

1. Go to gives each PC a number. Is that enough with three or more PCs, or is a direct key per PC wanted?
2. Should the weekly limit reading stay in the top bar, or only the 5-hour one?
3. Per-process network: give the agent the extra permission by default, or keep "partial"?
4. Stop from the bot: keep it as an option, or leave it out of the first release?
5. Remote desktop: built-in viewer first, or the "Open RustDesk instead" hand-off first?
6. Which themes ship first if six is too many to maintain?
7. Power: should "someone is using the PC" mean keyboard or mouse input in the last few minutes, or an unlocked session?
8. Wake from another device needs a second PC that is on in the same home network. With two PCs that is always the other one. Is a small always-on device (router, single-board PC) wanted later so both PCs can be off?
9. Android and Linux clients: same web screens in a shell, or native terminal and remote views?
