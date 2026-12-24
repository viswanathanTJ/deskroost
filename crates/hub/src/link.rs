//! The agent's end: connects out to the hub and serves it from an [`AgentBackend`].

use std::{
    collections::HashMap,
    fs::{DirBuilder, File, OpenOptions, hard_link, remove_file},
    future::Future,
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use bytes::Bytes;
use deskroost_proto::{
    AgentBackend, AgentEvent, AgentReply, AgentReq, AgentToHub, ApiError, Frame, FrameBody,
    HubToAgent, KNOWS, PROTOCOL, PaneEvent, PaneId, PaneInput, PaneStream,
};
use futures_util::{SinkExt, Stream, StreamExt};
use rand::Rng;
use tokio::{
    net::TcpStream,
    sync::{Semaphore, broadcast, mpsc, watch},
    task::{AbortHandle, JoinSet},
    time::{Instant, sleep, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, client_async_tls_with_config,
    tungstenite::{
        self, Message,
        client::IntoClientRequest,
        http::{HeaderValue, Uri, header},
        protocol::{CloseFrame, WebSocketConfig},
    },
};

use crate::{
    agent::{MAX_MESSAGE, REFUSAL_HEADER},
    closing::Close,
    lanes::{Lanes, Limits, Slot, Wire, WriteTiming, write_task},
    routing::json,
    secret::{Secret, random_id},
    socket::{self, Io, own_uid},
    squeeze::{self, Packer, Unpacked, Unpacker},
    web::{AGENT_PATH, SOCKET_HOST},
};

#[derive(Debug, Clone)]
pub struct LinkConfig {
    pub hub: HubTarget,
    /// Created with mode 0600 when missing.
    pub key_path: PathBuf,
    /// Follow it to show the matching code. The code is also logged.
    pub status: Option<watch::Sender<LinkStatus>>,
}

/// There is no way to name a plain TCP port: any account on this PC could wait there for the key
/// and then use the terminals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubTarget {
    /// [`crate::HubConfig::socket`] of the hub on this PC. Used only when this same user listens.
    Socket(PathBuf),
    Https(HttpsUrl),
}

/// The address of a hub on another PC. Its certificate is checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpsUrl {
    /// `wss://…/ws/agent`
    agent: Uri,
    /// Host and port to connect to.
    address: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkStatus {
    Connecting,
    /// The hub waits for the user to approve this PC. The hub shows the same code.
    Pending {
        code: String,
    },
    Online,
    /// Will try again.
    Offline {
        reason: String,
    },
}

/// Trying again cannot help with these. Everything else is retried.
#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("hub address: {0}")]
    BadUrl(String),
    #[error("key file {path}: {problem}")]
    Key { path: PathBuf, problem: String },
    #[error("this PC was revoked on the hub; delete its key file to enrol it again")]
    Revoked,
    #[error("another agent connected with the same key")]
    Replaced,
    #[error("this program was built without a TLS provider, so https hubs cannot be reached")]
    NoTls,
}

const MAX_BACKOFF: Duration = Duration::from_secs(15);
const FIRST_BACKOFF: Duration = Duration::from_millis(500);
/// A link that lived this long was fine, so the next try comes soon.
const STABLE: Duration = Duration::from_secs(30);
const PENDING_RETRY: Duration = Duration::from_secs(4);
const CONNECT_WITHIN: Duration = Duration::from_secs(15);
/// Terminals wait while one message is on its way, and a message that takes longer than the stall
/// limit ends the link. This size still passes at about 1 Mbit/s.
pub(crate) const MAX_ANSWER: usize = 2 << 20;
const MAX_STREAMS: usize = 256;
const MAX_REQUESTS: usize = 128;
/// Input one pane may leave unread. Beyond it the stream is closed, which the viewer sees.
const MAX_INPUT_BYTES: usize = 4 << 20;
const MAX_INPUT_MESSAGES: usize = 4096;

#[derive(Debug, Clone, Copy)]
pub(crate) struct LinkTiming {
    pub ping_every: Duration,
    pub dead_after: Duration,
    pub stall: Duration,
    pub pending_retry: Duration,
    /// Who must listen on the hub's socket.
    pub hub_uid: u32,
    /// Offers compression to a hub on this PC as well.
    pub squeeze: bool,
}

impl Default for LinkTiming {
    fn default() -> Self {
        Self {
            ping_every: Duration::from_secs(10),
            dead_after: Duration::from_secs(25),
            stall: Duration::from_secs(15),
            pending_retry: PENDING_RETRY,
            hub_uid: own_uid(),
            squeeze: false,
        }
    }
}

/// Returns `Ok` after `shutdown`, and an error only when trying again is pointless.
pub async fn run(
    cfg: LinkConfig,
    backend: Arc<dyn AgentBackend>,
    shutdown: impl Future<Output = ()> + Send,
) -> Result<(), LinkError> {
    run_timed(cfg, backend, shutdown, LinkTiming::default()).await
}

pub(crate) async fn run_timed(
    cfg: LinkConfig,
    backend: Arc<dyn AgentBackend>,
    shutdown: impl Future<Output = ()> + Send,
    timing: LinkTiming,
) -> Result<(), LinkError> {
    let key = load_or_create_key(&cfg.key_path)?;
    let agent = Agent {
        hub: cfg.hub,
        key,
        backend,
        timing,
        status: cfg.status,
    };
    let stop = watch::Sender::new(false);
    let work = agent.keep_connected(stop.subscribe());
    tokio::pin!(work, shutdown);
    tokio::select! {
        r = &mut work => return r,
        () = &mut shutdown => {}
    }
    stop.send_replace(true);
    // Leaves time for the close message.
    let _ = timeout(Duration::from_secs(2), work).await;
    Ok(())
}

// ---------------------------------------------------------------- address and key

impl HttpsUrl {
    /// `https://host` or `https://host:port`; `wss://` means the same.
    pub fn parse(raw: &str) -> Result<Self, LinkError> {
        let bad = |why: &str| LinkError::BadUrl(format!("{raw:?}: {why}"));
        let uri: Uri = raw.trim().parse().map_err(|_| bad("not an address"))?;
        let authority = uri
            .authority()
            .filter(|a| !a.host().is_empty())
            .ok_or_else(|| bad("no host"))?;
        if authority.as_str().contains('@')
            || uri.query().is_some()
            || !matches!(uri.path(), "" | "/")
        {
            return Err(bad("only scheme, host and port are allowed"));
        }
        if !matches!(uri.scheme_str(), Some("https" | "wss")) {
            return Err(bad(
                "must start with https://; use the socket for a hub on this PC",
            ));
        }
        Ok(Self {
            agent: format!("wss://{authority}{AGENT_PATH}")
                .parse()
                .map_err(|_| bad("not an address"))?,
            address: format!(
                "{}:{}",
                authority.host(),
                authority.port_u16().unwrap_or(443)
            ),
        })
    }
}

fn load_or_create_key(path: &Path) -> Result<Secret, LinkError> {
    let problem = |problem: String| LinkError::Key {
        path: path.to_owned(),
        problem,
    };
    match read_key(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            create_key(path).map_err(|e| problem(e.to_string()))?;
            // Read back: another agent may have created it at the same moment.
            read_key(path)
        }
        other => other,
    }
    .map_err(|e| problem(e.to_string()))
}

fn read_key(path: &Path) -> io::Result<Secret> {
    let file = File::open(path)?;
    if file.metadata()?.permissions().mode() & 0o077 != 0 {
        return Err(io::Error::other(
            "other users can read it; set its mode to 0600",
        ));
    }
    let mut text = String::new();
    file.take(100).read_to_string(&mut text)?;
    Secret::from_hex(text.trim()).ok_or_else(|| io::Error::other("does not hold a key"))
}

/// Written aside and linked into place, so a half-written key can never be read.
fn create_key(path: &Path) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    if !dir.as_os_str().is_empty() {
        DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    }
    let aside = path.with_extension(format!("new-{}", random_id()));
    let written = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&aside)?;
        file.write_all(Secret::random().to_hex().as_bytes())?;
        file.sync_all()?;
        match hard_link(&aside, path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            r => r,
        }
    })();
    let removed = remove_file(&aside);
    written.and(removed)
}

// ---------------------------------------------------------------- connecting

type Socket = WebSocketStream<MaybeTlsStream<Box<dyn Io>>>;

struct Agent {
    hub: HubTarget,
    key: Secret,
    backend: Arc<dyn AgentBackend>,
    timing: LinkTiming,
    status: Option<watch::Sender<LinkStatus>>,
}

enum End {
    Stopped,
    Fatal(LinkError),
    Pending(String),
    /// Try again.
    Lost(String),
}

/// Half fixed, half random, so many PCs do not return in the same moment after a hub restart.
fn backoff(failures: u32) -> Duration {
    let full = FIRST_BACKOFF
        .saturating_mul(1 << failures.min(10))
        .min(MAX_BACKOFF);
    full.mul_f64(rand::thread_rng().gen_range(0.5..=1.0))
}

impl Agent {
    fn report(&self, status: LinkStatus) {
        if let Some(tx) = &self.status {
            tx.send_if_modified(|old| {
                let changed = *old != status;
                *old = status;
                changed
            });
        }
    }

    async fn keep_connected(&self, mut stop: watch::Receiver<bool>) -> Result<(), LinkError> {
        let mut failures = 0;
        let mut last_logged = String::new();
        loop {
            self.report(LinkStatus::Connecting);
            let started = Instant::now();
            let socket = tokio::select! {
                biased;
                _ = stop.wait_for(|s| *s) => Err(End::Stopped),
                socket = self.connect() => socket,
            };
            let end = match socket {
                Ok((socket, small)) => self.serve(socket, small, &mut stop).await,
                Err(end) => end,
            };
            if started.elapsed() >= STABLE {
                failures = 0;
            }
            let (log, delay) = match end {
                End::Stopped => return Ok(()),
                End::Fatal(e) => return Err(e),
                End::Pending(code) => {
                    self.report(LinkStatus::Pending { code: code.clone() });
                    failures = 0;
                    let wait = self.timing.pending_retry;
                    (
                        format!("waiting for approval on the hub, code {code}"),
                        wait,
                    )
                }
                End::Lost(reason) => {
                    self.report(LinkStatus::Offline {
                        reason: reason.clone(),
                    });
                    let wait = backoff(failures);
                    failures = failures.saturating_add(1);
                    (format!("no link to the hub: {reason}"), wait)
                }
            };
            if log != last_logged {
                tracing::info!("{log}");
                last_logged = log;
            }
            tokio::select! {
                _ = stop.wait_for(|s| *s) => return Ok(()),
                () = sleep(delay) => {}
            }
        }
    }

    /// Also says whether the hub agreed to compress.
    async fn connect(&self) -> Result<(Socket, bool), End> {
        let lost = |e: &dyn std::fmt::Display| End::Lost(e.to_string());
        let mut request = match &self.hub {
            HubTarget::Socket(_) => format!("ws://{SOCKET_HOST}{AGENT_PATH}").into_client_request(),
            HubTarget::Https(url) => url.agent.clone().into_client_request(),
        }
        .map_err(|e| lost(&e))?;
        let mut bearer = HeaderValue::from_str(&format!("Bearer {}", self.key.to_hex()))
            .map_err(|e| lost(&e))?;
        bearer.set_sensitive(true);
        request.headers_mut().insert(header::AUTHORIZATION, bearer);
        // Nothing is gained on the way to a hub on this PC.
        if matches!(self.hub, HubTarget::Https(_)) || self.timing.squeeze {
            let version = HeaderValue::from_static(squeeze::VERSION);
            request.headers_mut().insert(squeeze::HEADER, version);
        }
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE))
            .read_buffer_size(16 * 1024);
        // Its own task: rustls panics when the program has no TLS provider, and that must not take
        // the agent down.
        let mut task = JoinSet::new();
        let (hub, hub_uid) = (self.hub.clone(), self.timing.hub_uid);
        task.spawn(async move {
            let stream: Box<dyn Io> = match &hub {
                HubTarget::Socket(path) => Box::new(socket::connect(path, hub_uid).await?),
                HubTarget::Https(url) => {
                    let tcp = TcpStream::connect(&url.address).await?;
                    tcp.set_nodelay(true)?;
                    Box::new(tcp)
                }
            };
            client_async_tls_with_config(request, stream, Some(config), None).await
        });
        match timeout(CONNECT_WITHIN, task.join_next()).await {
            Err(_) => Err(End::Lost("no answer".into())),
            Ok(Some(Ok(Ok((socket, res))))) => {
                let agreed = res.headers().get(squeeze::HEADER);
                Ok((socket, agreed.is_some_and(|v| v == squeeze::VERSION)))
            }
            Ok(Some(Ok(Err(tungstenite::Error::Http(res))))) => {
                let refusal = res.headers().get(REFUSAL_HEADER);
                if refusal.is_some_and(|r| r == "revoked") {
                    return Err(End::Fatal(LinkError::Revoked));
                }
                Err(End::Lost(format!("the hub answered {}", res.status())))
            }
            Ok(Some(Ok(Err(e)))) => Err(lost(&e)),
            Ok(Some(Err(_)) | None) => Err(End::Fatal(LinkError::NoTls)),
        }
    }

    async fn serve(&self, socket: Socket, small: bool, stop: &mut watch::Receiver<bool>) -> End {
        let (mut sink, stream) = socket.split();
        let mut unpacker = small.then(|| Unpacker::new(MAX_MESSAGE));
        let mut stream = stream.map(move |m| match (m, &mut unpacker) {
            (Ok(Message::Binary(b)), Some(u)) => {
                plain(u, &b).map_err(|e| tungstenite::Error::Io(io::Error::other(e)))
            }
            (m, _) => m,
        });
        let mut packer = small.then(Packer::new);
        let mut message = move |wire| {
            message(match &mut packer {
                Some(p) => p.pack(wire),
                None => wire,
            })
        };
        let hello = json(&AgentToHub::Hello {
            protocol: PROTOCOL,
            version: env!("CARGO_PKG_VERSION").into(),
            hostname: read_line("/proc/sys/kernel/hostname"),
            os: os_name(),
            knows: KNOWS,
        });
        let greeting = sink.send(message(Wire::Text(hello)));
        match timeout(self.timing.stall, greeting).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return End::Lost(e.to_string()),
            Err(_) => return End::Lost("no answer".into()),
        }
        let lanes = Arc::new(Lanes::new(Limits {
            stream: 256 * 1024,
            // Each stream waits by itself, so there is no common limit.
            terminal: usize::MAX,
            json: MAX_MESSAGE,
        }));
        let (watched_tx, watched) = watch::channel(false);
        let t = self.timing;
        let writer = tokio::spawn(write_task(
            lanes.clone(),
            sink,
            message,
            WriteTiming {
                ping_every: t.ping_every,
                stall: t.stall,
            },
            |_| (),
        ));
        let mut session = Session {
            agent: self,
            lanes: lanes.clone(),
            panes: HashMap::new(),
            jobs: JoinSet::new(),
            places: Arc::new(Semaphore::new(MAX_REQUESTS)),
            watched: watched_tx,
        };
        let events = forward_events(self.backend.clone(), lanes.clone(), watched);
        session.jobs.spawn(events);
        let end = tokio::select! {
            biased;
            _ = stop.wait_for(|s| *s) => End::Stopped,
            why = lanes.closed() => End::Lost(why.reason().into_owned()),
            end = session.read_all(&mut stream) => end,
        };
        lanes.close(if matches!(end, End::Stopped) {
            Close::GoingAway
        } else {
            Close::Lost
        });
        // Ends every pane view and tells the collectors to slow down before anything can wait.
        drop(session);
        let _ = writer.await;
        end
    }
}

fn plain(unpacker: &mut Unpacker, packed: &[u8]) -> Result<Message, squeeze::Unreadable> {
    Ok(match unpacker.unpack(packed)? {
        Unpacked::Text(b) => {
            Message::Text(tungstenite::Utf8Bytes::try_from(b).map_err(|_| squeeze::Unreadable)?)
        }
        Unpacked::Binary(b) => Message::Binary(b),
    })
}

fn message(wire: Wire) -> Message {
    match wire {
        Wire::Text(b) => Message::Text(tungstenite::Utf8Bytes::try_from(b).unwrap_or_default()),
        Wire::Binary(b) => Message::Binary(b),
        Wire::Ping => Message::Ping(Bytes::new()),
        Wire::Close(why) => Message::Close(Some(CloseFrame {
            code: why.code().into(),
            reason: why.reason().as_ref().into(),
        })),
    }
}

fn read_line(path: &str) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines().next().unwrap_or_default().trim().to_owned()
}

fn os_name() -> String {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    release
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME="))
        .map_or_else(
            || std::env::consts::OS.to_owned(),
            |n| n.trim_matches('"').to_owned(),
        )
}

// ---------------------------------------------------------------- one connection

struct Session<'a> {
    agent: &'a Agent,
    lanes: Arc<Lanes>,
    panes: HashMap<u32, Pane>,
    jobs: JoinSet<()>,
    places: Arc<Semaphore>,
    watched: watch::Sender<bool>,
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        // Also when the caller drops `run`: the writer is a task of its own and would keep a link
        // alive that nobody serves.
        self.lanes.close(Close::Lost);
        if *self.watched.borrow() {
            self.agent.backend.set_watched(false);
        }
    }
}

/// An open or opening pane. Dropping it ends the view.
struct Pane {
    task: AbortHandle,
    input: mpsc::Sender<PaneInput>,
    waiting: Arc<AtomicUsize>,
}

impl Drop for Pane {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn weight(input: &PaneInput) -> usize {
    match input {
        PaneInput::Bytes(b) | PaneInput::Paste { data: b, .. } => b.len(),
        PaneInput::Resync | PaneInput::Size(_) => 0,
    }
}

impl Session<'_> {
    async fn read_all(
        &mut self,
        stream: &mut (impl Stream<Item = tungstenite::Result<Message>> + Unpin),
    ) -> End {
        let mut accepted = false;
        loop {
            let message = match timeout(self.agent.timing.dead_after, stream.next()).await {
                Err(_) => return End::Lost("the hub went silent".into()),
                Ok(None) => return End::Lost("the connection ended".into()),
                Ok(Some(Err(e))) => return End::Lost(e.to_string()),
                Ok(Some(Ok(m))) => m,
            };
            // Finished jobs would otherwise pile up in the set.
            while self.jobs.try_join_next().is_some() {}
            match message {
                Message::Text(text) => {
                    let Ok(m) = serde_json::from_str(&text) else {
                        return End::Lost("the hub sent an unknown message".into());
                    };
                    if !accepted {
                        accepted = true;
                        tracing::info!("connected to the hub");
                        self.agent.report(LinkStatus::Online);
                    }
                    self.handle(m);
                }
                Message::Binary(raw) => {
                    let Ok(frame) = Frame::decode(raw) else {
                        return End::Lost("the hub sent a malformed frame".into());
                    };
                    let input = match frame.body {
                        // Copied: a slice would keep the whole receive buffer alive.
                        FrameBody::Input(b) => PaneInput::Bytes(Bytes::copy_from_slice(&b)),
                        FrameBody::Paste { last, data } => PaneInput::Paste {
                            data: Bytes::copy_from_slice(&data),
                            last,
                        },
                        FrameBody::Resync => PaneInput::Resync,
                        FrameBody::Size(size) => PaneInput::Size(size),
                        _ => return End::Lost("the hub sent a wrong frame".into()),
                    };
                    self.input(frame.stream, input);
                }
                Message::Close(frame) => return closed_by_hub(frame),
                Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
            }
        }
    }

    fn handle(&mut self, message: HubToAgent) {
        match message {
            HubToAgent::Watched { watched } => {
                if self.watched.send_replace(watched) != watched {
                    self.agent.backend.set_watched(watched);
                }
            }
            HubToAgent::Close { stream } => {
                self.panes.remove(&stream);
                self.lanes.drop_stream(stream);
            }
            HubToAgent::Open { stream, pane } => self.open(stream, pane),
            HubToAgent::Request { id, req } => {
                let Ok(place) = self.places.clone().try_acquire_owned() else {
                    let result = Err(ApiError::Unavailable("this PC is busy".into()));
                    let text = json(&AgentToHub::Reply { id, result });
                    return self.lanes.push_json(None, Wire::Text(text));
                };
                let (backend, lanes) = (self.agent.backend.clone(), self.lanes.clone());
                self.jobs.spawn(async move {
                    let result = backend.request(req).await;
                    let mut text = json(&AgentToHub::Reply { id, result });
                    if text.len() > MAX_ANSWER {
                        let result = Err(ApiError::Unavailable(
                            "the answer is too large, ask for a shorter time".into(),
                        ));
                        text = json(&AgentToHub::Reply { id, result });
                    }
                    // Fails only when the link is gone, and then nobody waits.
                    let _ = lanes.push_json_when_room(text).await;
                    drop(place);
                });
            }
        }
    }

    fn open(&mut self, stream: u32, pane: PaneId) {
        self.panes.retain(|_, p| !p.task.is_finished());
        if self.panes.len() >= MAX_STREAMS || self.panes.contains_key(&stream) {
            let result = Err(ApiError::Unavailable("too many open terminals".into()));
            let text = json(&AgentToHub::Opened { stream, result });
            return self.lanes.push_json(None, Wire::Text(text));
        }
        let (input, typed) = mpsc::channel(MAX_INPUT_MESSAGES);
        let waiting = Arc::new(AtomicUsize::new(0));
        let task = self.jobs.spawn(serve_pane(
            self.agent.backend.clone(),
            self.lanes.clone(),
            stream,
            pane,
            typed,
            waiting.clone(),
        ));
        self.panes.insert(
            stream,
            Pane {
                task,
                input,
                waiting,
            },
        );
    }

    /// Must not wait: one stuck pane would hold up all others.
    fn input(&mut self, stream: u32, input: PaneInput) {
        // Without an entry the hub has been told that the stream ended.
        let Some(pane) = self.panes.get(&stream) else {
            return;
        };
        let bytes = weight(&input);
        let waiting = pane.waiting.fetch_add(bytes, Ordering::Relaxed) + bytes;
        let refused = match pane.input.try_send(input) {
            Err(mpsc::error::TrySendError::Full(_)) => true,
            // The task has ended and sent `Closed`, or is about to.
            Err(mpsc::error::TrySendError::Closed(_)) => false,
            Ok(()) => waiting > MAX_INPUT_BYTES,
        };
        if refused {
            tracing::warn!(stream, "a pane does not read its input, its view is closed");
            self.panes.remove(&stream);
            self.lanes.drop_stream(stream);
            self.lanes.push_or_lose(stream, FrameBody::Closed);
        }
    }
}

fn closed_by_hub(frame: Option<CloseFrame>) -> End {
    let Some(frame) = frame else {
        return End::Lost("the hub closed the connection".into());
    };
    let reason: String = frame
        .reason
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect();
    match u16::from(frame.code) {
        Close::PENDING => End::Pending(reason),
        Close::REVOKED => End::Fatal(LinkError::Revoked),
        Close::REPLACED => End::Fatal(LinkError::Replaced),
        _ => End::Lost(reason),
    }
}

async fn serve_pane(
    backend: Arc<dyn AgentBackend>,
    lanes: Arc<Lanes>,
    stream: u32,
    pane: PaneId,
    typed: mpsc::Receiver<PaneInput>,
    waiting: Arc<AtomicUsize>,
) {
    let opened = |result| lanes.push_text(stream, json(&AgentToHub::Opened { stream, result }));
    let view = match backend.open_pane(pane).await {
        Ok(view) => view,
        Err(e) => return opened(Err(e)),
    };
    opened(Ok(()));
    let PaneStream { events, input } = view;
    tokio::select! {
        // Ends at once with `Gone` when the link is lost.
        _ = send_output(&lanes, stream, events) => {}
        () = send_input(typed, input, &waiting) => {}
    }
    lanes.push_or_lose(stream, FrameBody::Closed);
}

async fn send_output(
    lanes: &Lanes,
    stream: u32,
    mut events: mpsc::Receiver<PaneEvent>,
) -> Result<(), crate::lanes::Gone> {
    while let Some(event) = events.recv().await {
        let body = match event {
            PaneEvent::Output(data) => FrameBody::Output(data),
            PaneEvent::Snapshot { cols, rows, data } if data.len() < MAX_MESSAGE - 64 => {
                FrameBody::Snapshot { cols, rows, data }
            }
            PaneEvent::Snapshot { data, .. } => {
                tracing::error!(bytes = data.len(), "a screen is too large to send");
                break;
            }
            PaneEvent::Closed => break,
        };
        lanes.push_when_room(stream, body).await?;
    }
    Ok(())
}

/// Never returns by itself while the pane lives: output goes on after the last input.
async fn send_input(
    mut typed: mpsc::Receiver<PaneInput>,
    input: mpsc::Sender<PaneInput>,
    waiting: &AtomicUsize,
) {
    while let Some(next) = typed.recv().await {
        let bytes = weight(&next);
        let sent = input.send(next).await;
        waiting.fetch_sub(bytes, Ordering::Relaxed);
        if sent.is_err() {
            break;
        }
    }
    // The pane stopped taking input; its last output and `Closed` still come through the events.
    std::future::pending::<()>().await;
}

/// Sends events while someone watches. Ends when the backend stops sending.
async fn forward_events(
    backend: Arc<dyn AgentBackend>,
    lanes: Arc<Lanes>,
    watched: watch::Receiver<bool>,
) {
    let mut events = backend.events();
    let send = |event: AgentEvent| {
        let slot = Slot::Event(event.kind());
        let text = json(&AgentToHub::Event { event });
        lanes.push_json(Some(slot), Wire::Text(text));
    };
    loop {
        match events.recv().await {
            Ok(event) if *watched.borrow() => send(event),
            Ok(_) => {}
            Err(broadcast::error::RecvError::Closed) => return,
            Err(broadcast::error::RecvError::Lagged(_)) => {
                // Events come only on change, so a missed one would stay missed. Ask instead.
                if !*watched.borrow() {
                    continue;
                }
                for req in [AgentReq::Tmux, AgentReq::Chats, AgentReq::Limits] {
                    match backend.request(req).await {
                        Ok(AgentReply::Tmux(t)) => send(AgentEvent::Tmux(t)),
                        Ok(AgentReply::Chats(c)) => send(AgentEvent::Chats(c)),
                        Ok(AgentReply::Limits(l)) => send(AgentEvent::Limits(l)),
                        Ok(_) => {}
                        Err(e) => tracing::warn!("state not refreshed after a gap: {e}"),
                    }
                }
            }
        }
    }
}
