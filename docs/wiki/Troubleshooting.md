# When something does not work

| You see | Reason and fix |
| --- | --- |
| Page refuses the address | Add the exact address, with `https://`, to `origins` and restart |
| A PC is "offline" | `systemctl --user status deskroost` there. The log names the reason |
| Log: `403 Forbidden` | That hub has no password yet. Open it once and set one |
| Log: "waiting for approval" | Enter the code in **PC menu → Add or manage PCs** |
| "No tmux sessions are running" | Start tmux on that PC, or check the name in `tmux = "…"` |
| Usage limits stay empty | Set up the [status line](Claude-Code.md), then send one message in a chat |
| Shortcut does something in the browser | Install DeskRoost as an app from the address bar |
| Shortcut arrives as another key | A key remapper such as Toshy changes keys per window |
| Desktop: nobody is logged in | Log in to GNOME on that PC. DeskRoost must run as the same user |
| Desktop does not start | Check that `gst-inspect-1.0 pipewiresrc` finds something |
| Desktop says the PC is too old | Install the current version there too |

The log is in `journalctl --user -u deskroost`.
