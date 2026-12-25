<div align="center">

<img src="docs/images/banner.png" alt="DeskRoost: all your Linux desks, home on one perch. Three birds sit on a perch.">

# DeskRoost

**All your Linux PCs in one place: desktop, terminal, files, resources, power, alerts and Claude chats, in one browser tab.**

Self-hosted. One program per PC. Works on the phone.

[Download](https://github.com/viswanathanTJ/deskroost/releases/latest) · [Install](docs/wiki/Install.md) · [Guide](docs/wiki/Home.md) · [Shortcuts](docs/wiki/Shortcuts.md) · [Security](docs/wiki/Security.md)

<picture><source type="image/avif" srcset="docs/images/intro.avif"><img src="docs/images/intro.webp" width="880" alt="A one-minute tour: adding PCs, remote desktop, terminal, files, resources, disk, power, alerts, phone and Claude chats"></picture>

</div>

## Why

Accessing a remote PC is hard, and every job needs its own tool: `ssh` for the terminal, `scp` for files, a remote desktop
app for the screen, and Remote Control for Claude. DeskRoost puts all of it in one place, for every PC you have, from anywhere.

## What it does

- **Remote desktop.** See and control a GNOME desktop from the browser or phone.
- **Terminal.** The tmux tabs and splits you already have, and normal terminals without tmux. Close the browser, restart
  DeskRoost or lose the network: every program in tmux keeps running.
- **Files.** Browse, upload, open and share a link to any folder.
- **Resources.** Apps, processes, processor, memory, temperatures, drives and network, with history.
- **Disk analysis.** Find what fills a drive, and clean up.
- **Power.** Keep a PC awake, for a time or while chats run. Schedule power off, suspend or restart.
- **Alerts.** RAM or a drive is nearly full, the processor is hot, a PC is offline, a chat needs an answer. To the browser or
  phone, even when it is closed, and to Telegram, Discord, ntfy, email or a webhook.
- **Several PCs.** Install it on each PC and enter the code it shows. No PC opens a port for it.

And it is friendly to **Claude Code**:

- **Chats like in an IDE.** The changed files, each changed line and a terminal beside the chat, on one page.
- **Which chat waits for you**, and for how long, on every PC. Answer it from the PC or the phone.
- **Usage limits.** How much of the 5-hour and weekly limit is used, and whether it will last. Tokens by model and project.
- **Power off when all chats have finished.**

## Screenshots

| | |
| --- | --- |
| ![Remote desktop with an open text editor](docs/images/desktop.png)<br>**Remote desktop** | ![Terminal with three splits](docs/images/terminal.png)<br>**Terminal** |
| ![Files in a folder](docs/images/files.png)<br>**Files** | ![Boxes that show what fills a drive](docs/images/disk.png)<br>**Disk analysis** |
| ![Apps by memory](docs/images/apps.png)<br>**Apps** | ![Processor over time](docs/images/resources.png)<br>**Resources** |
| ![Keep awake and schedules](docs/images/power.png)<br>**Power** | ![Alert rules and where they are sent](docs/images/alerts.png)<br>**Alerts** |
| ![A list of five PCs](docs/images/pcs.png)<br>**All your PCs** | ![Claude limits and a forecast](docs/images/usage.png)<br>**Claude limits** |

![A Claude chat with changed files, a diff and a terminal around it](docs/images/chats.png)

<div align="center">
<b>Claude chat with changes, diff and terminal</b><br><br>
<img src="docs/images/phone.png" width="720" alt="Terminal, chats and resources on a phone"><br>
<b>On the phone</b>
</div>

All names, projects and chats in the pictures and the video are made up. [`demo/`](demo) creates PCs like these.

## Quick start

Needs Linux, tmux 3.4 or later and curl. Tested on Ubuntu 26.04 and Fedora 45.

**Ready-made program**, for 64-bit Intel and AMD PCs:

```sh
curl -LO https://github.com/viswanathanTJ/deskroost/releases/download/v0.2.0/deskroost-0.2.0-linux-x86_64.tar.gz
tar xzf deskroost-0.2.0-linux-x86_64.tar.gz && cd deskroost-0.2.0
install -Dm755 deskroost ~/.local/bin/deskroost
mkdir -p ~/.local/share/deskroost-web && cp -r web/. ~/.local/share/deskroost-web/
```

**Or build it**, with a current Rust and Node.js 22 or later:

```sh
git clone https://github.com/viswanathanTJ/deskroost.git && cd deskroost
(cd web && npm ci && npm run build)
cargo build --release -p deskroost --locked
install -Dm755 target/release/deskroost ~/.local/bin/deskroost
mkdir -p ~/.local/share/deskroost-web && cp -r web/dist/. ~/.local/share/deskroost-web/
```

Create `~/.config/deskroost/config.toml`:

```toml
[hub]
origins = ["http://127.0.0.1:7433"]
tcp = "127.0.0.1:7433"
web_dir = "/home/you/.local/share/deskroost-web"   # the full path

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
A PC you add uses about 20 MB of RAM, and 0.1% of one core while nobody looks at it.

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

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in DeskRoost by you, as
defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

DeskRoost is an independent project. It is not made or endorsed by Anthropic. Claude is a trademark of Anthropic.
