# Development

| Folder | Content |
| --- | --- |
| `crates/proto` | Messages between browser, hub and agent |
| `crates/hub` | Login, PCs, routing |
| `crates/tmux`, `claude`, `metrics`, `files`, `space`, `power`, `screen` | What an agent shows |
| `crates/alerts` | Rules and channels |
| `crates/deskroost` | The program |
| `web` | The page: React and xterm.js |

```sh
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
(cd web && npx tsc --noEmit && npm test)
```

Tests use their own tmux servers and never the default one. The reasons behind the design are in
[`docs/superpowers/specs`](../superpowers/specs).

## Demo and pictures

```sh
DEMO_DESKTOP=1 demo/demo.sh up
OUT=docs/images node demo/shots.mjs     # pictures
OUT=docs/images node demo/video.mjs     # demo.mp4 and demo.gif; run it last, it answers the waiting chat
demo/demo.sh down
```

This needs bubblewrap, Google Chrome, ffmpeg, and GNOME for the Desktop picture.
