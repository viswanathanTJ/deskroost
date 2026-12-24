<div align="center">

<img src="docs/images/banner.png" alt="DeskRoost: all your Linux desks, home on one perch. Three birds sit on a perch.">

# DeskRoost

**Your Linux PCs in one browser tab: tmux, Claude Code chats, files, resources and the desktop.**

Self-hosted. One program per PC. Works on the phone.

[Install](docs/wiki/Install.md) · [Guide](docs/wiki/Home.md) · [Shortcuts](docs/wiki/Shortcuts.md) · [Security](docs/wiki/Security.md)

![Demo: tabs, answering a waiting chat, resources, usage limits, remote desktop, phone](docs/images/demo.gif)

</div>

DeskRoost shows the tmux sessions you already have, and can start new ones. It does not replace them: close the browser, restart
DeskRoost or lose the network, and every program in tmux keeps running. Normal terminals end when DeskRoost restarts.

## What it does

- **Terminal.** Real tmux tabs and splits, and normal terminals without tmux. Search through the history, font and size per PC.
  One key shows a tab with a Claude chat as text on the Chats screen, and back.
- **Claude Code chats.** Which one works, which one waits for you, and for how long, on every PC.
- **Usage limits.** How much of the 5-hour and weekly limit is used, and whether it will last. Tokens by model and project.
- **Notifications.** A chat finished or needs an answer, RAM or a drive is nearly full, a PC is offline. To the
  browser or phone, even when it is closed, and to Telegram, Discord, ntfy, email or a webhook.
- **Resources.** Apps, processes, processor, memory, temperatures, drives and network, with history.
- **Files.** Browse, upload, find what fills the drive, clean up.
- **Remote desktop.** See and control a GNOME desktop from the browser or phone.
- **Power.** Keep a PC awake while chats run, schedule power off, suspend or restart.

| | |
| --- | --- |
| ![Terminal with splits](docs/images/terminal.png) | ![Chats and their state](docs/images/chats.png) |
| ![Usage limits and forecast](docs/images/usage.png) | ![Processor over time](docs/images/resources.png) |
| ![What fills the drive](docs/images/disk.png) | ![Remote desktop](docs/images/desktop.png) |

<div align="center"><img src="docs/images/phone.png" width="720" alt="Terminal, chats and resources on a phone"></div>

All names, projects and chats in these pictures are made up. [`demo/`](demo) creates them.

## Quick start

Needs Linux, tmux 3.4 or later, curl, and to build it a current Rust and Node.js 22 or later.

```sh
git clone https://github.com/viswanathanTJ/deskroost.git && cd deskroost
(cd web && npm ci && npm run build)
cargo build --release -p deskroost --locked
install -Dm755 target/release/deskroost ~/.local/bin/deskroost
```

Create `~/.config/deskroost/config.toml`:

```toml
[hub]
origins = ["http://127.0.0.1:7433"]
tcp = "127.0.0.1:7433"
web_dir = "/full/path/to/deskroost/web/dist"

[agent]
tmux = "default"
```

```sh
deskroost serve        # leave it running
deskroost setup-code   # in another terminal: the code for your first login
```

Open <http://127.0.0.1:7433>. Next: [start it with the PC](docs/wiki/Run-as-a-service.md),
[reach it from the phone](docs/wiki/Reach-it-from-anywhere.md), [add a second PC](docs/wiki/Several-PCs.md).

## How it works

```
browser ──https──► hub ◄──https── agent on each PC ──► tmux, chats, files, desktop
```

The **hub** serves the page and checks the login. An **agent** shows one PC and connects out to the hub, so
no PC opens a port for it. Both are the same program, and one PC can be both.

Measured on a 12-core laptop, hub and agent together: about 40 MB of RAM and 7% of one core with the page open.

## Try it without touching your PC

The demo runs two pretend PCs in their own boxes. It needs [bubblewrap](https://github.com/containers/bubblewrap).

```sh
demo/demo.sh up      # prints the address and password
demo/demo.sh down
```

## The name

A **roost** is the place where birds come back to at night and sit together. **DeskRoost** is that place for your desks:
every PC you work on, side by side, in one tab. It is said "desk-roost", and rhymes with "boost".

<img src="web/public/icon.svg" width="96" align="right" alt="The logo: a bird on a perch">

The logo is a bird on its perch. Look again and it is a terminal prompt: the wing is the `>` and the perch is the `_`.
In the demo, the PCs are called `lark` and `heron`.

## Limits

- Linux only. Remote desktop needs GNOME, and has no sound, file transfer or login screen yet.
- Usage limits and chat states come from files Claude Code writes for itself. A Claude Code update can change them.
- Young project: one user, tested on Ubuntu 26.04 and Chrome.

Whoever can log in can use your terminals. Read [Security](docs/wiki/Security.md) before you make it reachable.

DeskRoost is an independent project. It is not made or endorsed by Anthropic. Claude is a trademark of Anthropic.
