//! The outside services: what is sent to each, and what their answers mean in plain words.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use deskroost_proto::Millis;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use time::format_description::well_known::{Rfc2822, Rfc3339};

use crate::clock::Clock;
use crate::curl::{Answer, Call, CurlError};
use crate::model::{Secret, Setup, TelegramChat};
use crate::text::{Message, State};

/// Set only in tests: `http://127.0.0.1:PORT` stands in for Telegram and Discord, and plain
/// connections to 127.0.0.1 are allowed.
pub(crate) const TEST_SERVER: &str = "DESKROOST_ALERTS_TEST_SERVER";

#[derive(Debug, Clone)]
pub(crate) struct Services {
    telegram: String,
    discord: String,
    test: bool,
    /// Seconds for one message.
    pub(crate) max_time: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    /// Worth another try, not before this many seconds.
    Later(String, Option<u64>),
    /// Stays wrong until the user changes something.
    Never(String),
}
impl Failure {
    pub fn text(self) -> String {
        match self {
            Self::Later(text, _) | Self::Never(text) => text,
        }
    }
}

pub(crate) struct Update {
    pub id: i64,
    /// Private message: chat, sender's name, text, time.
    pub message: Option<(TelegramChat, String, Millis)>,
}

const TELEGRAM_TEXT: usize = 3500;
const DISCORD_TEXT: usize = 3500;
const NTFY_TEXT: usize = 3000;

impl Services {
    pub fn real() -> Self {
        Self {
            telegram: "https://api.telegram.org".into(),
            discord: "https://discord.com".into(),
            test: false,
            max_time: 20,
        }
    }
    pub fn test(server: &str) -> anyhow::Result<Self> {
        let port = server.strip_prefix("http://127.0.0.1:");
        anyhow::ensure!(
            port.is_some_and(|p| p.parse::<u16>().is_ok()),
            "{TEST_SERVER} must be http://127.0.0.1:PORT"
        );
        Ok(Self {
            telegram: server.into(),
            discord: server.into(),
            test: true,
            max_time: 20,
        })
    }

    pub(crate) fn web(&self, url: &str, max_time: u64) -> Call {
        let plain = self.test && url.starts_with("http://127.0.0.1:");
        Call::new(url, if plain { "=http" } else { "=https" }, max_time)
    }

    // -------------------------------------------------------- setup

    pub fn read_token(token: &str) -> Result<Secret, String> {
        let token = token.trim();
        let fine = token.split_once(':').is_some_and(|(id, rest)| {
            (3..=20).contains(&id.len())
                && id.bytes().all(|b| b.is_ascii_digit())
                && (10..=100).contains(&rest.len())
                && rest.bytes().all(is_word)
        });
        if fine {
            Ok(Secret(token.into()))
        } else {
            Err("This is not a bot token. Copy the whole token from BotFather, numbers and colon included.".into())
        }
    }

    /// Id and secret part of a Discord webhook address.
    pub fn read_discord(&self, url: &str) -> Result<(String, Secret), String> {
        let url = url.trim();
        let hosts = [
            "https://discord.com",
            "https://discordapp.com",
            "https://ptb.discord.com",
            "https://canary.discord.com",
        ];
        let rest = hosts
            .into_iter()
            .chain(self.test.then_some(self.discord.as_str()))
            .find_map(|h| url.strip_prefix(h)?.strip_prefix("/api/webhooks/"));
        let parts = rest.and_then(|r| r.split('?').next()?.trim_end_matches('/').split_once('/'));
        match parts {
            Some((id, token))
                if (1..=30).contains(&id.len())
                    && id.bytes().all(|b| b.is_ascii_digit())
                    && (10..=200).contains(&token.len())
                    && token.bytes().all(is_word) =>
            {
                Ok((id.into(), Secret(token.into())))
            }
            _ => Err("This is not a Discord webhook address. It starts with https://discord.com/api/webhooks/ and ends with a long code.".into()),
        }
    }

    /// The address without its secrets is the second part.
    pub fn read_url(&self, url: &str) -> Result<(String, String), String> {
        let url = url.trim();
        let plain = self.test && url.starts_with("http://127.0.0.1:");
        if !(url.starts_with("https://") || plain) {
            return Err("The address must start with https://".into());
        }
        let parsed: axum::http::Uri = url
            .parse()
            .map_err(|_| "This address has a character that is not allowed.".to_string())?;
        let authority = parsed.authority().map_or("", |a| a.as_str());
        if url.len() > 2000 || authority.is_empty() || url.contains('\\') {
            return Err("This is not a web address.".into());
        }
        if authority.contains('@') {
            return Err("Leave the user name and password out of the address.".into());
        }
        let host = format!("{}://{authority}", parsed.scheme_str().unwrap_or("https"));
        Ok((url.split('#').next().unwrap_or(url).into(), host))
    }

    pub fn read_ntfy(&self, server: &str, topic: &str) -> Result<Setup, String> {
        let (url, host) = self.read_url(server)?;
        if url.trim_end_matches('/') != host {
            return Err("Enter only the server, such as https://ntfy.sh".into());
        }
        let topic = topic.trim();
        if !(12..=64).contains(&topic.len()) || !topic.bytes().all(is_word) {
            return Err("The topic needs 12 to 64 letters, digits, - or _. Anyone who knows it can read your alerts.".into());
        }
        Ok(Setup::Ntfy {
            server: host,
            topic: Secret(topic.into()),
        })
    }

    pub fn read_email(
        server: &str,
        port: u16,
        user: &str,
        password: &str,
        to: &str,
    ) -> Result<Setup, String> {
        let (server, user, to) = (server.trim(), user.trim(), to.trim());
        let host = |b: u8| b.is_ascii_alphanumeric() || b == b'.' || b == b'-';
        if server.is_empty() || server.len() > 253 || !server.bytes().all(host) {
            return Err("Enter only the name of the mail server, such as smtp.example.com".into());
        }
        if port == 0 {
            return Err("The port is a number, usually 587 or 465.".into());
        }
        if user.is_empty()
            || user.len() > 254
            || user.contains(':')
            || user.contains(char::is_control)
        {
            return Err(
                "Enter the user name of the mail account. It cannot contain a colon.".into(),
            );
        }
        if password.is_empty() || password.len() > 500 || password.contains('\0') {
            return Err("Enter the app password of the mail account.".into());
        }
        if !is_address(to) {
            return Err("This is not an email address.".into());
        }
        Ok(Setup::Email {
            server: server.into(),
            port,
            user: user.into(),
            password: Secret(password.into()),
            to: to.into(),
        })
    }

    /// Id and name of the bot. Telegram refuses a wrong token here.
    pub async fn telegram_bot(&self, token: &Secret) -> Result<(i64, String), Failure> {
        let body = self
            .telegram_call(token, "getMe", &json!({}), self.max_time)
            .await?;
        let bot = &body["result"];
        match (bot["id"].as_i64(), bot["username"].as_str()) {
            (Some(id), Some(name)) => Ok((id, crate::text::clean(name))),
            _ => Err(strange("Telegram")),
        }
    }
    /// Shows the commands in Telegram's menu. Only a comfort.
    pub async fn telegram_menu(&self, token: &Secret) -> Result<(), Failure> {
        let menu = json!({"commands": [
            {"command": "status", "description": "CPU, RAM, disk and network"},
            {"command": "top", "description": "Programs that use the most memory"},
            {"command": "disk", "description": "Drives and free space"},
            {"command": "usage", "description": "Claude limits"},
        ]});
        self.telegram_call(token, "setMyCommands", &menu, self.max_time)
            .await
            .map(drop)
    }
    /// Waits up to `wait` seconds for messages from `offset` on.
    pub async fn telegram_updates(
        &self,
        token: &Secret,
        offset: i64,
        wait: u64,
    ) -> Result<Vec<Update>, Failure> {
        let ask =
            json!({"offset": offset, "timeout": wait, "limit": 10, "allowed_updates": ["message"]});
        let body = self
            .telegram_call(token, "getUpdates", &ask, wait + 10)
            .await?;
        let updates = body["result"]
            .as_array()
            .ok_or_else(|| strange("Telegram"))?;
        Ok(updates
            .iter()
            .filter_map(|u| {
                let m = &u["message"];
                let chat = m["chat"]["id"].as_i64();
                let private = m["chat"]["type"] == "private" && m["from"]["id"].as_i64() == chat;
                let name = [&m["chat"]["first_name"], &m["chat"]["last_name"]]
                    .into_iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" ");
                let text: String = m["text"].as_str().unwrap_or("").chars().take(100).collect();
                Some(Update {
                    id: u["update_id"].as_i64()?,
                    message: chat.filter(|_| private).map(|id| {
                        let chat = TelegramChat {
                            id,
                            name: crate::text::clean(&name),
                        };
                        (chat, text, m["date"].as_i64().unwrap_or(0) * 1000)
                    }),
                })
            })
            .collect())
    }
    pub async fn telegram_say(&self, token: &Secret, chat: i64, text: &str) -> Result<(), Failure> {
        let body = json!({
            "chat_id": chat,
            "text": cut(text, TELEGRAM_TEXT),
            "link_preview_options": {"is_disabled": true},
        });
        self.telegram_call(token, "sendMessage", &body, self.max_time)
            .await
            .map(drop)
    }
    async fn telegram_call(
        &self,
        token: &Secret,
        method: &str,
        body: &Value,
        max_time: u64,
    ) -> Result<Value, Failure> {
        let url = format!("{}/bot{}/{method}", self.telegram, token.0);
        let answer = self.web(&url, max_time).json(body).run().await;
        judge("Telegram", answer, |status| match status {
            401 | 404 => Some("Telegram does not accept this token. Copy it again from BotFather."),
            403 => Some("The bot may not write to you. Open it in Telegram and press Start."),
            409 => Some(
                "Another program reads the messages of this bot. Make a bot just for DeskRoost.",
            ),
            400 => Some("Telegram did not accept the message."),
            _ => None,
        })
    }

    pub async fn discord_name(&self, id: &str, token: &Secret) -> Result<String, Failure> {
        let url = format!("{}/api/webhooks/{id}/{}", self.discord, token.0);
        let body = judge(
            "Discord",
            self.web(&url, self.max_time).run().await,
            discord_says,
        )?;
        Ok(crate::text::clean(
            body["name"].as_str().unwrap_or("webhook"),
        ))
    }

    // -------------------------------------------------------- sending

    pub async fn send(
        &self,
        setup: &Setup,
        m: &Message,
        address: Option<&str>,
        clock: &Clock,
    ) -> Result<(), Failure> {
        match setup {
            Setup::Telegram { token, chat, .. } => {
                let Some(chat) = chat else {
                    return Err(Failure::Never(
                        "Nobody pressed Start in the bot yet.".into(),
                    ));
                };
                self.telegram_call(
                    token,
                    "sendMessage",
                    &telegram_body(m, chat.id, address),
                    self.max_time,
                )
                .await
                .map(drop)
            }
            Setup::Discord { id, token, .. } => {
                let url = format!("{}/api/webhooks/{id}/{}?wait=true", self.discord, token.0);
                let call = self
                    .web(&url, self.max_time)
                    .json(&discord_body(m, address));
                judge("Discord", call.run().await, discord_says).map(drop)
            }
            Setup::Ntfy { server, topic } => {
                let call = self
                    .web(&format!("{server}/"), self.max_time)
                    .json(&ntfy_body(m, &topic.0, address));
                judge("The ntfy server", call.run().await, |status| match status {
                    401 | 403 => Some("The ntfy server does not allow this topic."),
                    400 | 404 => Some("The ntfy server did not accept the message."),
                    _ => None,
                })
                .map(drop)
            }
            Setup::Webhook { url, signing, .. } => {
                let body = webhook_body(m, clock).to_string();
                let mut call = self
                    .web(&url.0, self.max_time)
                    .header("Content-Type", "application/json")
                    .set("data-raw", &body);
                if let Some(key) = signing {
                    let sum = hmac(key.0.as_bytes(), body.as_bytes());
                    call = call.header("X-DeskRoost-Signature", &format!("sha256={sum}"));
                }
                // The answer is not used, so it may be anything.
                let answer = call.run().await.map(|a| Answer {
                    body: b"{}".into(),
                    ..a
                });
                judge("The webhook", answer, |_| None).map(drop)
            }
            Setup::Email {
                server,
                port,
                user,
                password,
                to,
            } => {
                self.mail(server, *port, user, password, to, m, address, clock)
                    .await
            }
            Setup::Browser => Ok(()),
        }
    }

    #[expect(clippy::too_many_arguments, reason = "the parts of one mail account")]
    async fn mail(
        &self,
        server: &str,
        port: u16,
        user: &str,
        password: &Secret,
        to: &str,
        m: &Message,
        address: Option<&str>,
        clock: &Clock,
    ) -> Result<(), Failure> {
        // The path is the name given in the greeting. The real host name is nobody's business.
        let url = |scheme: &str| format!("{scheme}://{server}:{port}/localhost");
        let mut call = if self.test && server == "127.0.0.1" {
            Call::new(&url("smtp"), "=smtp", self.max_time)
        } else if port == 465 {
            Call::new(&url("smtps"), "=smtps", self.max_time)
        } else {
            Call::new(&url("smtp"), "=smtp", self.max_time).flag("ssl-reqd")
        };
        let from = if is_address(user) { user } else { to };
        let mut lines = m.lines.clone();
        if let Some(address) = address {
            lines.push(format!("\nOpen DeskRoost: {address}"));
        }
        let text = lines.join("\n").replace('\\', "\\\\").replace('"', "\\\"");
        let date = clock.local(m.at).format(&Rfc2822).unwrap_or_default();
        let id: u128 = rand::random();
        call = call
            .set("user", &format!("{user}:{}", password.0))
            .set("mail-from", from)
            .set("mail-rcpt", to)
            .header("From", &format!("DeskRoost <{from}>"))
            .header("To", &format!("<{to}>"))
            .header("Subject", &subject(&headline(m)))
            .header("Date", &date)
            .header("Message-ID", &format!("<{id:032x}@deskroost.invalid>"))
            .set(
                "form",
                &format!("=\"{text}\";type=text/plain;charset=utf-8;encoder=base64"),
            );
        match call.run().await {
            Ok(_) => Ok(()),
            Err(CurlError::Exit(67, _)) => Err(Failure::Never(
                "The mail server refused the user or the app password.".into(),
            )),
            Err(CurlError::Exit(64, _)) => Err(Failure::Never(
                "The mail server offers no encryption on this port. Try 587 or 465.".into(),
            )),
            Err(CurlError::Exit(55 | 56, code)) if (500..600).contains(&code) => Err(
                Failure::Never("The mail server refused the message or the address.".into()),
            ),
            Err(e) => Err(broken("The mail server", &e)),
        }
    }
}

fn discord_says(status: u16) -> Option<&'static str> {
    match status {
        401 | 403 | 404 => Some("Discord does not know this webhook. It may have been deleted."),
        400 => Some("Discord did not accept the message."),
        _ => None,
    }
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}
fn is_address(s: &str) -> bool {
    let bad = |c: char| c.is_control() || c.is_whitespace() || "<>\"(),;:\\".contains(c);
    s.len() <= 254
        && !s.contains(bad)
        && s.split_once('@').is_some_and(|(user, host)| {
            !user.is_empty() && host.contains('.') && !host.contains('@') && !host.starts_with('.')
        })
}
fn strange(who: &str) -> Failure {
    Failure::Later(
        format!("{who} gave an answer DeskRoost does not understand."),
        None,
    )
}

fn broken(who: &str, e: &CurlError) -> Failure {
    let text = match e {
        CurlError::Missing => {
            return Failure::Never("The program curl is not installed on the hub PC.".into());
        }
        CurlError::BadValue => {
            return Failure::Never("The setup has a character that cannot be sent.".into());
        }
        CurlError::Exit(6, _) => format!("{who} was not found. Check the address and the network."),
        CurlError::Exit(7, _) => format!("{who} cannot be reached."),
        CurlError::TimedOut | CurlError::Exit(28, _) => format!("{who} did not answer in time."),
        CurlError::Exit(35 | 51 | 53 | 54 | 58..=60 | 77 | 80 | 83 | 90 | 91, _) => {
            format!("{who} has no valid certificate, so nothing was sent.")
        }
        CurlError::Exit(code, _) => format!("{who} could not be used (curl error {code})."),
    };
    Failure::Later(text, None)
}

pub(crate) fn judge_push(answer: Result<Answer, CurlError>) -> Result<(), Failure> {
    // The answer is not used, so it may be anything.
    let answer = answer.map(|a| Answer {
        body: b"{}".into(),
        ..a
    });
    judge("The push service of the browser", answer, |status| {
        (status == 401 || status == 403)
            .then_some("The push service does not accept this hub. Turn notifications off and on again in that browser.")
    })
    .map(drop)
}

fn judge(
    who: &str,
    answer: Result<Answer, CurlError>,
    known: impl Fn(u16) -> Option<&'static str>,
) -> Result<Value, Failure> {
    let answer = answer.map_err(|e| broken(who, &e))?;
    let body: Option<Value> = serde_json::from_slice(&answer.body).ok();
    match answer.status {
        200..=299 => match body {
            Some(body) => Ok(body),
            None if answer.body.is_empty() => Ok(Value::Null),
            None => Err(strange(who)),
        },
        429 => {
            let said = body.as_ref().and_then(|b| {
                b["parameters"]["retry_after"]
                    .as_f64()
                    .or_else(|| b["retry_after"].as_f64())
            });
            let wait = said.map(|s| s.ceil() as u64).or(answer.retry_after);
            let text = format!("{who} asked to wait, because of too many messages.");
            Err(Failure::Later(text, Some(wait.unwrap_or(30))))
        }
        status => match known(status) {
            Some(text) => Err(Failure::Never(text.into())),
            None if status >= 500 || status == 408 => Err(Failure::Later(
                format!("{who} has a problem (error {status})."),
                answer.retry_after,
            )),
            None if (300..400).contains(&status) => Err(Failure::Never(format!(
                "{who} points to another address. Enter the final one."
            ))),
            None => Err(Failure::Never(format!("{who} refused (error {status})."))),
        },
    }
}

// ------------------------------------------------------------ messages in the form of each service

fn headline(m: &Message) -> String {
    format!("DeskRoost · {}", m.title)
}
fn cut(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.into();
    }
    text.chars().take(limit).chain(['…']).collect()
}

/// Plain text, so nothing in a name can become formatting. The bold title is marked by position.
fn telegram_body(m: &Message, chat: i64, address: Option<&str>) -> Value {
    let title = headline(m);
    let mut body = json!({
        "chat_id": chat,
        "text": cut(&format!("{title}\n{}", m.lines.join("\n")), TELEGRAM_TEXT),
        "entities": [{"type": "bold", "offset": 0, "length": title.encode_utf16().count()}],
        "link_preview_options": {"is_disabled": true},
    });
    if let Some(url) = address {
        body["reply_markup"] =
            json!({"inline_keyboard": [[{"text": "Open DeskRoost", "url": url}]]});
    }
    body
}

fn discord_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\*_~`|<>[]()#@:-".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
fn discord_body(m: &Message, address: Option<&str>) -> Value {
    let mut embed = json!({
        "title": cut(&discord_escape(&headline(m)), 250),
        "description": cut(&discord_escape(&m.lines.join("\n")), DISCORD_TEXT),
        "color": if m.good { 0x3f_a0_5a } else { 0xe0_a0_30 },
    });
    if let Some(url) = address {
        embed["url"] = json!(url);
    }
    json!({"embeds": [embed], "allowed_mentions": {"parse": []}})
}

fn ntfy_body(m: &Message, topic: &str, address: Option<&str>) -> Value {
    let mut body = json!({
        "topic": topic,
        "title": headline(m),
        "message": cut(&m.lines.join("\n"), NTFY_TEXT),
    });
    if let Some(url) = address {
        body["click"] = json!(url);
    }
    body
}

pub(crate) fn webhook_body(m: &Message, clock: &Clock) -> Value {
    json!({
        "app": "DeskRoost",
        "pc": m.pc,
        "rule": m.rule,
        "state": match m.state {
            State::Active => "active",
            State::Ended => "ended",
            State::Info => "info",
            State::Test => "test",
        },
        "title": m.title,
        "text": m.lines,
        "time": clock.local(m.at).to_offset(time::UtcOffset::UTC).format(&Rfc3339).unwrap_or_default(),
    })
}

/// Encoded words of at most 75 characters each, as mail headers need them.
fn subject(text: &str) -> String {
    if text.is_ascii() {
        return text.into();
    }
    let mut words = Vec::new();
    let mut part = String::new();
    for c in text.chars() {
        if part.len() + c.len_utf8() > 42 {
            words.push(std::mem::take(&mut part));
        }
        part.push(c);
    }
    words.push(part);
    words
        .iter()
        .map(|w| format!("=?UTF-8?B?{}?=", BASE64.encode(w)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// HMAC-SHA256 as lower-case hex.
pub(crate) fn hmac(key: &[u8], data: &[u8]) -> String {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let inner = Sha256::new()
        .chain_update(block.map(|b| b ^ 0x36))
        .chain_update(data)
        .finalize();
    let sum = Sha256::new()
        .chain_update(block.map(|b| b ^ 0x5c))
        .chain_update(inner)
        .finalize();
    sum.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn hmac_matches_the_published_examples() {
        // RFC 4231, cases 2 and 6.
        assert_eq!(
            hmac(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            hmac(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            ),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn addresses_are_checked() {
        let s = Services::real();
        assert!(s.read_url("https://10.0.0.5:8443/x?y=1").is_ok());
        for bad in [
            "http://hooks.example/x",
            "http://127.0.0.1:1/x",
            "https://",
            "https://user:pw@hooks.example/",
            "https://a.example\\@b.example/",
            "https://a.example/\nheader: x",
            "file:///etc/passwd",
        ] {
            assert!(s.read_url(bad).is_err(), "{bad}");
        }
        let code = "a".repeat(20);
        assert!(
            s.read_discord(&format!("https://discord.com/api/webhooks/12/{code}"))
                .is_ok()
        );
        for bad in [
            "https://discord.com.evil.example/api/webhooks/12/",
            "https://discord.com/api/webhooks/12/../../",
        ] {
            assert!(s.read_discord(&format!("{bad}{code}")).is_err(), "{bad}");
        }
        for bad in [
            "",
            "12345",
            "123456:abc\"\nurl = x",
            "123456:aaaaaaaaaaaaaaa/../x",
        ] {
            assert!(Services::read_token(bad).is_err(), "{bad}");
        }
        assert!(Services::read_token(" 123456:AAaa-_0123456789 \n").is_ok());
        assert!(Services::test("http://127.0.0.1:80.evil.example").is_err());
    }
}
