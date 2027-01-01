# Claude Code chats and usage limits

![Chats](../images/chats.png)

## Around a chat

- **Files**: the folder of the chat. A file opens beside the messages. The field at the top finds files and folders by name (`Ctrl+;`, then `⇧F`), and opens a path that you paste. The arrow at the top uploads files from your device to the folder of the chat; the arrow on the row of a folder (or `U`) uploads to that one, and so does dropping files on it.
- **Changes**: what is different from the last commit in git, file by file. DeskRoost only looks: to commit or undo something, ask Claude or use a terminal.
- **Running agents**, and the list of **all chats**.
- **Terminal**, below the messages. It is open when a terminal runs beside Claude; else **Terminal** at the bottom opens one in the folder of the chat. It has: the other splits of the same tmux tab, and new terminals. `exit` in the last one closes the panel. A new one is a tmux tab of its own, so it is on the Terminal screen too. Splits keep their size, so that Claude's does not get smaller.

The icons at the edge open files, changes, agents and chats in the side bar. The icon of what is shown closes it again, and only the icons stay. The last icon moves them to the other side. The terminal goes below all of it. The three buttons at the top right show and hide the side bar, the terminal and the file.

**Paths and commands in a message.** A path in a code mark, such as `docs/plan.md` or `~/Documents/`, opens with a click: a file beside
the messages, a folder on the Disk screen. When it is written shorter than it is, DeskRoost looks for it in the folder of the chat. Boxes
with code or a command have a button that copies all of it, without the `$`: point at the box, or tap it on a phone.

**Going through chats on a phone.** Swipe left over a chat for the next one, right for the one before. A tap on `2/5 ›` at the
top goes only to the next chat that works or waits for you, round and round. The list of chats has these choices, and swiping
follows them:

- **Active** shows chats that work, wait for you or finished in the last 3 hours. **All** shows every one.
- **Needs you first** begins with chats that wait, then those that finished, then those that work. **Latest first** and
  **As the tabs** are the other orders.
- **Last prompt first**: the chat you wrote to last, on any device, is the first one. A new chat counts from its start, and one that is
  opened again, also after a restart of the PC, from the last prompt it had.
  Nothing else moves a chat: not opening it, and not that it works, asks or finishes.
- **My own order** is yours: drag a chat by the handle at its right end. With a keyboard, the arrow keys on the handle move
  it. Each browser keeps its own order, and new chats come last.

A blue ring with a dot in it: Claude has answered, but commands it started still run in the background. The number with a blue dot
counts the agents and background commands of a chat, as at the top of the open one.

**Stopping a background command.** Open **Background tasks** (the number at the top on a phone, the side bar elsewhere) and press
the square beside it. When Claude shows its own list, from `/tasks`, that has a red **Stop** for each one too; `x` does the same
on a keyboard, also in the terminal.

When another chat needs your answer or has finished, a small card tells you, on every screen. Tap it to open that chat, or swipe it
away. One that has finished goes by itself after 10 seconds. A question stays until it is answered.

An answered chat keeps its place until you have gone through all of them, so the next swipe goes on where you were.

On a phone the line under the message box shows how much of the 5-hour and the weekly limit is used, the time at which the
5-hour one starts again (`↻ 23:10`), and the small bars of the top bar. Tap it for details.

What is open around a chat stays with it, also after the page was closed. On a phone, choose one part at a time in the row at the top.

The switch at the top right shows the same tab as terminal, and back. All of it has keys: [Shortcuts](Shortcuts.md).

## Chats

DeskRoost finds every Claude Code chat in tmux by itself. Start chats as you always do. **Chats** lists them
and shows whether each one runs, waits for you or is idle, and for how long. Click one to read it and write to it. It is the
chat that runs in tmux, so the terminal always shows the same one.

`Ctrl+1` … `Ctrl+9` open the chats by their number in the tabs above, which counts only tabs with a chat. Drag a tab (with a finger, hold it first), or a
chat in the list while the order is **As the tabs**, to put it elsewhere: the window moves in tmux too.

The button with the arrow beside **+** arranges the tabs above a chat. It is the same choice as **Last prompt first** in the list of
chats. The numbers follow, also for `Ctrl+1` … `Ctrl+9`, and `Ctrl+[` and `Ctrl+]` go to the tab at the left and right. The tabs move in
tmux and on the Terminal screen too, about a second after your prompt, as long as a page with this choice is open. Tabs without a chat keep their places, and
everybody goes on seeing what they see. Click the button again to leave the tabs where they are. Each browser has its own choice.

The list of chats is in the side bar: the lowest of the four icons at the edge, or `Ctrl+;`, then `L`.

**+** starts a chat in a folder you used before, or in any other: type a path such as `~/code/`. It gets its own tmux tab. After the folder, choose **New chat** or one of its earlier chats to go on with it. **Options** are added to the `claude` command, such as `--model opus`.
On the Terminal screen **+** (or `Ctrl+;`, then `+`) does the same, opens the chat as a terminal, and also has **Terminal without Claude** for the folder.

To go on with a chat from any folder, type part of its name in the same field: `desk` finds `desk-voice` and `desk-brag`. Folders come
first, then at most three chats. `c:` in front finds only chats, and all of them: `c:desk`, or `c:` alone for the latest. The name is the one
from `/rename`, else the title Claude gave it. Chats without either go by your last message and are only listed after `c:`. `Enter` opens a
chat when it still runs, or resumes it in its own folder. A PC with an older DeskRoost finds only chats that run.

`/` lists commands and skills, also in the middle of a message: there it lists skills, as Claude's own commands only work at the start. The one
you choose is put at the cursor, and the rest of the message stays. The **/** button does the same.

`↑` in an empty message box brings back what you wrote before. `←` shows the other chats of the same folder, and `←` once more those of all
folders. On a phone both are buttons in the empty box. On the Terminal screen `←` goes to Claude Code, which shows its own list.

**Stopping Claude and changing its mode take two presses**, so that a slip does neither: tap **Stop** or the mode twice, or press `Esc` or
`Shift+Tab` twice. The first press only asks, for 3 seconds. After `Ctrl+;` one key is enough: `Q` stops, `⇧A` changes the mode. On the
Terminal screen all keys go to Claude Code as they are.

**What you write while Claude works waits** until Claude has time for it, and is shown as **waits** below the messages, also when you wrote it
on another device or in the terminal. `×` cancels one message. `↑` in the empty message box takes back all of them, to change them or to send
nothing. What Claude has read already cannot be taken back. A PC with an older DeskRoost has to be updated first.

**Branches and forks** are listed by themselves:

- After `/branch` you go on in the copy. The chat it was made of is not lost: it gets a tab of its own, where it sleeps until you write to it.
- After `/fork` the copy works in the background of Claude Code. It gets a tab too, which shows it with `claude attach`.
- A chat that you sent to the background with `/background` stays in the list. When no tab shows it any more, write to it or press
  **Open a tab**.

A tab that you close does not come back.

Paste, drop or add a picture (PNG, JPEG, GIF, WebP) in the message box to send it along. It stays in `~/.cache/deskroost/pictures` for a week.
In a terminal, paste or drop it too: the picture goes to the PC, and its path is pasted, which Claude Code takes for the picture.
All keys: [Shortcuts](Shortcuts.md).

**Without a connection** a message waits and says so. It goes out by itself when the PC can be reached again, also when you look at
another chat meanwhile, and is typed only once. After 10 minutes it comes back into the message box. Keep the page open until then.
Answers to Claude's questions do not wait, as another question may be there by then.

## Sleeping chats

A Claude that waits for nothing still holds its memory, and so do its helper programs. DeskRoost closes it when you have not used
the chat for an hour, like a browser does with old tabs. The tab, its terminal and all messages stay, and you can read them without
waking it.

- **Waking**: write. With the first letter Claude starts again in the same terminal, with the same model and permission mode, and
  your message goes out as soon as it can take it. **Wake** does it without a message.
- **Where they are**: behind **5 asleep** at the end of the tabs, and under **Asleep** in the list of chats. The keys and swiping pass
  over them. To have them in the row of tabs instead, turn off **Fold sleeping tabs into one button** in the settings.
- **By hand**: right-click a tab (with a finger, hold it) for **Sleep now** and **Keep awake**. **Let 3 sleep now** above the list takes
  all that were not used for 15 minutes.
- **When memory is short** (over 85%), the longest unused go first, after 15 minutes already. The top bar tells you, too.
- **After a restart of the PC**, chats that a tmux plugin opens again go back to sleep after a minute, if you do not use them.

These never fall asleep by themselves: chats that work, wait for you, have background commands or agents, planned something for later
(such as `/loop`), have unsent text, are open in front of you, or have **Keep awake**. Also not those where Claude was started
as the tab's own program instead of in a shell, as the tab would close with it, and those outside tmux.

**Settings › Sleep** turns it off or changes the time. Each PC has its own choice, and an older DeskRoost there has to be updated first.

## Speaking

On a computer, the microphone in the message box (`Alt+V`) writes what you say at the cursor, while you speak. Press it again to stop, `Enter`
to send, or `Esc` to take the words back. Typing also stops it, and so does a minute without words. Nothing is sent by itself.

The browser turns speech into text on the computer you sit at, so the sound does not leave it. The first time it downloads what it needs for
your language, the first one in the browser's language settings. With several kinds of English, put the one you speak first.

There is no button when the browser cannot do this by itself. Tested with Chrome 159 on Linux. Some versions of Brave show the button but never finish the download: use Chrome there. On a phone, use the microphone of its keyboard.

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

The top bar shows how much of both limits is used, and the time at which the 5-hour one starts again (`↻ 23:10`). **Settings → Top bar** hides them.

The forecast is an estimate: it takes the average since the limit began. Token counts come from the chat files on each PC.
DeskRoost makes no requests to Anthropic and does not read your login.
