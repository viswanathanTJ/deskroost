# Chat workspace, Terminal and keys

Status: approved 24 Dec 2026, with `Ctrl+;` as the prefix. Mock: `docs/mocks/chat-workspace.html`.

## Intent

The Terminal tab shows chats and terminals in one place, and going between them jumps. Terminal becomes terminals only.
Chat becomes a workspace like VS Code: files, git changes, running agents and terminals open around the chat, without
leaving it. Everything can be done from the keyboard, with one key after the prefix.

**Failure, even if it works:** typing in a terminal gets slower, Claude's own split is squeezed so that its questions
can no longer be read, a draft is lost on switching, or a key that people use today does something else.

## Approaches

| Option | Trade-off |
| --- | --- |
| Keep both in the Terminal tab, with a smoother switch | Least work, but no room for files and changes |
| Chat and terminal always side by side | No switching, but too narrow on a laptop |
| **Two views of the same tabs, Chat with parts around it** | More to build. Tabs, their numbers and the switch stay in place. **Chosen.** |

## Views

- **Terminal:** tabs and splits as today. `asChat` and the Chat/Terminal choice inside the tab go away. A button at the
  right end shows the same tab in Chat.
- **Chat:** the same strip with only the tabs that have a chat; numbers do not change. The button at the same place goes back.
- Left bar: Files, Changes, Agents. It replaces the bar at the right (`Side.tsx`).
- Middle: the chat. A file or its changes open beside it, and cover it below 820 px.
- Below: the other splits of the same tmux tab, `claude` as the raw terminal, and new terminals.
- Phone: one part at a time, chosen in a row below the tabs.
- Each chat keeps its open parts, files and draft. Sizes are kept per browser.
- Existing chats without a pane, and the list of all chats, stay reachable from the Chats screen.

## Keys

- The prefix is `Ctrl+;` (the key chosen in Settings for labels). It works on every screen, in the message box and in all
  terminals. Labels on everything are now prefix, then `Space`.
- `Ctrl+A` and `Home` stay the tmux prefix in tmux tabs, as today. Everywhere else they are left alone.
- After 350 ms a list of all keys for this view appears. Fast typing never sees it. `Esc` or the prefix again cancels and goes back to typing.
  Browser keys such as `Ctrl+L` still work after it.
- `Ctrl+0` or prefix `0`: search tabs, chats and terminals together, last used first. `Ctrl+0`, `Enter` goes back to the
  tab before. `Ctrl+Enter` opens it in the other view.
- Letters mean the same as after the tmux prefix. `w` searches tabs, `:` opens commands.

| Key | Chat | Terminal |
| --- | --- | --- |
| `0` `w`, `1`-`9`, `n` `p`, `Tab` | Search, number, next and previous, the tab before | same |
| `u`, `c`, `X` | Next waiting chat, new chat, close tab | same, `c` new tab |
| `e` | Show as terminal | Show as chat |
| `f` `g` `r` | Files, git changes, running agents | |
| `t` `b` `m` | Terminal below, left bar, message box | |
| `d` | File beside the chat | Leave the terminal |
| `h` `j` `k` `l`, arrows | Part on that side | Split on that side |
| `z` `x` `o` | Larger, close part, next terminal | Zoom, close, next split |
| `s` `v` | New terminal, changes or whole file | Split side by side, below |
| `,` `.` `i` | Previous, next open file, mention it | |
| `M` `P` `q` | Model, what Claude may do, stop Claude | |
| `Space` | A label on everything | same |
| `/` `:` `G` `?` | Find, commands, screens, all shortcuts | same |

Costs: `Ctrl+0` no longer resets the browser's zoom, and labels need one key more (`Space`). `Ctrl+;` then a number still opens
that tab or chat, and `W` for chat and terminal becomes `e`.

## Server

- New and read-only: git state and the diff of one file, for the folder of a chat. Runs `git` with a time limit and an output
  limit, optional locks off, and without external diff or text conversion programs, so opening a folder never runs its code.
- States: not a git folder, no commits yet, no changes, too large to show, binary, git missing.
- No stage, commit or discard. Claude or a terminal does that.

## Risk to test first

A docked split needs a size that suits the panel, and tmux sizes the whole window. Measure what that does to Claude's split
before building the panel. New terminals from `+` are tmux windows of their own, marked as belonging to the chat.

## Order

1. Keys and tab search. 2. Terminal without chat, new Chat frame with today's parts. 3. Files beside the chat.
4. Git. 5. Terminal below. 6. Phone. Each can ship alone.
