//! Shared contract between the hub, the agents and the viewers. No I/O lives here.
//!
//! Text WebSocket messages are JSON. Terminal bytes travel as binary [`Frame`]s so they never
//! wait behind metrics.

pub mod files;
pub mod git;
pub mod power;
pub mod sleep;
pub mod space;
pub mod talk;

use async_trait::async_trait;
use bytes::{BufMut, Bytes, BytesMut};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc};

/// Raised on any incompatible change. The hub refuses agents with another value.
pub const PROTOCOL: u32 = 1;

/// Raised with every new kind of question. An agent hangs up when it gets one that it cannot read, so the hub asks
/// only what [`AgentReq::since`] allows. Agents from before this number say nothing, which counts as 0.
pub const KNOWS: u32 = 2;

/// Milliseconds since the Unix epoch, UTC.
pub type Millis = i64;

macro_rules! id {
    ($(#[$m:meta])* $n:ident) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $n(pub String);
        impl std::fmt::Display for $n {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.0) }
        }
    };
}
id!(
    /// A PC, as assigned by the hub on approval.
    PcId
);
id!(
    /// tmux session id such as `$0`. Stable while the tmux server lives.
    TmuxSessionId
);
id!(
    /// tmux window id such as `@4`.
    WindowId
);
id!(
    /// tmux pane id such as `%7`.
    PaneId
);
id!(
    /// Claude Code session id (a UUID).
    ChatId
);
id!(
    /// Claude config folder, shortened for display, such as `default` or `work`.
    ProfileId
);

// ---------------------------------------------------------------- tmux

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TmuxTree {
    pub sessions: Vec<TmuxSession>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TmuxSession {
    pub id: TmuxSessionId,
    pub name: String,
    /// Clients other than DeskRoost that are attached now.
    pub other_clients: u32,
    pub windows: Vec<TmuxWindow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TmuxWindow {
    pub id: WindowId,
    pub index: u32,
    pub name: String,
    pub active: bool,
    pub cols: u16,
    pub rows: u16,
    pub panes: Vec<TmuxPane>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TmuxPane {
    pub id: PaneId,
    pub pid: u32,
    pub active: bool,
    /// Position inside the window, in cells, so splits can be drawn.
    pub left: u16,
    pub top: u16,
    pub cols: u16,
    pub rows: u16,
    pub command: String,
    pub cwd: String,
    pub title: String,
}

/// What a viewer receives for one open pane, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum PaneEvent {
    /// Clear the terminal, set this size, then write `data`. Sent first, and again after a resync.
    Snapshot {
        cols: u16,
        rows: u16,
        data: Bytes,
    },
    Output(Bytes),
    /// The pane is gone. Nothing follows.
    Closed,
}

/// An open pane. Dropping it closes only this view, never the pane.
pub struct PaneStream {
    pub events: mpsc::Receiver<PaneEvent>,
    pub input: mpsc::Sender<PaneInput>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PaneInput {
    /// Raw bytes exactly as a terminal would send them.
    Bytes(Bytes),
    /// Part of pasted text. The agent joins the parts up to `last` and pastes them as one, with
    /// paste markers when the program asked for them. Viewers cannot know that themselves.
    Paste { data: Bytes, last: bool },
    /// Ask for a fresh [`PaneEvent::Snapshot`].
    Resync,
    /// Columns and rows the viewer has for the whole window of this pane, so that tmux lays it out
    /// for that screen. `None` leaves the size to the other terminals.
    Size(Option<(u16, u16)>),
}

// ---------------------------------------------------------------- Claude

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatState {
    Running,
    /// Needs an answer from the user.
    Waiting,
    Idle,
    /// The process is alive but no hook has reported.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chat {
    /// `None` until the id can be proven, never guessed.
    pub id: Option<ChatId>,
    /// What the user or Claude Code called it.
    pub name: Option<String>,
    pub profile: ProfileId,
    pub pid: u32,
    pub pane: Option<PaneId>,
    pub cwd: String,
    pub state: ChatState,
    /// Idle, but commands that Claude started still run. Older agents do not tell.
    #[serde(default)]
    pub background: bool,
    /// Agents and background commands at work. Older PCs do not tell.
    #[serde(default)]
    pub running: usize,
    pub state_since: Option<Millis>,
    /// The last prompt of the user, also from before the chat was opened again, or the start of a new one. Older PCs do not tell.
    #[serde(default)]
    pub prompted_at: Option<Millis>,
    pub model: Option<String>,
    /// Memory of the chat and its child processes. An estimate: shared pages count once per process
    /// unless PSS is readable.
    pub rss_bytes: u64,
    /// It runs in the background of Claude Code, and no terminal shows it. Waking it opens one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detached: bool,
    /// The id it had in a terminal, before it went on in the background.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<ChatId>,
    /// `None` when it cannot sleep: it runs outside tmux, or its PC is older.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sleep: Option<sleep::Sleep>,
}

/// Kept apart on purpose: cache reads dwarf the rest, so a single total misleads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub replies: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageRow {
    /// Start of the hour.
    pub hour: Millis,
    pub profile: ProfileId,
    pub model: String,
    pub project: String,
    pub chat: ChatId,
    pub tokens: Tokens,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LimitWindow {
    pub used_percent: f64,
    pub resets_at: Millis,
}

/// As last reported by Claude Code for one profile. Each window may be missing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    pub profile: ProfileId,
    pub five_hour: Option<LimitWindow>,
    pub seven_day: Option<LimitWindow>,
    pub updated_at: Millis,
}

// ---------------------------------------------------------------- metrics

/// `None` always means "not available on this PC", never zero.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub at: Millis,
    pub cpu_percent: Option<f32>,
    pub cores_percent: Vec<f32>,
    pub load1: Option<f32>,
    pub cpu_temp_c: Option<f32>,
    pub mem_total: u64,
    pub mem_available: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    pub gpu_percent: Option<f32>,
    pub drives: Vec<DriveSample>,
    pub nets: Vec<NetSample>,
    /// Temperatures in degrees Celsius. Readings stored by the first version have none.
    #[serde(default)]
    pub temps: Vec<SensorSample>,
    /// Fans in turns per minute.
    #[serde(default)]
    pub fans: Vec<SensorSample>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SensorSample {
    pub name: String,
    pub value: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DriveSample {
    pub mount: String,
    pub device: String,
    pub fs: String,
    pub total: u64,
    /// Free for normal users.
    pub available: u64,
    pub read_bps: Option<u64>,
    pub write_bps: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetKind {
    Wifi,
    Ethernet,
    Tailscale,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetSample {
    pub name: String,
    pub kind: NetKind,
    pub up: bool,
    pub rx_bps: Option<u64>,
    pub tx_bps: Option<u64>,
    pub rx_total: u64,
    pub tx_total: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Process {
    pub pid: u32,
    pub ppid: u32,
    /// With `pid`, identifies a process even after the pid is reused.
    pub start_ticks: u64,
    pub name: String,
    /// Group shown on the Apps page.
    pub app: String,
    pub user: String,
    pub cpu_percent: f32,
    pub rss_bytes: u64,
    pub read_bps: Option<u64>,
    pub write_bps: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    Raw,
    Minute,
    Quarter,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryPage {
    pub resolution: Resolution,
    /// Oldest first. Missing time is missing: gaps are not filled.
    pub samples: Vec<Sample>,
}

// ---------------------------------------------------------------- agent API

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum AgentReq {
    Tmux,
    Chats,
    Usage {
        from: Millis,
        to: Millis,
    },
    Limits,
    Sample,
    Processes,
    History {
        from: Millis,
        to: Millis,
    },
    /// Top processes stored nearest to a moment.
    ProcessesAt {
        at: Millis,
    },
    /// A new window in `folder`, or in the folder of `beside`. No tmux client changes what it shows.
    NewWindow {
        session: TmuxSessionId,
        beside: PaneId,
        /// Written as in [`files`].
        folder: Option<String>,
    },
    /// A tmux session of its own. Starts tmux when it does not run. `beside` as in `NewShell`.
    NewSession {
        beside: Option<PaneId>,
        folder: Option<String>,
    },
    /// A normal terminal: the user's shell without tmux. It opens in `folder`, else in the folder of
    /// `beside`, else in the home folder.
    NewShell {
        beside: Option<PaneId>,
        folder: Option<String>,
    },
    /// A new pane below or to the right of `pane`, in its folder. The active pane stays active.
    SplitPane {
        pane: PaneId,
        below: bool,
    },
    /// Puts a window right before or after another one of its session. Everybody goes on seeing what they see.
    MoveWindow {
        window: WindowId,
        beside: WindowId,
        after: bool,
    },
    /// Ends every program in the window.
    CloseWindow {
        window: WindowId,
    },
    ClosePane {
        pane: PaneId,
    },
    /// `start_ticks` guards against a pid that now belongs to another program.
    EndProcess {
        pid: u32,
        start_ticks: u64,
        force: bool,
    },
    Files(files::Req),
    Space(space::Req),
    Power(power::Req),
    Talk(talk::Req),
    Git(git::Req),
    Sleep(sleep::Req),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", content = "data", rename_all = "snake_case")]
pub enum AgentReply {
    Tmux(TmuxTree),
    Chats(Vec<Chat>),
    Usage(Vec<UsageRow>),
    Limits(Vec<Limits>),
    Sample(Sample),
    Processes(Vec<Process>),
    History(HistoryPage),
    ProcessesAt {
        at: Option<Millis>,
        processes: Vec<Process>,
    },
    /// Answers everything that opens a terminal.
    Created(PaneId),
    Done,
    Files(files::Reply),
    Space(space::Reply),
    Power(power::Reply),
    Talk(talk::Reply),
    Git(git::Reply),
    Sleep(sleep::Reply),
}

/// Pushed without being asked, only when something changed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
pub enum AgentEvent {
    Tmux(TmuxTree),
    Chats(Vec<Chat>),
    Limits(Vec<Limits>),
    Sample(Sample),
    Files(files::State),
    Space(space::State),
    Power(power::State),
}

impl AgentEvent {
    pub const KINDS: usize = 7;
    /// Of two waiting events of one kind only the newer is sent.
    pub fn kind(&self) -> u8 {
        match self {
            Self::Tmux(_) => 0,
            Self::Chats(_) => 1,
            Self::Limits(_) => 2,
            Self::Sample(_) => 3,
            Self::Files(_) => 4,
            Self::Space(_) => 5,
            Self::Power(_) => 6,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "code", content = "message", rename_all = "snake_case")]
pub enum ApiError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("not available: {0}")]
    Unavailable(String),
    #[error("bad request: {0}")]
    BadRequest(String),
    #[error("this PC is offline")]
    Offline,
    /// Details go to the log, not to the viewer.
    #[error("internal error")]
    Internal,
}

/// Everything the hub link needs from a PC. The `deskroost` program implements it over the other crates;
/// hub tests use a fake.
#[async_trait]
pub trait AgentBackend: Send + Sync + 'static {
    async fn request(&self, req: AgentReq) -> Result<AgentReply, ApiError>;
    async fn open_pane(&self, pane: PaneId) -> Result<PaneStream, ApiError>;
    fn events(&self) -> broadcast::Receiver<AgentEvent>;
    /// True while at least one viewer looks at this PC, so collectors can slow down otherwise.
    fn set_watched(&self, watched: bool);
}

/// Every approved PC, for parts that run beside the hub: alerts and file transfer.
#[async_trait]
pub trait Pcs: Send + Sync + 'static {
    fn pcs(&self) -> Vec<PcInfo>;
    async fn request(&self, pc: &PcId, req: AgentReq) -> Result<AgentReply, ApiError>;
}

impl AgentReq {
    /// The first [`KNOWS`] with this question.
    pub fn since(&self) -> u32 {
        match self {
            Self::Git(_) => 1,
            Self::Sleep(_) => 2,
            _ => 0,
        }
    }
}

// ---------------------------------------------------------------- hub <-> agent (JSON text)

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentToHub {
    /// First message. The key itself is sent in the HTTP `Authorization` header of the upgrade.
    Hello {
        protocol: u32,
        version: String,
        hostname: String,
        os: String,
        /// Its [`KNOWS`].
        #[serde(default)]
        knows: u32,
    },
    Reply {
        id: u64,
        result: Result<AgentReply, ApiError>,
    },
    Opened {
        stream: u32,
        result: Result<(), ApiError>,
    },
    Event {
        event: AgentEvent,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HubToAgent {
    Request {
        id: u64,
        req: AgentReq,
    },
    /// `stream` is chosen by the hub and unique on this link.
    Open {
        stream: u32,
        pane: PaneId,
    },
    Close {
        stream: u32,
    },
    Watched {
        watched: bool,
    },
}

// ---------------------------------------------------------------- viewer <-> hub (JSON text)

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PcInfo {
    pub id: PcId,
    pub name: String,
    pub os: String,
    pub online: bool,
    pub last_seen: Option<Millis>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ViewerToHub {
    /// The PC on screen. Its events follow until another is chosen.
    Watch {
        pc: Option<PcId>,
    },
    Request {
        id: u64,
        pc: PcId,
        req: AgentReq,
    },
    /// `stream` is chosen by the viewer and unique on its connection. The hub maps it.
    Open {
        stream: u32,
        pc: PcId,
        pane: PaneId,
    },
    Close {
        stream: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HubToViewer {
    /// Sent first and whenever a PC changes.
    Pcs {
        pcs: Vec<PcInfo>,
    },
    Reply {
        id: u64,
        result: Result<AgentReply, ApiError>,
    },
    Opened {
        stream: u32,
        result: Result<(), ApiError>,
    },
    Event {
        pc: PcId,
        event: AgentEvent,
    },
}

// ---------------------------------------------------------------- binary frames, both links

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub stream: u32,
    pub body: FrameBody,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FrameBody {
    /// Towards the agent.
    Input(Bytes),
    /// See [`PaneInput::Paste`].
    Paste {
        last: bool,
        data: Bytes,
    },
    Resync,
    /// See [`PaneInput::Size`]. No columns and rows on the wire mean `None`.
    Size(Option<(u16, u16)>),
    /// Towards the viewer.
    Output(Bytes),
    Snapshot {
        cols: u16,
        rows: u16,
        data: Bytes,
    },
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("malformed terminal frame")]
pub struct BadFrame;

impl Frame {
    /// Layout: stream (u32, big endian), kind (u8), then the body.
    pub fn encode(&self) -> Bytes {
        let mut b = BytesMut::with_capacity(16);
        b.put_u32(self.stream);
        match &self.body {
            FrameBody::Input(d) => {
                b.put_u8(1);
                b.put_slice(d);
            }
            FrameBody::Resync => b.put_u8(2),
            FrameBody::Output(d) => {
                b.put_u8(3);
                b.put_slice(d);
            }
            FrameBody::Snapshot { cols, rows, data } => {
                b.put_u8(4);
                b.put_u16(*cols);
                b.put_u16(*rows);
                b.put_slice(data);
            }
            FrameBody::Paste { last, data } => {
                b.put_u8(6);
                b.put_u8(u8::from(*last));
                b.put_slice(data);
            }
            FrameBody::Closed => b.put_u8(5),
            FrameBody::Size(size) => {
                b.put_u8(7);
                if let Some((cols, rows)) = size {
                    b.put_u16(*cols);
                    b.put_u16(*rows);
                }
            }
        }
        b.freeze()
    }

    pub fn decode(raw: Bytes) -> Result<Self, BadFrame> {
        let head = raw.get(..5).ok_or(BadFrame)?;
        let stream = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let kind = head[4];
        let rest = raw.slice(5..);
        let body = match kind {
            1 => FrameBody::Input(rest),
            3 => FrameBody::Output(rest),
            4 => {
                let s = rest.get(..4).ok_or(BadFrame)?;
                FrameBody::Snapshot {
                    cols: u16::from_be_bytes([s[0], s[1]]),
                    rows: u16::from_be_bytes([s[2], s[3]]),
                    data: rest.slice(4..),
                }
            }
            6 => FrameBody::Paste {
                last: match rest.first() {
                    Some(0) => false,
                    Some(1) => true,
                    _ => return Err(BadFrame),
                },
                data: rest.slice(1..),
            },
            2 if rest.is_empty() => FrameBody::Resync,
            5 if rest.is_empty() => FrameBody::Closed,
            7 => FrameBody::Size(match rest[..] {
                [] => None,
                [a, b, c, d] => Some((u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d]))),
                _ => return Err(BadFrame),
            }),
            _ => return Err(BadFrame),
        };
        Ok(Self { stream, body })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn frames_round_trip() {
        let d = Bytes::from_static(b"\x1b[31m\xff\x00");
        for body in [
            FrameBody::Input(d.clone()),
            FrameBody::Paste {
                last: true,
                data: d.clone(),
            },
            FrameBody::Resync,
            FrameBody::Output(d.clone()),
            FrameBody::Snapshot {
                cols: 157,
                rows: 44,
                data: d,
            },
            FrameBody::Closed,
            FrameBody::Size(Some((157, 44))),
            FrameBody::Size(None),
        ] {
            let f = Frame {
                stream: 70_000,
                body,
            };
            assert_eq!(Frame::decode(f.encode()).unwrap(), f);
        }
    }

    #[test]
    fn bad_frames_are_refused() {
        for raw in [
            &b""[..],
            b"\0\0\0\x01",
            b"\0\0\0\x01\x09",
            b"\0\0\0\x01\x04\0",
            b"\0\0\0\x01\x05x",
            b"\0\0\0\x01\x06",
            b"\0\0\0\x01\x06\x02",
        ] {
            assert_eq!(Frame::decode(Bytes::copy_from_slice(raw)), Err(BadFrame));
        }
    }

    #[test]
    fn json_shape_is_stable() {
        let m = HubToViewer::Reply {
            id: 1,
            result: Err(ApiError::Offline),
        };
        assert_eq!(
            serde_json::to_string(&m).unwrap(),
            r#"{"type":"reply","id":1,"result":{"Err":{"code":"offline"}}}"#
        );
        let m: ViewerToHub = serde_json::from_str(
            r#"{"type":"request","id":2,"pc":"a","req":{"op":"usage","from":1,"to":2}}"#,
        )
        .unwrap();
        assert_eq!(
            m,
            ViewerToHub::Request {
                id: 2,
                pc: PcId("a".into()),
                req: AgentReq::Usage { from: 1, to: 2 }
            }
        );
    }

    #[test]
    fn chats_of_older_agents_are_read() {
        let old = r#"{"id":null,"name":null,"profile":"work","pid":1,"pane":null,"cwd":"/","state":"idle","state_since":null,"model":null,"rss_bytes":0}"#;
        assert!(!serde_json::from_str::<Chat>(old).unwrap().background);
    }

    /// What the web app's own tests decode. After a wanted change run with `UPDATE_SAMPLES=1`.
    #[test]
    fn samples_for_the_web_app_are_current() {
        let reply = |r: AgentReply| HubToViewer::Reply {
            id: 1,
            result: Ok(r),
        };
        let pane = || PaneId("%1".into());
        let profile = || ProfileId("work".into());
        let tree = TmuxTree {
            sessions: vec![TmuxSession {
                id: TmuxSessionId("$0".into()),
                name: "main".into(),
                other_clients: 1,
                windows: vec![TmuxWindow {
                    id: WindowId("@0".into()),
                    index: 1,
                    name: "api".into(),
                    active: true,
                    cols: 120,
                    rows: 40,
                    panes: vec![TmuxPane {
                        id: pane(),
                        pid: 42,
                        active: true,
                        left: 0,
                        top: 0,
                        cols: 120,
                        rows: 40,
                        command: "claude".into(),
                        cwd: "/srv/api".into(),
                        title: "api".into(),
                    }],
                }],
            }],
        };
        let chats = vec![Chat {
            id: None,
            name: Some("works".into()),
            profile: profile(),
            pid: 42,
            pane: Some(pane()),
            cwd: "/srv/api".into(),
            state: ChatState::Unknown,
            background: false,
            running: 2,
            state_since: None,
            prompted_at: None,
            model: Some("claude-opus-5-6".into()),
            rss_bytes: 1 << 29,
            detached: false,
            was: None,
            sleep: None,
        }];
        let window = |used_percent| LimitWindow {
            used_percent,
            resets_at: 9,
        };
        let limits = vec![Limits {
            profile: profile(),
            five_hour: Some(window(12.5)),
            seven_day: None,
            updated_at: 1,
        }];
        let sample = Sample {
            at: 1,
            cpu_percent: Some(12.5),
            cores_percent: vec![12.5],
            mem_total: 1 << 34,
            mem_available: 1 << 33,
            drives: vec![DriveSample {
                mount: "/".into(),
                device: "sda1".into(),
                fs: "ext4".into(),
                total: 100,
                available: 40,
                read_bps: Some(1),
                write_bps: None,
            }],
            nets: vec![NetSample {
                name: "wlan0".into(),
                kind: NetKind::Wifi,
                up: true,
                rx_bps: Some(1),
                tx_bps: None,
                rx_total: 5,
                tx_total: 6,
            }],
            temps: vec![SensorSample {
                name: "Processor".into(),
                value: 61.0,
            }],
            ..Sample::default()
        };
        let process = Process {
            pid: 1,
            ppid: 0,
            start_ticks: 7,
            name: "node".into(),
            app: "Node".into(),
            user: "me".into(),
            cpu_percent: 150.5,
            rss_bytes: 4096,
            read_bps: None,
            write_bps: Some(0),
        };
        let usage = UsageRow {
            hour: 3_600_000,
            profile: profile(),
            model: "claude-opus-5-6".into(),
            project: "/srv/api".into(),
            chat: ChatId("c".into()),
            tokens: Tokens {
                input: 1,
                output: 2,
                cache_read: 3,
                cache_write: 4,
                replies: 5,
            },
        };
        let pc = || PcId("a".into());
        let event = |event| HubToViewer::Event { pc: pc(), event };
        let messages = vec![
            HubToViewer::Pcs {
                pcs: vec![PcInfo {
                    id: pc(),
                    name: "lark".into(),
                    os: "Ubuntu".into(),
                    online: true,
                    last_seen: None,
                }],
            },
            reply(AgentReply::Tmux(tree.clone())),
            reply(AgentReply::Chats(chats.clone())),
            reply(AgentReply::Usage(vec![usage])),
            reply(AgentReply::Limits(limits.clone())),
            reply(AgentReply::Sample(sample.clone())),
            reply(AgentReply::Processes(vec![process.clone()])),
            reply(AgentReply::History(HistoryPage {
                resolution: Resolution::Quarter,
                samples: vec![sample.clone()],
            })),
            reply(AgentReply::ProcessesAt {
                at: Some(1),
                processes: vec![process],
            }),
            reply(AgentReply::Created(pane())),
            HubToViewer::Reply {
                id: 2,
                result: Err(ApiError::NotFound("pane %9".into())),
            },
            HubToViewer::Opened {
                stream: 3,
                result: Ok(()),
            },
            HubToViewer::Opened {
                stream: 3,
                result: Err(ApiError::Offline),
            },
            event(AgentEvent::Tmux(tree)),
            event(AgentEvent::Chats(chats)),
            event(AgentEvent::Limits(limits)),
            event(AgentEvent::Sample(sample)),
            reply(AgentReply::Done),
            reply(AgentReply::Files(files::Reply::Done)),
            event(AgentEvent::Power(power::State::default())),
        ];
        let requests = [
            AgentReq::Tmux,
            AgentReq::Usage { from: 1, to: 2 },
            AgentReq::ProcessesAt { at: 1 },
            AgentReq::NewWindow {
                session: TmuxSessionId("$0".into()),
                beside: pane(),
                folder: None,
            },
            AgentReq::NewSession {
                beside: Some(pane()),
                folder: None,
            },
            AgentReq::NewShell {
                beside: None,
                folder: Some("/home".into()),
            },
            AgentReq::SplitPane {
                pane: pane(),
                below: true,
            },
            AgentReq::MoveWindow {
                window: WindowId("@0".into()),
                beside: WindowId("@1".into()),
                after: true,
            },
            AgentReq::CloseWindow {
                window: WindowId("@0".into()),
            },
            AgentReq::ClosePane { pane: pane() },
            AgentReq::EndProcess {
                pid: 1,
                start_ticks: 2,
                force: false,
            },
            AgentReq::Files(files::Req::State),
            AgentReq::Git(git::Req::Diff {
                folder: "/home".into(),
                path: "a/b".into(),
                from: None,
            }),
        ]
        .map(|req| ViewerToHub::Request {
            id: 1,
            pc: pc(),
            req,
        });
        let data = Bytes::from_static(b"\x1b[31m\xff");
        let frames: Vec<Vec<u8>> = [
            FrameBody::Input(data.clone()),
            FrameBody::Paste {
                last: true,
                data: data.clone(),
            },
            FrameBody::Resync,
            FrameBody::Output(data.clone()),
            FrameBody::Snapshot {
                cols: 157,
                rows: 44,
                data,
            },
            FrameBody::Closed,
            FrameBody::Size(Some((157, 44))),
            FrameBody::Size(None),
        ]
        .map(|body| {
            let f = Frame {
                stream: 70_000,
                body,
            };
            f.encode().to_vec()
        })
        .into();
        let samples = serde_json::json!({
            "messages": messages, "requests": requests, "frames": frames,
        });
        let text = serde_json::to_string_pretty(&samples).unwrap() + "\n";
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/samples.json");
        if std::env::var_os("UPDATE_SAMPLES").is_some() {
            std::fs::write(file, &text).unwrap();
        }
        assert!(
            std::fs::read_to_string(file).unwrap() == text,
            "samples.json is out of date"
        );
    }
}
