# Shortcuts

`Ctrl+Shift+/` shows them in the app. Some need the installed app window, because a browser tab keeps
`Ctrl+Shift+T`, `Ctrl+Shift+W` and a few others for itself.

## Everywhere

| Keys | Action |
| --- | --- |
| `Ctrl+;` | Leaves the terminal or text field, so browser keys such as `Ctrl+L` work, and puts a letter on everything that can be pressed (tabs and chats have their number). Type it to go there, or go on with the arrows. Again: back to typing |
| Arrows | To the nearest control on that side, on every screen. `Enter` presses it. In a terminal and in text they work as usual |
| `Ctrl+Shift+P` | Search tabs and commands |
| `Ctrl+Shift+G` | Go to a screen |
| `Ctrl+Shift+←`, `Ctrl+Shift+→` | Other PC |
| `Ctrl+Shift+B` | Collapse the sidebar |

## Terminal

| Keys | Action |
| --- | --- |
| `Ctrl+1` … `Ctrl+9` | Tab by number. On the Chats screen: chat by number |
| `Ctrl+;` then `1` … `9` | On the Chats screen: chat by number, also where the browser keeps `Ctrl+1` for itself |
| `Ctrl+;` then `W`, or `Ctrl+Shift+E` | Between a chat and its terminal |
| `↓` in an empty message box | To the agents and background tasks at the right. `↑` `↓` choose, `Enter` opens, `x` stops an agent, `Esc` goes back to the message box |
| `←` `→` on the edge of that bar | Makes it wider or narrower. A mouse can drag it, and a double click brings back the usual width |
| `Esc` in the message box | To the messages: arrows, `PageUp`, `PageDown`, `Home` and `End` scroll. Typing goes back to the box |
| `PageUp`, `PageDown`, `Shift+↑`, `Shift+↓` in the message box | Scroll the messages while writing |
| `Alt+N` | On the Chats screen: new chat: choose a recent folder, or type a path |
| `Ctrl+[`, `Ctrl+]` or `Shift+←`, `Shift+→` | Previous, next tab |
| `Ctrl+Shift+T`, `Ctrl+Shift+Q` | New tab of the same kind in the same folder, close tab |
| `Ctrl+;` then `N` | Choose what to open and in which folder: normal terminal, tmux window, new tmux session or Claude chat |
| `Ctrl+V`, `Ctrl+Alt+V` | Paste, or send the key `Ctrl+V` itself |
| `Ctrl+Shift+Enter`, `Ctrl+Shift+\` | Split side by side, split below |
| `Ctrl+Shift+W`, `Ctrl+Shift+Z` | Close split, zoom split |
| `Ctrl+O`, `Ctrl+Q` | Next, previous split |
| `Ctrl+F` | Find, history included |
| `Ctrl+Shift+=`, `-`, `0` | Text larger, smaller, normal |

More keys for the labels: **Settings → Keys that label everything**. If a key remapper such as Toshy changes keys in browsers, press them there as well: DeskRoost takes what arrives.

DeskRoost does not read key bindings from your tmux config. `Ctrl+A` goes to the program.

## tmux keys

In a tmux tab, press `Ctrl+A` or `Home`, then one key: `c` new tab, `z` zoom, `s` or `%` split side by side, `v` or `"`
split below, `x` close the split, `X` or `&` close the tab, `n` and `p` next and previous tab, `Tab` the tab before,
`1` to `9` tab by number, `h` `j` `k` `l` or arrows to the split on that side, `o` next split, `w` search, `?` help.
Pressing the prefix twice cancels it, and `a` after it sends a real `Ctrl+A` to the program. Change the prefix in **Settings → tmux prefix in terminals**.
`Home` is there because key remappers such as Toshy turn `Ctrl+A` into it in browsers.

## Remote desktop

Click the picture and all keys go to the other PC. `Ctrl+Shift+Esc` takes the keyboard back.
