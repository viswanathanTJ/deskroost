# Security

**Whoever can log in to a hub can use the terminals of every PC in it.** Treat the password like an SSH key, and treat
the hub as the most important PC you have.

What DeskRoost does:

- Listens on `127.0.0.1` and a private socket only. It has no setting for an open port.
- Refuses pages and addresses that are not in `origins`.
- Stores the password as an Argon2 hash.
- Every PC has a key of its own for every hub, and must be approved once with a matching code.
- Agents connect out over https with a checked certificate. They open no port.
- Files, database and keys are readable by your user only.
- Each browser that is logged in keeps what it showed last, the end of one chat included, so that DeskRoost opens with it
  at once. It is used for 12 hours and removed at the logout.

What you should do:

- Use a private network such as Tailscale. Do not put it on the open internet.
- Do not run a hub on a PC or server that others administer.
- Lost a device? `deskroost reset-password` logs everyone out.
- Sold a PC? `deskroost revoke ID` removes it.

Typed keys, passwords included, stay in tmux's own `show-messages` log for a while. That is how tmux works with programs
like this one.
