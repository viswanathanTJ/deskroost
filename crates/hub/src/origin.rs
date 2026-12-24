//! Which sites may use the hub.

/// A web origin from the config, such as `https://hub.example.ts.net`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Origin {
    /// Exactly what a browser sends in `Origin`.
    text: String,
    authority: String,
    pub https: bool,
}

impl Origin {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let bad = |why: &str| format!("public origin {raw:?}: {why}");
        let (https, authority) = if let Some(a) = raw.strip_prefix("https://") {
            (true, a)
        } else if let Some(a) = raw.strip_prefix("http://") {
            (false, a)
        } else {
            return Err(bad("must start with https:// or http://"));
        };
        let (host, port) = split_port(authority).ok_or_else(|| bad("bad port"))?;
        let host_ok = if let Some(v6) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
            v6.parse::<std::net::Ipv6Addr>().is_ok()
        } else {
            !host.is_empty()
                && host
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-._".contains(&b))
        };
        if !host_ok {
            return Err(bad(
                "must be a lower-case host with no path, user or trailing slash",
            ));
        }
        if port == Some(if https { 443 } else { 80 }) {
            return Err(bad("leave out the default port, browsers do"));
        }
        Ok(Self {
            text: raw.to_owned(),
            authority: authority.to_owned(),
            https,
        })
    }

    pub fn is(&self, origin_header: &str) -> bool {
        self.text == origin_header
    }

    fn matches_host(&self, host_header: &str) -> bool {
        let default = if self.https { ":443" } else { ":80" };
        let host = host_header.to_ascii_lowercase();
        host == self.authority || host.strip_suffix(default) == Some(&self.authority)
    }

    fn websocket(&self) -> String {
        let scheme = if self.https { "wss" } else { "ws" };
        format!("{scheme}://{}", self.authority)
    }
}

fn split_port(authority: &str) -> Option<(&str, Option<u16>)> {
    if authority.ends_with(']') {
        return Some((authority, None));
    }
    match authority.rsplit_once(':') {
        None => Some((authority, None)),
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => {
            Some((host, Some(port.parse().ok()?)))
        }
        Some(_) => None,
    }
}

#[derive(Debug)]
pub(crate) struct Origins(Vec<Origin>);

impl Origins {
    pub fn parse(raw: &[String]) -> Result<Self, String> {
        let list = raw
            .iter()
            .map(|o| Origin::parse(o))
            .collect::<Result<Vec<_>, _>>()?;
        if list.is_empty() {
            return Err("at least one public origin is needed".into());
        }
        for (i, a) in list.iter().enumerate() {
            // The Host header does not carry the scheme, and the scheme decides the cookie rules.
            if list[..i].iter().any(|b| b.authority == a.authority) {
                return Err(format!("{:?} is listed twice", a.authority));
            }
        }
        Ok(Self(list))
    }

    pub fn by_host(&self, host_header: &str) -> Option<&Origin> {
        self.0.iter().find(|o| o.matches_host(host_header))
    }

    pub fn content_security_policy(&self) -> String {
        let sockets: Vec<_> = self.0.iter().map(Origin::websocket).collect();
        // Terminal emulators write <style> elements, so inline styles stay allowed. Scripts do not.
        format!(
            "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
             img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self' {}; \
             worker-src 'self' blob:; media-src 'self'; frame-src 'self'; manifest-src 'self'; base-uri 'none'; form-action 'self'; \
             frame-ancestors 'none'",
            sockets.join(" ")
        )
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn loose_origins_are_refused() {
        for bad in [
            "",
            "*",
            "null",
            "hub.test",
            "https://hub.test/",
            "https://hub.test/x",
            "https://Hub.test",
            "https://hub.test:443",
            "http://hub.test:80",
            "https://a@hub.test",
            "https://hub.test:",
            "https://hub.test:99999",
            "https://",
            "wss://hub.test",
        ] {
            assert!(Origin::parse(bad).is_err(), "{bad} was accepted");
        }
        for good in [
            "https://hub.test",
            "http://127.0.0.1:7000",
            "http://[::1]:7000",
        ] {
            assert!(Origin::parse(good).is_ok(), "{good} was refused");
        }
        assert!(Origins::parse(&["http://h:1".into(), "https://h:1".into()]).is_err());
        assert!(Origins::parse(&[]).is_err());
    }

    #[test]
    fn host_matches_exactly_apart_from_case_and_default_port() {
        let o = Origins::parse(&["https://hub.test".into()]).unwrap();
        for good in ["hub.test", "HUB.test", "hub.test:443"] {
            assert!(o.by_host(good).is_some(), "{good}");
        }
        for bad in ["hub.test.evil", "x.hub.test", "hub.test:80", "evil", ""] {
            assert!(o.by_host(bad).is_none(), "{bad}");
        }
    }
}
