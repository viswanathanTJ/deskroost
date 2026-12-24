# Claude Code chats and usage limits

![Chats](../images/chats.png)

DeskRoost finds every Claude Code chat in tmux by itself. Start chats as you always do. **Chats** lists them
and shows whether each one runs, waits for you or is idle, and for how long. Click one to read it and write to it. It is the
chat that runs in tmux, so the terminal always shows the same one.

The list keeps the order of the tmux tabs, so `Ctrl+1` … `Ctrl+9` always open the same chats. 

**+** starts a chat in a folder you used before, or in any other: type a path such as `~/code/`. It gets its own tmux tab. After the folder, choose **New chat** or one of its earlier chats to go on with it. **Options** are added to the `claude` command, such as `--model opus`.

`↑` in an empty message box brings back what you wrote before.

Paste, drop or add a picture (PNG, JPEG, GIF, WebP) in the message box to send it along. It stays in `~/.cache/deskroost/pictures` for a week.
All keys: [Shortcuts](Shortcuts.md).

## Usage limits

![Limits](../images/usage.png)

Claude Code tells its limits only to its status line. Let DeskRoost read along, in `~/.claude/settings.json`:

```json
{
  "statusLine": { "type": "command", "command": "$HOME/.local/bin/deskroost statusline" }
}
```

If you already have a status line, put it behind `--`. It looks the same as before:

```json
{ "command": "$HOME/.local/bin/deskroost statusline -- your-old-command" }
```

The forecast is an estimate: it takes the average since the limit began. Token counts come from the chat files on each PC.
DeskRoost makes no requests to Anthropic and does not read your login.
