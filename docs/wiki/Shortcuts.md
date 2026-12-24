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
| `Ctrl+;` then `e`, or `Ctrl+Shift+E` | Between a chat and its terminal |
| `↓` in an empty message box | To the agents and background tasks in the side bar. `↑` `↓` choose, `Enter` opens, `x` stops an agent, `Esc` goes back to the message box |
| `←` `→` on the edge of that bar | Makes it wider or narrower. A mouse can drag it, and a double click brings back the usual width |
| `Esc` in the message box | To the messages: arrows, `PageUp`, `PageDown`, `Home` and `End` scroll. Typing goes back to the box |
| `PageUp`, `PageDown`, `Shift+↑`, `Shift+↓` in the message box | Scroll the messages while writing |
| `Alt+N` | On the Chats screen: new chat: choose a recent folder, or type a path |
| `Ctrl+[`, `Ctrl+]` or `Shift+←`, `Shift+→` | Previous, next tab |
| `Ctrl+Shift+T`, `Ctrl+Shift+Q` | New tab of the same kind in the same folder, close tab |
| `Ctrl+;` then `C` | Choose what to open and in which folder: normal terminal, tmux window, new tmux session or Claude chat |
| `Ctrl+V`, `Ctrl+Alt+V` | Paste, or send the key `Ctrl+V` itself |
| `Ctrl+Shift+Enter`, `Ctrl+Shift+\` | Split side by side, split below |
| `Ctrl+Shift+W`, `Ctrl+Shift+Z` | Close split, zoom split |
| `Ctrl+O`, `Ctrl+Q` | Next, previous split |
| `Ctrl+F` | Find, history included |
| `Ctrl+Shift+=`, `-`, `0` | Text larger, smaller, normal |

Other keys than `Ctrl+;`: **Settings → Prefix for all shortcuts**. If a key remapper such as Toshy changes keys in browsers, press them there as well: DeskRoost takes what arrives.

DeskRoost does not read key bindings from your tmux config. `Ctrl+A` goes to the program.

## One key for everything

After `Ctrl+;`, on every screen and in every terminal:

| Key | Action |
| --- | --- |
| `0`, `1` … `9` | Search tabs, tab by number. On the Chats screen: the chat in that tab |
| `n` `p`, `Tab` | Next, previous tab or chat, the tab before |
| `c`, `C`, `X` | New tab or chat, choose what to open, close the tab or end the chat |
| `e`, `u` | Between a chat and its terminal, next chat that waits for you |
| `G`, `:`, `?` | Another screen or PC, commands, all shortcuts |
| `Space` | List of all these keys |
| Two letters | Whatever has that label |
| Arrows | To the nearest button on that side. In a terminal: to the split on that side |

In a terminal: `s` splits side by side, `v` below, `o` next split, `z` zooms, `x` closes the split, `d` leaves the terminal, `/` finds.
In a chat, for what is around it: `f` files, `g` changes in git, `r` running agents, `a` all chats, `b` opens and closes the side bar, `B` moves it to the other side,
`t` terminal below, `s` a new one, `o` the next one, `m` message box, `/` find in the messages, arrows the part on that side.
For the open file: `d` shows or hides it, `,` `.` previous and next, `v` changes or the whole file, `i` mentions it to Claude, `z` larger, `x` closes it.
With the keyboard in the terminal below, `z` and `x` are for that one, and so are the keys for splits, such as `Ctrl+O` and `Ctrl+Shift+W`.
For Claude: `P` what Claude may do by itself, `M` model and effort, `q` stops Claude.

In an open dialog `Ctrl+;` puts the labels on it at once.

## tmux keys

In a tmux tab, press `Ctrl+A` or `Home`, then one key: `c` new tab, `z` zoom, `s` or `%` split side by side, `v` or `"`
split below, `x` close the split, `X` or `&` close the tab, `n` and `p` next and previous tab, `Tab` the tab before,
`1` to `9` tab by number, `h` `j` `k` `l` or arrows to the split on that side, `o` next split, `w` or `0` search tabs, `?` help.
Pressing the prefix twice cancels it, and `a` after it sends a real `Ctrl+A` to the program. Change the prefix in **Settings → tmux prefix in terminals**.
`Home` is there because key remappers such as Toshy turn `Ctrl+A` into it in browsers.

## Remote desktop

Click the picture and all keys go to the other PC. `Ctrl+Shift+Esc` takes the keyboard back.
