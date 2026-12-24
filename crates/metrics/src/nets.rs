//! Network interfaces: hardware ones and Tailscale. Other virtual ones (loopback, bridges,
//! containers, other VPNs) are left out.

use std::path::Path;

use deskroost_proto::NetKind;

use crate::files::{number, read};

#[derive(Debug, Clone, PartialEq)]
pub struct Interface {
    pub name: String,
    /// Changes when an interface is recreated under the same name with fresh counters.
    pub index: u32,
    pub kind: NetKind,
    pub up: bool,
    pub rx: u64,
    pub tx: u64,
}

pub fn read_interfaces(net_dev: &str, sys: &Path) -> Vec<Interface> {
    net_dev
        .lines()
        .filter_map(|line| {
            let (name, counters) = line.rsplit_once(':')?;
            let name = name.trim();
            let mut counters = counters.split_ascii_whitespace().map(str::parse::<u64>);
            let rx = counters.next()?.ok()?;
            let tx = counters.nth(7)?.ok()?;
            let dir = sys.join("class/net").join(name);
            let kind = kind(name, &dir)?;
            // Tunnels report "unknown" while they work.
            let up = match read(&dir.join("operstate")).unwrap_or_default().trim() {
                "up" => true,
                "unknown" => number::<u8>(&dir.join("carrier")) == Some(1),
                _ => false,
            };
            Some(Interface {
                index: number(&dir.join("ifindex")).unwrap_or(0),
                name: name.to_owned(),
                kind,
                up,
                rx,
                tx,
            })
        })
        .collect()
}

fn kind(name: &str, dir: &Path) -> Option<NetKind> {
    const ARPHRD_ETHER: u32 = 1;
    if name.starts_with("tailscale") {
        Some(NetKind::Tailscale)
    } else if !dir.join("device").exists() {
        None
    } else if dir.join("wireless").exists() || dir.join("phy80211").exists() {
        Some(NetKind::Wifi)
    } else if number(&dir.join("type")) == Some(ARPHRD_ETHER) {
        Some(NetKind::Ethernet)
    } else {
        Some(NetKind::Other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::testing::Tree;

    const DEV: &str = "Inter-|   Receive                 |  Transmit\n \
        face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets\n    \
        lo: 900 1 0 0 0 0 0 0 900 1 0 0 0 0 0 0\n  \
        eth7: 100 1 0 0 0 0 0 0 200 1 0 0 0 0 0 0\n  \
        wlan7:300 1 0 0 0 0 0 0 400 1 0 0 0 0 0 0\n  \
        wwan7: 5 1 0 0 0 0 0 0 6 1 0 0 0 0 0 0\n\
        tailscale0: 70 1 0 0 0 0 0 0 80 1 0 0 0 0 0 0\n\
        veth12: 7 1 0 0 0 0 0 0 8 1 0 0 0 0 0 0\n";

    #[test]
    fn physical_and_tailscale_only() {
        let t = Tree::new();
        for (name, kind, state) in [
            ("eth7", "1", "down"),
            ("wlan7", "1", "up"),
            ("wwan7", "519", "up"),
        ] {
            t.file(&format!("class/net/{name}/device/uevent"), "");
            t.file(&format!("class/net/{name}/type"), kind);
            t.file(&format!("class/net/{name}/operstate"), state);
        }
        t.file("class/net/wlan7/phy80211/index", "0");
        t.file("class/net/tailscale0/operstate", "unknown\n");
        t.file("class/net/tailscale0/carrier", "1\n");
        t.file("class/net/veth12/operstate", "up\n");
        t.file("class/net/lo/operstate", "unknown\n");
        let got: Vec<_> = read_interfaces(DEV, t.path())
            .into_iter()
            .map(|i| (i.name, i.kind, i.up, i.rx, i.tx))
            .collect();
        assert_eq!(
            got,
            [
                ("eth7".into(), NetKind::Ethernet, false, 100, 200),
                ("wlan7".into(), NetKind::Wifi, true, 300, 400),
                ("wwan7".into(), NetKind::Other, true, 5, 6),
                ("tailscale0".into(), NetKind::Tailscale, true, 70, 80),
            ]
        );
    }
}
