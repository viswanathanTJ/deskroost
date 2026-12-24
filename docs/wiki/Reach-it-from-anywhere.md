# Reach it from the phone and other places

DeskRoost listens on `127.0.0.1` only. Something else must provide https. [Tailscale](https://tailscale.com) is the easy
way: only your own devices reach the address, and nothing is open to the internet.

```sh
tailscale serve --bg 7433
tailscale serve status      # shows the address
```

Add that address to `origins` and restart DeskRoost:

```toml
origins = ["https://pc.example.ts.net", "http://127.0.0.1:7433"]
```

Open the address in the browser of the phone or PC and choose **More → Install as an app**, or on a PC the same in the menu
of the PC picture at the top right. It asks for a name, such as `Fedora`, so two addresses can be told apart. The app gets its own
window, and shortcuts such as `Ctrl+Shift+T` reach DeskRoost instead of the browser. To change the name later, remove the
app and install it again.

The app has no reload button of the browser: use **More → Reload the page**.

Do not use `tailscale funnel` or a public proxy unless you have read [Security](Security.md).
