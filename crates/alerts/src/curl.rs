//! Runs the `curl` program. Its configuration goes in on standard input, so nothing secret shows up in
//! the process list, and nothing it prints about an address reaches the log.

use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

pub(crate) struct Call {
    config: String,
    max_time: u64,
    /// A value that curl cannot take unchanged.
    bad: bool,
}

#[derive(Debug)]
pub(crate) struct Answer {
    /// HTTP status, or the last SMTP reply code.
    pub status: u16,
    pub retry_after: Option<u64>,
    pub body: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CurlError {
    Missing,
    BadValue,
    /// The exit code of curl, and the SMTP reply code if there was one.
    Exit(i32, u16),
    TimedOut,
}

const ANSWER_LIMIT: usize = 4 << 20;

impl Call {
    /// `protocols` in the form curl takes, such as `=https`.
    pub fn new(url: &str, protocols: &str, max_time: u64) -> Self {
        let mut call = Self {
            config: String::new(),
            max_time,
            bad: false,
        };
        for flag in ["silent", "globoff"] {
            call.config.push_str(flag);
            call.config.push('\n');
        }
        call.set("url", url)
            .set("proto", protocols)
            .set("user-agent", "deskroost")
            .set("connect-timeout", "10")
            .set("max-time", &max_time.to_string())
            .set("max-filesize", &ANSWER_LIMIT.to_string())
            .set("write-out", "\n%{response_code} %header{retry-after}")
    }

    pub fn set(mut self, name: &str, value: &str) -> Self {
        self.bad |= value.contains('\0');
        self.config.push_str(name);
        self.config.push_str(" = \"");
        for c in value.chars() {
            match c {
                '\\' => self.config.push_str("\\\\"),
                '"' => self.config.push_str("\\\""),
                '\n' => self.config.push_str("\\n"),
                '\r' => self.config.push_str("\\r"),
                '\t' => self.config.push_str("\\t"),
                '\u{b}' => self.config.push_str("\\v"),
                c => self.config.push(c),
            }
        }
        self.config.push_str("\"\n");
        self
    }
    pub fn flag(mut self, name: &str) -> Self {
        self.config.push_str(name);
        self.config.push('\n');
        self
    }
    /// A line break here would start another header.
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.bad |= value.chars().any(char::is_control);
        self.set("header", &format!("{name}: {value}"))
    }
    pub fn json(self, body: &serde_json::Value) -> Self {
        self.header("Content-Type", "application/json")
            // Not `data`, which would read a file for a value that starts with `@`.
            .set("data-raw", &body.to_string())
    }

    pub async fn run(self) -> Result<Answer, CurlError> {
        if self.bad {
            return Err(CurlError::BadValue);
        }
        let limit = Duration::from_secs(self.max_time + 5);
        // Dropping the child ends it.
        tokio::time::timeout(limit, self.talk())
            .await
            .unwrap_or(Err(CurlError::TimedOut))
    }

    async fn talk(self) -> Result<Answer, CurlError> {
        // `-q` first: a personal .curlrc could turn on redirects or tracing.
        let mut child = Command::new("curl")
            .args(["-q", "-K", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
                tracing::error!("cannot start curl: {e}");
                CurlError::Missing
            })?;
        if let Some(mut stdin) = child.stdin.take() {
            // When curl ends early, its exit code tells why.
            let _ = stdin.write_all(self.config.as_bytes()).await;
        }
        let mut out = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            let mut stdout = stdout.take(ANSWER_LIMIT as u64 + 1024);
            let _ = stdout.read_to_end(&mut out).await;
        }
        let status = child.wait().await.map_err(|_| CurlError::Exit(-1, 0))?;
        let cut = out.iter().rposition(|b| *b == b'\n').unwrap_or(0);
        let tail = String::from_utf8_lossy(&out[cut..]).into_owned();
        let mut tail = tail.split_whitespace();
        let code = tail.next().and_then(|c| c.parse().ok()).unwrap_or(0);
        let retry_after = tail.next().and_then(|s| s.parse().ok());
        out.truncate(cut);
        match status.code() {
            Some(0) => Ok(Answer {
                status: code,
                retry_after,
                body: out,
            }),
            other => Err(CurlError::Exit(other.unwrap_or(-1), code)),
        }
    }
}
