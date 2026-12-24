//! Real sockets everywhere; only the PC behind an agent is fake.
#![allow(clippy::unwrap_used)]

mod hardening;
mod http;
mod measure;
mod sockets;

use std::{
    collections::HashMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use bytes::Bytes;
use deskroost_proto::*;
use futures_util::{SinkExt, StreamExt};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    sync::{broadcast, mpsc, oneshot, watch},
    task::JoinHandle,
    time::timeout,
};
use tokio_tungstenite::{
    WebSocketStream, client_async,
    tungstenite::{self, Message, http::Request, protocol::CloseFrame},
};

use crate::{
    Hub, HubConfig, HubError, TcpListen, Tuning,
    link::{self, HttpsUrl, HubTarget, LinkConfig, LinkError, LinkStatus, LinkTiming},
};

pub const ORIGIN: &str = "https://hub.test";
pub const HOST: &str = "hub.test";
pub const PASSWORD: &str = "correct horse battery";
pub const WAIT: Duration = Duration::from_secs(10);

/// Waits for a condition instead of sleeping for a guessed time.
pub async fn until(what: &str, mut ok: impl AsyncFnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + WAIT;
    while !ok().await {
        assert!(tokio::time::Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

// ---------------------------------------------------------------- hub

pub struct TestHub {
    pub hub: Hub,
    pub socket: PathBuf,
    pub tcp: Option<SocketAddr>,
    pub dir: TempDir,
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<Result<(), HubError>>>,
}

pub fn config(dir: &TempDir) -> HubConfig {
    let web = dir.path().join("web");
    std::fs::create_dir_all(web.join("assets")).unwrap();
    std::fs::write(web.join("index.html"), "<h1>app</h1>").unwrap();
    std::fs::write(web.join("assets/app.js"), "let app;").unwrap();
    std::fs::write(dir.path().join("secret.txt"), "SECRET").unwrap();
    HubConfig {
        socket: dir.path().join("run/hub.sock"),
        tcp: Some(TcpListen::loopback("127.0.0.1:0".parse().unwrap()).unwrap()),
        public_origins: vec![ORIGIN.into(), "http://plain.test:81".into()],
        db_path: dir.path().join("hub.sqlite"),
        web_dir: Some(web),
    }
}

impl TestHub {
    pub async fn start(t: Tuning) -> Self {
        let dir = TempDir::new().unwrap();
        let hub = Hub::open_tuned(config(&dir), t).unwrap();
        hub.add_routes(
            axum::Router::new()
                .route("/api/extra", axum::routing::any(|| async { "extra" }))
                .route(
                    "/api/own",
                    axum::routing::get(|| async { ([("content-security-policy", "sandbox")], "") }),
                ),
        );
        let mut this = Self {
            socket: config(&dir).socket,
            tcp: None,
            hub,
            dir,
            stop: None,
            task: None,
        };
        this.listen().await;
        this
    }

    async fn listen(&mut self) {
        let bound = self.hub.bind().await.unwrap();
        self.tcp = bound.tcp_address();
        let (stop, stopped) = oneshot::channel();
        self.stop = Some(stop);
        self.task = Some(tokio::spawn(async move {
            let stopped = async {
                let _ = stopped.await;
            };
            bound.serve(stopped).await
        }));
    }

    pub async fn stop(&mut self) {
        self.stop.take().unwrap().send(()).unwrap();
        let task = self.task.take().unwrap();
        timeout(WAIT, task).await.unwrap().unwrap().unwrap();
    }

    /// The same database and socket in a new hub.
    pub async fn restart(&mut self) {
        self.hub = Hub::open(config(&self.dir)).unwrap();
        self.listen().await;
    }

    /// With the password set. Returns the cookie of that first session.
    pub async fn ready(t: Tuning) -> (Self, String) {
        let hub = Self::start(t).await;
        let code = hub.hub.new_setup_code().await.unwrap().code;
        let body = serde_json::json!({ "code": code, "password": PASSWORD });
        let res = hub.post("/api/setup", None, body).await;
        assert_eq!(res.status, 200, "{}", res.body);
        let cookie = res.cookie();
        (hub, cookie)
    }

    pub async fn login(&self) -> String {
        let res = self
            .post(
                "/api/login",
                None,
                serde_json::json!({ "password": PASSWORD }),
            )
            .await;
        assert_eq!(res.status, 200, "{}", res.body);
        res.cookie()
    }

    pub async fn post(&self, path: &str, cookie: Option<&str>, body: serde_json::Value) -> Res {
        let mut headers = vec![("Host", HOST), ("Origin", ORIGIN)];
        headers.extend(cookie.map(|c| ("Cookie", c)));
        self.send("POST", path, &headers, &body.to_string()).await
    }

    pub async fn get(&self, path: &str, cookie: Option<&str>) -> Res {
        let mut headers = vec![("Host", HOST)];
        headers.extend(cookie.map(|c| ("Cookie", c)));
        self.send("GET", path, &headers, "").await
    }

    pub async fn send(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> Res {
        let socket = UnixStream::connect(&self.socket).await.unwrap();
        exchange(socket, method, path, headers, body).await
    }

    /// The status of a refused upgrade, or the open socket.
    pub async fn try_ws(
        &self,
        path: &str,
        headers: &[(&str, &str)],
    ) -> Result<WebSocketStream<UnixStream>, u16> {
        let mut req = Request::builder()
            .uri(format!("ws://{HOST}{path}"))
            .header("Connection", "Upgrade")
            .header("Upgrade", "websocket")
            .header("Sec-WebSocket-Version", "13")
            .header("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==");
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        let socket = UnixStream::connect(&self.socket).await.unwrap();
        match client_async(req.body(()).unwrap(), socket).await {
            Ok((ws, _)) => Ok(ws),
            Err(tungstenite::Error::Http(res)) => Err(res.status().as_u16()),
            Err(e) => panic!("{e}"),
        }
    }

    pub async fn viewer(&self, cookie: &str) -> View {
        let headers = [("Host", HOST), ("Origin", ORIGIN), ("Cookie", cookie)];
        View::new(self.try_ws("/ws", &headers).await.unwrap())
    }

    /// Approves a new PC and waits until it is online.
    pub async fn pc(&self, name: &str) -> TestPc {
        let mut pc = self.unapproved(name);
        let code = pc.code().await;
        pc.id = self.hub.approve_pc(&code).await.unwrap().id;
        pc.online().await;
        pc
    }

    pub fn target(&self) -> HubTarget {
        HubTarget::Socket(self.socket.clone())
    }

    pub fn unapproved(&self, name: &str) -> TestPc {
        TestPc::start(
            self.target(),
            self.dir.path().join(format!("{name}.key")),
            FakePc::new(name),
        )
    }
}

/// Written by hand: a real client would tidy up the very things these tests send.
pub async fn exchange(
    mut socket: impl crate::socket::Io,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Res {
    let mut text = format!("{method} {path} HTTP/1.1\r\n");
    for (name, value) in headers {
        text += &format!("{name}: {value}\r\n");
    }
    if !body.is_empty() {
        text += &format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        );
    }
    text += &format!("Connection: close\r\n\r\n{body}");
    socket.write_all(text.as_bytes()).await.unwrap();
    let mut raw = vec![];
    timeout(WAIT, socket.read_to_end(&mut raw))
        .await
        .unwrap()
        .unwrap();
    Res::parse(&String::from_utf8_lossy(&raw))
}

pub struct Res {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: String,
}

impl Res {
    fn parse(raw: &str) -> Self {
        let (head, body) = raw.split_once("\r\n\r\n").unwrap();
        let mut lines = head.lines();
        let status = lines.next().unwrap().split(' ').nth(1).unwrap();
        Self {
            status: status.parse().unwrap(),
            headers: lines
                .filter_map(|l| l.split_once(": "))
                .map(|(k, v)| (k.to_lowercase(), v.to_owned()))
                .collect(),
            body: body.to_owned(),
        }
    }

    /// As the browser would send it back.
    pub fn cookie(&self) -> String {
        let set = &self.headers["set-cookie"];
        set.split(';').next().unwrap().to_owned()
    }
}

// ---------------------------------------------------------------- viewer

pub struct View {
    pub ws: WebSocketStream<UnixStream>,
}

#[derive(Debug)]
pub enum Got {
    Json(HubToViewer),
    Frame(Frame),
    Close(Option<CloseFrame>),
}

impl View {
    pub fn new(ws: WebSocketStream<UnixStream>) -> Self {
        Self { ws }
    }

    pub async fn send(&mut self, m: ViewerToHub) {
        let text = serde_json::to_string(&m).unwrap();
        self.ws.send(Message::text(text)).await.unwrap();
    }

    pub async fn frame(&mut self, stream: u32, body: FrameBody) {
        let raw = Frame { stream, body }.encode();
        self.ws.send(Message::Binary(raw)).await.unwrap();
    }

    pub async fn type_in(&mut self, stream: u32, text: &str) {
        let data = Bytes::copy_from_slice(text.as_bytes());
        self.frame(stream, FrameBody::Input(data)).await;
    }

    pub async fn next(&mut self) -> Got {
        loop {
            let m = timeout(WAIT, self.ws.next())
                .await
                .expect("nothing came")
                .unwrap_or(Ok(Message::Close(None)));
            match m {
                Ok(Message::Text(t)) => return Got::Json(serde_json::from_str(&t).unwrap()),
                Ok(Message::Binary(b)) => return Got::Frame(Frame::decode(b).unwrap()),
                Ok(Message::Close(c)) => return Got::Close(c),
                Ok(_) => {}
                Err(e) => panic!("socket: {e}"),
            }
        }
    }

    pub async fn find<T>(&mut self, mut pick: impl FnMut(Got) -> Option<T>) -> T {
        timeout(WAIT, async {
            loop {
                if let Some(t) = pick(self.next().await) {
                    return t;
                }
            }
        })
        .await
        .expect("never came")
    }

    pub async fn close_code(&mut self) -> u16 {
        self.find(|g| match g {
            Got::Close(c) => Some(c.map_or(0, |c| c.code.into())),
            _ => None,
        })
        .await
    }

    pub async fn pcs(&mut self) -> Vec<PcInfo> {
        self.find(|g| match g {
            Got::Json(HubToViewer::Pcs { pcs }) => Some(pcs),
            _ => None,
        })
        .await
    }

    pub async fn ask(&mut self, id: u64, pc: &PcId, req: AgentReq) -> Result<AgentReply, ApiError> {
        let pc = pc.clone();
        self.send(ViewerToHub::Request { id, pc, req }).await;
        self.find(|g| match g {
            Got::Json(HubToViewer::Reply { id: i, result }) if i == id => Some(result),
            _ => None,
        })
        .await
    }

    pub async fn open(&mut self, stream: u32, pc: &PcId, pane: &str) -> Result<(), ApiError> {
        self.send(ViewerToHub::Open {
            stream,
            pc: pc.clone(),
            pane: PaneId(pane.into()),
        })
        .await;
        self.find(|g| match g {
            Got::Json(HubToViewer::Opened { stream: s, result }) if s == stream => Some(result),
            Got::Frame(f) if f.stream == stream => panic!("a frame came before Opened"),
            _ => None,
        })
        .await
    }

    pub async fn frame_on(&mut self, stream: u32) -> FrameBody {
        self.find(|g| match g {
            Got::Frame(f) if f.stream == stream => Some(f.body),
            _ => None,
        })
        .await
    }

    /// Reads output of one stream until it has `len` bytes.
    pub async fn output(&mut self, stream: u32, len: usize) -> String {
        let mut all = vec![];
        while all.len() < len {
            match self.frame_on(stream).await {
                FrameBody::Output(b) => all.extend_from_slice(&b),
                FrameBody::Snapshot { .. } => {}
                other => panic!("{other:?} instead of output"),
            }
        }
        String::from_utf8(all).unwrap()
    }
}

// ---------------------------------------------------------------- agent

pub struct TestPc {
    pub id: PcId,
    pub fake: Arc<FakePc>,
    pub status: watch::Receiver<LinkStatus>,
    pub task: JoinHandle<Result<(), LinkError>>,
    pub stop: Option<oneshot::Sender<()>>,
    pub key: PathBuf,
}

pub fn fast() -> LinkTiming {
    LinkTiming {
        pending_retry: Duration::from_millis(50),
        // As to a hub elsewhere. The raw agents in the tests talk without it.
        squeeze: true,
        ..LinkTiming::default()
    }
}

impl TestPc {
    pub fn start(hub: HubTarget, key: PathBuf, fake: Arc<FakePc>) -> Self {
        let (status_tx, status) = watch::channel(LinkStatus::Connecting);
        let (stop, stopped) = oneshot::channel::<()>();
        let cfg = LinkConfig {
            hub,
            key_path: key.clone(),
            status: Some(status_tx),
        };
        let backend = fake.clone();
        let task = tokio::spawn(async move {
            let stopped = async {
                let _ = stopped.await;
            };
            link::run_timed(cfg, backend, stopped, fast()).await
        });
        Self {
            id: PcId(String::new()),
            fake,
            status,
            task,
            stop: Some(stop),
            key,
        }
    }

    pub async fn code(&mut self) -> String {
        let pending = |s: &LinkStatus| matches!(s, LinkStatus::Pending { .. });
        let status = timeout(WAIT, self.status.wait_for(pending)).await;
        match &*status.expect("never pending").unwrap() {
            LinkStatus::Pending { code } => code.clone(),
            other => panic!("{other:?}"),
        }
    }

    pub async fn online(&mut self) {
        let online = self.status.wait_for(|s| *s == LinkStatus::Online);
        timeout(WAIT, online).await.expect("never online").unwrap();
    }

    pub async fn end(&mut self) -> Result<(), LinkError> {
        timeout(WAIT, &mut self.task)
            .await
            .expect("still runs")
            .unwrap()
    }

    pub async fn stop(&mut self) {
        self.stop.take().unwrap().send(()).unwrap();
        self.end().await.unwrap();
    }
}

/// Pane names choose the behaviour, see [`FakePc::open_pane`].
pub struct FakePc {
    pub name: String,
    pub events: broadcast::Sender<AgentEvent>,
    pub watched: watch::Sender<bool>,
    pub views: Arc<AtomicUsize>,
    pub resyncs: Arc<AtomicU64>,
    pub history_samples: AtomicUsize,
    /// Everything typed into a `%log` pane.
    pub typed: mpsc::Sender<String>,
    pub log: tokio::sync::Mutex<mpsc::Receiver<String>>,
    /// The same for pasted parts, each with the number of its view and `last`.
    pub pasted: mpsc::Sender<(usize, Bytes, bool)>,
    pub pastes: tokio::sync::Mutex<mpsc::Receiver<(usize, Bytes, bool)>>,
}

impl FakePc {
    pub fn new(name: &str) -> Arc<Self> {
        let (typed, log) = mpsc::channel(10_000);
        let (pasted, pastes) = mpsc::channel(10_000);
        Arc::new(Self {
            name: name.into(),
            events: broadcast::channel(16).0,
            watched: watch::channel(false).0,
            views: Arc::default(),
            resyncs: Arc::default(),
            history_samples: AtomicUsize::new(1),
            typed,
            log: tokio::sync::Mutex::new(log),
            pasted,
            pastes: tokio::sync::Mutex::new(pastes),
        })
    }

    pub fn tree(name: &str) -> TmuxTree {
        TmuxTree {
            sessions: vec![TmuxSession {
                id: TmuxSessionId("$0".into()),
                name: name.into(),
                other_clients: 0,
                windows: vec![],
            }],
        }
    }

    pub async fn is_watched(&self, want: bool) {
        let mut rx = self.watched.subscribe();
        timeout(WAIT, rx.wait_for(|w| *w == want))
            .await
            .unwrap_or_else(|_| panic!("{} never got watched={want}", self.name))
            .unwrap();
    }
}

struct Counted(Arc<AtomicUsize>);
impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn screen(text: &str) -> PaneEvent {
    PaneEvent::Snapshot {
        cols: 80,
        rows: 24,
        data: Bytes::copy_from_slice(text.as_bytes()),
    }
}

#[async_trait]
impl AgentBackend for FakePc {
    async fn request(&self, req: AgentReq) -> Result<AgentReply, ApiError> {
        match req {
            AgentReq::Tmux => Ok(AgentReply::Tmux(Self::tree(&self.name))),
            AgentReq::Limits => Err(ApiError::Unavailable("no limits".into())),
            AgentReq::History { .. } => {
                let sample = Sample {
                    cores_percent: vec![12.5; 24],
                    ..Sample::default()
                };
                let samples = vec![sample; self.history_samples.load(Ordering::SeqCst)];
                let resolution = Resolution::Raw;
                Ok(AgentReply::History(HistoryPage {
                    resolution,
                    samples,
                }))
            }
            _ => std::future::pending().await,
        }
    }

    async fn open_pane(&self, pane: PaneId) -> Result<PaneStream, ApiError> {
        let kind = pane.0.clone();
        match kind.as_str() {
            "%none" => return Err(ApiError::NotFound("pane %none".into())),
            "%never" => std::future::pending().await,
            _ => {}
        }
        let (out, events) = mpsc::channel(64);
        let (input, mut typed) = mpsc::channel(64);
        let view = self.views.fetch_add(1, Ordering::SeqCst);
        let pasted = self.pasted.clone();
        let counted = Counted(self.views.clone());
        let (log, resyncs) = (self.typed.clone(), self.resyncs.clone());
        out.send(screen("ready")).await.unwrap();
        tokio::spawn(async move {
            let _counted = counted;
            let mut line = 0u64;
            loop {
                let next = tokio::select! {
                    () = out.closed() => return,
                    i = typed.recv(), if kind != "%stuck" => i,
                    // Numbered lines as fast as the link takes them.
                    room = out.reserve(), if kind == "%flood" => {
                        let Ok(room) = room else { return };
                        let text = (line..line + 100).map(|n| format!("{n:09}\n"));
                        room.send(PaneEvent::Output(text.collect::<String>().into()));
                        line += 100;
                        continue;
                    }
                };
                let answer = match next {
                    None => return,
                    Some(PaneInput::Resync) => {
                        resyncs.fetch_add(1, Ordering::SeqCst);
                        screen(&format!("{line:09}\n"))
                    }
                    Some(PaneInput::Size(size)) => {
                        let _ = log.send(format!("size {size:?}")).await;
                        continue;
                    }
                    Some(PaneInput::Paste { data, last }) => {
                        let _ = pasted.send((view, data, last)).await;
                        continue;
                    }
                    Some(PaneInput::Bytes(b)) if kind == "%log" => {
                        let _ = log.send(String::from_utf8_lossy(&b).into_owned()).await;
                        continue;
                    }
                    Some(PaneInput::Bytes(b)) if &b[..] == b"exit" => PaneEvent::Closed,
                    Some(PaneInput::Bytes(b)) => PaneEvent::Output(b),
                };
                let last = answer == PaneEvent::Closed;
                if out.send(answer).await.is_err() || last {
                    return;
                }
            }
        });
        Ok(PaneStream { events, input })
    }

    fn events(&self) -> broadcast::Receiver<AgentEvent> {
        self.events.subscribe()
    }

    fn set_watched(&self, watched: bool) {
        self.watched.send_replace(watched);
    }
}
