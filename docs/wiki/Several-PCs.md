# Several PCs

## One hub, more PCs

Install the program on the second PC. Its config has only an agent:

```toml
[agent]
hub = "https://pc.example.ts.net"
tmux = "default"
```

Start it. Its log shows a code. Enter the code in **PC menu → Add or manage PCs**, or run `deskroost approve CODE` on the hub.
Switch PCs with the button at the top right or `Ctrl+Shift+←` and `Ctrl+Shift+→`.

If the hub is off, no PC can be reached. To avoid that, run two hubs.

## Two hubs that both show both PCs

Each PC is a hub of its own and also reports to the other:

```toml
# laptop
[hub]
origins = ["https://laptop.example.ts.net", "http://127.0.0.1:7433"]
tcp = "127.0.0.1:7433"
web_dir = "/home/you/deskroost/web/dist"

[agent]
tmux = "default"
more_hubs = ["https://desktop.example.ts.net"]
```

```toml
# desktop
[hub]
origins = ["https://desktop.example.ts.net", "http://127.0.0.1:7433"]
tcp = "127.0.0.1:7433"
web_dir = "/home/you/deskroost/web/dist"
alerts_after = "https://laptop.example.ts.net"

[agent]
tmux = "default"
more_hubs = ["https://laptop.example.ts.net"]
```

Approve each PC once on the other hub. Either address then shows both PCs, whichever one is on.

- Each hub has its own password, alert settings and history.
- `alerts_after` prevents double alerts: this hub stays quiet while the other one answers, and takes over about a minute
  after it goes away. Set up channels and phone notifications on both. During a takeover an alert may come twice.
