//! GNOME's own screen and input service, the one its remote desktop uses. It belongs to the
//! logged-in user, so it needs no rights beyond theirs. Closing the connection ends everything,
//! keys that are held included.

use std::{collections::HashMap, os::fd::OwnedFd as StdFd, path::PathBuf, time::Duration};

use anyhow::{Context, bail};
use futures_util::StreamExt;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::unix::pipe,
    time::{Instant, sleep, timeout},
};
use zbus::{
    Connection, Proxy,
    proxy::SignalStream,
    zvariant::{OwnedFd, OwnedObjectPath, OwnedValue, Value},
};

use crate::{MAX_CLIPBOARD, Said, Screen};

const CAST: &str = "org.gnome.Mutter.ScreenCast";
const CONTROL: &str = "org.gnome.Mutter.RemoteDesktop";
const DISPLAYS: &str = "org.gnome.Mutter.DisplayConfig";
const SAVER: &str = "org.gnome.ScreenSaver";
/// The page knows it by these words and offers to turn the screen on.
const OFF: &str = "the screen of this PC is blank";
const LOGIN: &str = "org.freedesktop.login1";
const ANSWER: Duration = Duration::from_secs(5);
/// GNOME allows sharing a moment after the screen is on again.
const AWAKE_WITHIN: Duration = Duration::from_secs(2);
const PASTED: Duration = Duration::from_millis(300);
const QUIET: Duration = Duration::from_millis(80);
const SHIFT: u32 = 42;
const INSERT: u32 = 110;
const TEXT: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

type Props = HashMap<String, OwnedValue>;
type Names = (String, String, String, String);
type Mode = (String, i32, i32, f64, f64, Vec<f64>, Props);
type Monitor = (Names, Vec<Mode>, Props);
type Logical = (i32, i32, f64, u32, bool, Vec<Names>, Props);

pub(crate) enum Happened {
    /// A program on this PC copied text.
    Copied(String),
}

pub(crate) struct Desktop {
    pub node: u32,
    pub screen: Screen,
    pub screens: Vec<Screen>,
    control: Proxy<'static>,
    stream: OwnedObjectPath,
    closed: SignalStream<'static>,
    owner: SignalStream<'static>,
    wanted: SignalStream<'static>,
    /// What the viewer copied last.
    clip: String,
}

pub(crate) fn runtime_dir() -> PathBuf {
    // Missing when DeskRoost was started over ssh or by the system.
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(
        || format!("/run/user/{}", unsafe { libc::getuid() }).into(),
        PathBuf::from,
    )
}

async fn connect() -> anyhow::Result<Connection> {
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some() {
        return Ok(Connection::session().await?);
    }
    let address = format!("unix:path={}/bus", runtime_dir().display());
    Ok(zbus::connection::Builder::address(address.as_str())?
        .build()
        .await?)
}

async fn proxy(
    c: &Connection,
    name: &'static str,
    path: impl Into<String>,
    interface: &'static str,
) -> zbus::Result<Proxy<'static>> {
    zbus::proxy::Builder::new(c)
        .destination(name)?
        .path(path.into())?
        .interface(interface)?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
}

/// GNOME shares nothing while the screen is off. The viewer is asked before it is turned on.
async fn is_on(c: &Connection) -> anyhow::Result<()> {
    let saver = proxy(c, SAVER, "/org/gnome/ScreenSaver", SAVER).await?;
    // Not every GNOME has it, and then nothing is in the way.
    if !matches!(saver.call("GetActive", &()).await, Ok(true)) {
        return Ok(());
    }
    match locked().await {
        Ok(false) => bail!(OFF),
        Ok(true) => bail!("the screen of this PC is locked. Unlock it there first"),
        Err(e) => {
            tracing::warn!("cannot tell whether the screen is locked: {e:#}");
            bail!("the screen of this PC is off. Press a key there first");
        }
    }
}

async fn locked() -> anyhow::Result<bool> {
    let c = Connection::system().await?;
    let user = format!("/org/freedesktop/login1/user/_{}", unsafe {
        libc::getuid()
    });
    let user = proxy(&c, LOGIN, user, "org.freedesktop.login1.User").await?;
    let (_, session): (String, OwnedObjectPath) = user.get_property("Display").await?;
    let session = proxy(
        &c,
        LOGIN,
        session.as_str(),
        "org.freedesktop.login1.Session",
    )
    .await?;
    Ok(session.get_property("LockedHint").await?)
}

fn screens(monitors: &[Monitor], logical: &[Logical]) -> Vec<Screen> {
    let mut all: Vec<Screen> = logical
        .iter()
        .flat_map(|l| l.5.first().map(|names| (l, names)))
        .filter_map(|(l, names)| {
            let m = monitors.iter().find(|m| m.0 == *names)?;
            let on = |mode: &&Mode| {
                matches!(
                    mode.6.get("is-current").map(|v| &**v),
                    Some(Value::Bool(true))
                )
            };
            let mode = m.1.iter().find(on)?;
            let (w, h) = (mode.1.unsigned_abs(), mode.2.unsigned_abs());
            let name = match m.2.get("display-name").map(|v| &**v) {
                Some(Value::Str(s)) => s.to_string(),
                _ => names.0.clone(),
            };
            Some(Screen {
                id: names.0.clone(),
                name,
                // Turned by a quarter.
                width: if l.3 % 2 == 1 { h } else { w },
                height: if l.3 % 2 == 1 { w } else { h },
                primary: l.4,
            })
        })
        .collect();
    all.sort_by_key(|s| !s.primary);
    all
}

impl Desktop {
    /// The screen with this id, else the main one.
    pub async fn open(id: &str) -> anyhow::Result<Self> {
        match timeout(ANSWER, Self::try_open(id)).await {
            Ok(done) => done,
            Err(_) => bail!("the desktop of this PC does not answer"),
        }
    }

    async fn try_open(id: &str) -> anyhow::Result<Self> {
        let c = connect()
            .await
            .context("nobody is logged in to the desktop of this PC")?;
        is_on(&c).await?;
        let displays = proxy(&c, DISPLAYS, "/org/gnome/Mutter/DisplayConfig", DISPLAYS).await?;
        let (_, monitors, logical, _): (u32, Vec<Monitor>, Vec<Logical>, Props) = displays
            .call("GetCurrentState", &())
            .await
            .context("no GNOME desktop is running on this PC")?;
        let screens = screens(&monitors, &logical);
        let screen = screens.iter().find(|s| s.id == id).or(screens.first());
        let screen = screen.context("this PC has no screen that is on")?.clone();

        let all = proxy(&c, CONTROL, "/org/gnome/Mutter/RemoteDesktop", CONTROL).await?;
        let start = Instant::now();
        let path: OwnedObjectPath = loop {
            match all.call("CreateSession", &()).await {
                Ok(path) => break path,
                Err(e) if start.elapsed() > AWAKE_WITHIN => return Err(e.into()),
                Err(_) => sleep(Duration::from_millis(100)).await,
            }
        };
        let control = proxy(
            &c,
            CONTROL,
            path.as_str(),
            "org.gnome.Mutter.RemoteDesktop.Session",
        )
        .await?;
        let session: String = control.get_property("SessionId").await?;

        let all = proxy(&c, CAST, "/org/gnome/Mutter/ScreenCast", CAST).await?;
        let with = HashMap::from([("remote-desktop-session-id", Value::from(session))]);
        let path: OwnedObjectPath = all.call("CreateSession", &(with,)).await?;
        let cast = proxy(
            &c,
            CAST,
            path.as_str(),
            "org.gnome.Mutter.ScreenCast.Session",
        )
        .await?;
        // 1: the pointer is part of the picture.
        let how = HashMap::from([("cursor-mode", Value::from(1u32))]);
        let stream: OwnedObjectPath = cast
            .call("RecordMonitor", &(screen.id.as_str(), how))
            .await?;
        let video = proxy(
            &c,
            CAST,
            stream.as_str(),
            "org.gnome.Mutter.ScreenCast.Stream",
        )
        .await?;
        let mut added = video.receive_signal("PipeWireStreamAdded").await?;

        let closed = control.receive_signal("Closed").await?;
        let owner = control.receive_signal("SelectionOwnerChanged").await?;
        let wanted = control.receive_signal("SelectionTransfer").await?;
        let _: () = control.call("Start", &()).await?;
        let none: HashMap<&str, Value> = HashMap::new();
        if let Err(e) = control.call::<_, _, ()>("EnableClipboard", &(none,)).await {
            tracing::warn!("no shared clipboard: {e}");
        }
        let node = added.next().await.context("the desktop shows no picture")?;
        let node: u32 = node.body().deserialize()?;
        Ok(Self {
            node,
            screen,
            screens,
            control,
            stream,
            closed,
            owner,
            wanted,
            clip: String::new(),
        })
    }

    /// Safe to drop and call again.
    pub async fn next(&mut self) -> anyhow::Result<Happened> {
        loop {
            tokio::select! {
                _ = self.closed.next() => bail!("the desktop ended it"),
                m = self.owner.next() => {
                    let m = m.context("the desktop is gone")?;
                    let (what,): (Props,) = m.body().deserialize()?;
                    if let Some(text) = self.copied(&what).await {
                        return Ok(Happened::Copied(text));
                    }
                }
                m = self.wanted.next() => {
                    let m = m.context("the desktop is gone")?;
                    let (_, serial): (String, u32) = m.body().deserialize()?;
                    let (control, clip) = (self.control.clone(), self.clip.clone());
                    // A program that asks and never reads must not stop the picture.
                    tokio::spawn(async move { hand_over(&control, serial, &clip).await });
                }
            }
        }
    }

    async fn offer(&mut self, text: String) {
        self.clip = text;
        let offer = (HashMap::from([("mime-types", Value::from(TEXT.to_vec()))]),);
        let set = self.control.call::<_, _, ()>("SetSelection", &offer);
        if let Err(e) = set.await {
            tracing::debug!("the clipboard did not take the text: {e}");
        }
    }

    /// Hands the text to all who ask, until nobody has asked for a moment.
    async fn serve(&mut self, first: Duration) -> anyhow::Result<()> {
        let mut wait = first;
        while let Ok(Some(m)) = timeout(wait, self.wanted.next()).await {
            let (_, serial): (String, u32) = m.body().deserialize()?;
            hand_over(&self.control, serial, &self.clip).await;
            wait = QUIET;
        }
        Ok(())
    }

    /// GNOME types only what the keyboard layout has. Everything else is pasted.
    async fn paste(&mut self, text: String) -> anyhow::Result<()> {
        self.offer(text).await;
        // GNOME's clipboard manager reads every new text first.
        self.serve(QUIET).await?;
        for (code, down) in [
            (SHIFT, true),
            (INSERT, true),
            (INSERT, false),
            (SHIFT, false),
        ] {
            self.control
                .call_noreply("NotifyKeyboardKeycode", &(code, down))
                .await?;
        }
        // The program inserts the text only after it has read it.
        self.serve(PASTED).await?;
        Ok(())
    }

    async fn copied(&self, what: &Props) -> Option<String> {
        if matches!(
            what.get("session-is-owner").map(|v| &**v),
            Some(Value::Bool(true))
        ) {
            return None;
        }
        let kinds = strings(what.get("mime-types")?);
        let kind = TEXT.into_iter().find(|t| kinds.iter().any(|k| k == t))?;
        let read = async {
            let fd: OwnedFd = self.control.call("SelectionRead", &(kind,)).await?;
            let from = pipe::Receiver::from_owned_fd(StdFd::from(fd))?;
            let mut text = Vec::new();
            from.take(MAX_CLIPBOARD as u64 + 1)
                .read_to_end(&mut text)
                .await?;
            anyhow::Ok(String::from_utf8(text)?)
        };
        match timeout(Duration::from_secs(1), read).await {
            Ok(Ok(text)) if !text.is_empty() => Some(text),
            Ok(Err(e)) => {
                tracing::debug!("copied text not read: {e:#}");
                None
            }
            _ => None,
        }
    }

    pub async fn act(&mut self, what: Said) -> anyhow::Result<()> {
        let c = &self.control;
        match what {
            Said::Move { x, y } => {
                let at = |v: f64, size: u32| v.clamp(0.0, 1.0) * f64::from(size.saturating_sub(1));
                let (x, y) = (at(x, self.screen.width), at(y, self.screen.height));
                c.call_noreply("NotifyPointerMotionAbsolute", &(self.stream.as_str(), x, y))
                    .await?;
            }
            Said::Button { button, down } => {
                let Some(code) = [0x110, 0x112, 0x111, 0x113, 0x114].get(usize::from(button))
                else {
                    return Ok(());
                };
                let code: i32 = *code;
                c.call_noreply("NotifyPointerButton", &(code, down)).await?;
            }
            Said::Wheel { x, y } => {
                let ok = |v: f64| v.clamp(-500.0, 500.0);
                c.call_noreply("NotifyPointerAxis", &(ok(x), ok(y), 0u32))
                    .await?;
            }
            Said::Key { code, down } if (1..=0x2ff).contains(&code) => {
                c.call_noreply("NotifyKeyboardKeycode", &(code, down))
                    .await?;
            }
            Said::Text { text } => {
                for run in runs(&text) {
                    if !run.is_ascii() {
                        self.paste(run).await?;
                        continue;
                    }
                    for sym in run.chars().map(keysym) {
                        for down in [true, false] {
                            self.control
                                .call_noreply("NotifyKeyboardKeysym", &(sym, down))
                                .await?;
                        }
                    }
                }
            }
            Said::Clip { text } => self.offer(text).await,
            Said::Key { .. } | Said::Seen { .. } | Said::Quality { .. } => {}
        }
        Ok(())
    }
}

/// A program on this PC pastes what the viewer copied.
async fn hand_over(control: &Proxy<'_>, serial: u32, clip: &str) {
    let done = timeout(PASTED * 10, give(control, serial, clip)).await;
    let ok = matches!(done, Ok(Ok(())));
    let _ = control
        .call_noreply("SelectionWriteDone", &(serial, ok))
        .await;
}

async fn give(control: &Proxy<'_>, serial: u32, text: &str) -> anyhow::Result<()> {
    let fd: OwnedFd = control.call("SelectionWrite", &(serial,)).await?;
    let mut to = pipe::Sender::from_owned_fd(StdFd::from(fd))?;
    to.write_all(text.as_bytes()).await?;
    Ok(())
}

/// GNOME sends the list alone or inside a structure, depending on its version.
fn strings(v: &Value) -> Vec<String> {
    match v {
        Value::Str(s) => vec![s.to_string()],
        Value::Array(a) => a.iter().flat_map(strings).collect(),
        Value::Structure(s) => s.fields().iter().flat_map(strings).collect(),
        Value::Value(v) => strings(v),
        _ => vec![],
    }
}

/// Parts that are all ASCII or have none of it.
fn runs(text: &str) -> Vec<String> {
    let mut all: Vec<String> = vec![];
    for c in text.chars() {
        match all.last_mut() {
            Some(last) if last.is_ascii() == c.is_ascii() => last.push(c),
            _ => all.push(c.into()),
        }
    }
    all
}

/// The number X11 gives to an ASCII key.
fn keysym(c: char) -> u32 {
    match c {
        '\n' | '\r' => 0xff0d,
        '\t' => 0xff09,
        '\u{8}' => 0xff08,
        '\u{1b}' => 0xff1b,
        _ => c as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_characters() {
        assert_eq!([keysym('a'), keysym('\n')], [0x61, 0xff0d]);
        let all = runs("ph\u{f6}ne \u{1f44d}\u{20ac}!");
        assert_eq!(all, ["ph", "\u{f6}", "ne ", "\u{1f44d}\u{20ac}", "!"]);
        assert!(runs("").is_empty());
    }
}
