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

On the phone, open the address in Chrome and choose **Add to Home screen**. On a PC, install it from the address bar:
it gets its own window, and shortcuts such as `Ctrl+Shift+T` reach DeskRoost instead of the browser.

Do not use `tailscale funnel` or a public proxy unless you have read [Security](Security.md).
