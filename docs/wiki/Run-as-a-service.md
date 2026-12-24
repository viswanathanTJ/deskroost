# Start it with the PC

Stop a `deskroost serve` you started by hand first.

```sh
install -Dm644 packaging/deskroost.service ~/.config/systemd/user/deskroost.service
systemctl --user daemon-reload
systemctl --user enable --now deskroost
```

The service runs hub and agent together, whichever the config names. It starts when you log in and comes back
after a crash. To start it at boot, before anyone logs in:

```sh
loginctl enable-linger
```

Remote desktop still needs someone logged in to the desktop.

| Want | Command |
| --- | --- |
| Is it running? | `systemctl --user status deskroost` |
| Stop, start, restart | `systemctl --user stop deskroost` (or `start`, `restart`) |
| Read the log | `journalctl --user -u deskroost -f` |
| Not at login any more | `systemctl --user disable deskroost` |
| Only the hub, or only the agent | Remove `[agent]` or `[hub]` from the config, then restart |

Stopping DeskRoost never stops tmux or the programs in it.
