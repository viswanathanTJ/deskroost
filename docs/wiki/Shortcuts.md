# Shortcuts

`Ctrl+Shift+/` shows them in the app. Some need the installed app window, because a browser tab keeps
`Ctrl+Shift+T`, `Ctrl+Shift+W` and a few others for itself.

## Everywhere

| Keys | Action |
| --- | --- |
| `Ctrl+;` | Puts a label on everything that can be pressed. Type it to press it. Controls with a key of their own show that key, and those keys work also when the control is not in view, see [below](#one-key-for-everything). It also leaves the terminal or text field, so browser keys such as `Ctrl+L` work. Again, or `Esc`: back to typing |
| `Ctrl+0` | Search tabs, terminals and chats together, by name, number, folder or state. The last used comes first, so `Ctrl+0`, `Enter` goes back to the tab before. `Ctrl+Enter` opens a chat as terminal, or the other way |
| Arrows | To the nearest control on that side, on every screen. `Enter` presses it. In a terminal and in text they work as usual |
| `Ctrl+Shift+P` | Search tabs and commands |
| `Ctrl+Shift+G` | Go to a screen |
| `Ctrl+Shift+←`, `Ctrl+Shift+→` | Other PC |
| `Ctrl+Shift+B` | Collapse the sidebar |

## Terminal

| Keys | Action |
| --- | --- |
| `Ctrl+1` … `Ctrl+9` | Tab by number. On the Chats screen: the chat in that tab |
| `Ctrl+;` then `1` … `9` | On the Chats screen: the chat in that tab, also where the browser keeps `Ctrl+1` for itself |
| `Ctrl+;` then `W`, or `Ctrl+Shift+E` | Between a chat and its terminal |
| `↓` in an empty message box | To the agents and background tasks in the side bar. `↑` `↓` choose, `Enter` opens, `x` stops an agent, `Esc` goes back to the message box |
| `←` `→` on the edge of that bar | Makes it wider or narrower. A mouse can drag it, and a double click brings back the usual width |
| `↑` in an empty message box | Takes back what still waits for Claude. Else what you wrote before, and `↓` goes back |
| `←` in an empty message box | To another chat of this folder: `↑` `↓` choose, `Enter` or `→` opens, `←` shows all folders, `Esc` goes back |
| `Esc` in the message box | To the messages: arrows, `PageUp`, `PageDown`, `Home` and `End` scroll. Typing goes back to the box |
| `Esc` twice in the message box while Claude works | Stops Claude. The first one only asks, for 3 seconds |
| `Shift+Tab` twice in the message box | The next mode, such as **Plan**. Each further one goes on to the next, until you pause for 3 seconds |
| `PageUp`, `PageDown`, `Shift+↑`, `Shift+↓` in the message box | Scroll the messages while writing |
| `Alt+N` | On the Chats screen: new chat: choose a recent folder, type a path, or find an earlier chat by its name |
| `Alt+V` | On the Chats screen: speak into the message box, and stop listening. `Esc` takes the words back |
| `Ctrl+[`, `Ctrl+]` or `Shift+←`, `Shift+→` | Previous, next tab |
| `Ctrl+Shift+T`, `Ctrl+Shift+Q` | New tab of the same kind in the same folder, close tab |
| `Ctrl+;` then `N` | Choose what to open and in which folder: normal terminal, tmux window, new tmux session or Claude chat |
| `Ctrl+V`, `Ctrl+Alt+V` | Paste, or send the key `Ctrl+V` itself |
| `Ctrl+Shift+Enter`, `Ctrl+Shift+\` | Split side by side, split below |
| `Ctrl+Shift+W`, `Ctrl+Shift+Z` | Close split, zoom split |
| `Ctrl+O`, `Ctrl+Q` | Next, previous split |
| `Ctrl+F` | Find, history included |
| `Ctrl+Shift+=`, `-`, `0` | Text larger, smaller, normal |

**Copying in a terminal on a phone:** hold a word until it is marked, then slide on or drag its two ends, and press **Copy**. **Line** takes
the whole line and **Screen** all that is in view. The button with two sheets beside the keyboard button marks the screen at once. New
output waits until you are done, and a tap elsewhere lets go.

Other keys than `Ctrl+;`: **Settings → Prefix for all shortcuts**. If a key remapper such as Toshy changes keys in browsers, press them there as well: DeskRoost takes what arrives.

DeskRoost does not read key bindings from your tmux config. `Ctrl+A` goes to the program.

## One key for everything

`Ctrl+;` shows these keys on what they press. They are always the same, on every screen and in every terminal:

| Key | Action |
| --- | --- |
| `C` `T` `R` `D` `M` `U` `A` `P` | Chats, Terminal, Resources, Disk, Desktop, Claude usage, Alerts, Power |
| `1` … `9`, `0` | Tab by number, search tabs. On the Chats screen: the chat in that tab |
| `W`, `N`, `+` | Between a chat and its terminal, choose what to open, a chat or terminal in any folder |
| `!`, `:` | Next chat that waits for you, commands |

On the Chats screen also: `F` files, `⇧F` finds a file, `G` changes in git, `E` running agents, `L` list of chats, `B` side bar, `H` terminal below, `S` a new one,
`V` file beside the chat, `X` closes that file, `Z` makes it larger, `@` mentions it to Claude, `I` message box, `Q` stops Claude.
With the keyboard in the terminal below, `X` and `Z` are for that one, and so are the keys for splits, such as `Ctrl+O` and `Ctrl+Shift+W`.

Everything else gets a letter that is free, or two.

These need no button on the screen. `⇧` is `Shift`:

| Key | Action |
| --- | --- |
| `Space`, `?` | List of the keys for this screen, all shortcuts |
| `⇧N` `⇧P`, `Tab` | Next, previous tab or chat, the tab before |
| `<`, `>` | Move this tab to the left, to the right, in tmux too. The mouse can drag it |
| `⇧Q`, `⇧G` | Close the tab or end the chat, another screen or PC |
| Arrows | To the nearest button on that side. In a terminal the split, in a chat the part on that side |
| `/` | Find in the terminal or in the messages |
| In a terminal | `⇧S` splits side by side, `⇧V` below, `⇧O` next split, `⇧Z` zooms, `⇧X` closes the split, `⇧D` leaves the terminal |
| In a chat | `⇧O` next terminal below, `⇧B` side bar to the other side, `,` `.` previous and next file, `⇧V` changes or the whole file, `⇧A` what Claude may do by itself, `⇧M` model and effort, `⇧T` speak |

In an open dialog `Ctrl+;` puts the labels on it at once.

## tmux keys

In a tmux tab, press `Ctrl+A` or `Home`, then one key: `c` new tab, `z` zoom, `s` or `%` split side by side, `v` or `"`
split below, `x` close the split, `X` or `&` close the tab, `n` and `p` next and previous tab, `Tab` the tab before,
`1` to `9` tab by number, `h` `j` `k` `l` or arrows to the split on that side, `o` next split, `w` or `0` search tabs, `?` help.
Pressing the prefix twice cancels it, and `a` after it sends a real `Ctrl+A` to the program. Change the prefix in **Settings → tmux prefix in terminals**.
`Home` is there because key remappers such as Toshy turn `Ctrl+A` into it in browsers.

## Remote desktop

Click the picture and all keys go to the other PC. `Ctrl+Shift+Esc` takes the keyboard back.
