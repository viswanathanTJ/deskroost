# Install

You need Linux, tmux 3.4 or later and curl. To build: a current stable Rust and Node.js 22 or later.

```sh
(cd web && npm ci && npm run build)
cargo build --release -p deskroost --locked
install -Dm755 target/release/deskroost ~/.local/bin/deskroost
```

## Config

`~/.config/deskroost/config.toml` for a PC that is both hub and agent:

```toml
[hub]
# Every address you type in the browser. Others are refused.
origins = ["http://127.0.0.1:7433"]
# Port for a browser on this PC. Only 127.0.0.1 is allowed.
tcp = "127.0.0.1:7433"
# Full path of the built page.
web_dir = "/home/you/deskroost/web/dist"

[agent]
# Name of the tmux server. "default" is the ordinary one.
tmux = "default"
```

## First login

Run `deskroost serve`, then `deskroost setup-code` in another terminal. Open the address, enter the code and choose a password.

## Commands

| Command | What it does |
| --- | --- |
| `deskroost serve` | Runs the parts named in the config |
| `deskroost setup-code` | New code for the first password |
| `deskroost reset-password` | Forgets the password and logs everyone out |
| `deskroost pcs` | PCs, and those waiting for approval |
| `deskroost approve CODE` | Lets a PC in |
| `deskroost rename ID NAME`, `deskroost revoke ID` | Renames or removes a PC |

## Update

Build again, install the program again and restart it. tmux and the chats keep running.
DeskRoost keeps its data in `~/.local/share/deskroost`.
