//! One task owns all state: the tree, the control clients and the open panes.
//!
//! How a viewer gets a screen and then exactly the output that follows it: tmux sends the queued
//! output of each pane independently, so while one pane floods, new output of another can overtake a
//! capture that was made before it. Order between output and replies is therefore only certain when
//! - the pane was paused first. After that command's reply nothing older can arrive, so whatever
//!   comes next follows the capture, even when it is received earlier ([`Kind::Restart`]); or
//! - no other pane sent anything meanwhile ([`Kind::Beside`]), which spares the other viewers.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::{Bytes, BytesMut};
use deskroost_proto::{ApiError, PaneEvent, PaneInput, PaneStream, TmuxTree};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::AbortHandle;
use tokio::time::Instant;

use crate::track::Tracker;
use crate::tree::{self, Listing, Policy};
use crate::wire::{Event, quote};
use crate::{TmuxTarget, client, keys, snapshot};

/// A viewer that is this far behind loses its queue and gets a new screen.
const QUEUE_EVENTS: usize = 256;
const QUEUE_BYTES: usize = 1 << 20;
/// Output kept while a capture is on its way.
const HELD_BYTES: usize = 1 << 20;
/// Small inputs that wait together are sent together, up to this size.
const INPUT_BATCH: usize = 4096;
/// A longer paste is refused, because all of it has to be held before the program sees any.
const PASTE_LIMIT: usize = 8 << 20;
/// A capture costs the tmux server time, so a slow viewer of a busy pane may not ask for many.
const CATCH_UP: Duration = Duration::from_millis(250);
/// Tries to add a viewer without disturbing the others before all of them get a new screen.
const BESIDE_TRIES: u8 = 3;
/// When an answer takes this long, another try would only make the viewer wait.
const SLOW_ANSWER: Duration = Duration::from_millis(100);

const LIST_SPACING: Duration = Duration::from_millis(50);
/// Titles, folders and commands change without a notification.
const LIST_PERIOD: Duration = Duration::from_secs(3);
const NO_SERVER_PERIOD: Duration = Duration::from_secs(1);
/// When tmux pauses the last busy pane by itself, it can forget to send what it has queued, the notice
/// about the pause included, until something new is written. So a silent client gets a push: soon when
/// it owes an answer, and now and then when a viewer relies on it.
const SILENCE_OWING: Duration = Duration::from_millis(200);
const SILENCE_VIEWED: Duration = Duration::from_secs(3);
/// More unanswered pushes than this mean that tmux itself hangs.
const PUSH_LIMIT: usize = 16;

const ATTACH_BACKOFF: Duration = Duration::from_secs(1);

pub struct Open {
    pub pane: u32,
    pub reply: oneshot::Sender<Result<PaneStream, ApiError>>,
}

pub enum Msg {
    Client {
        id: u64,
        events: Vec<Event>,
    },
    ClientGone {
        id: u64,
    },
    Listed(Listed),
    Input(Input),
    Resync {
        pane: u32,
        view: u64,
    },
    CaughtUp {
        pane: u32,
        view: u64,
    },
    ViewGone {
        pane: u32,
        view: u64,
    },
    Size {
        pane: u32,
        view: u64,
        size: Option<(u16, u16)>,
    },
}

pub enum Listed {
    Tree(Listing),
    NoServer,
    /// Says nothing about the server, so nothing may be closed because of it.
    Failed(String),
}

pub struct Input {
    pane: u32,
    view: u64,
    data: Bytes,
    step: Step,
    /// Answered when tmux has written the bytes. Dropped when it cannot.
    done: oneshot::Sender<()>,
}

/// Pasted text is collected in a tmux buffer first, so that the program gets it as one paste.
enum Step {
    Type,
    Collect(String),
    Release(String),
    Discard(String),
}

struct Client {
    session: u32,
    lines: mpsc::Sender<String>,
    /// tmux answers in order.
    pending: VecDeque<Request>,
    replies: Vec<Bytes>,
    attached: bool,
    /// When it last said something, or was asked something while it owed nothing.
    silent_since: Instant,
    /// `paste-buffer` alters control bytes since tmux 3.7 unless told not to.
    keep_control: &'static str,
    flow: HashMap<u32, Flow>,
}

/// Whether tmux sends a pane to a client. A pane that is not listed is sent.
#[derive(Clone, Copy, PartialEq)]
enum Flow {
    On,
    Pausing,
    Paused,
    Resuming,
}

struct Request {
    replies: usize,
    kind: RequestKind,
}

enum RequestKind {
    List,
    PasteFlags,
    Pause(u32),
    Capture { pane: u32, capture: u64, kind: Kind },
    Keys(Input),
    Paste { input: Input, buffer: String },
    DeleteBuffer,
    Push,
    Size,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Restart,
    Beside,
}

struct Pane {
    info: tree::Pane,
    client: Option<u64>,
    views: Vec<View>,
    capture: Option<Capture>,
    beside_failed: u8,
    track: Tracker,
    /// The next output is the first after a gap and may start inside a character.
    after_gap: bool,
    /// Size in the last snapshot.
    shown: Option<(u16, u16)>,
    captured_at: Instant,
}

struct Capture {
    id: u64,
    asked_at: Instant,
    kind: Kind,
    held: Vec<Bytes>,
    held_bytes: usize,
    own_output: bool,
    other_output: bool,
    /// tmux paused the pane meanwhile, so what follows this screen is lost.
    void: bool,
}

struct View {
    id: u64,
    events: mpsc::Sender<PaneEvent>,
    /// Sizes of the events not yet read.
    sizes: VecDeque<usize>,
    bytes: usize,
    state: ViewState,
    pump: AbortHandle,
    /// The size it asked for its window, and when somebody last used it.
    size: Option<(u16, u16)>,
    used: Duration,
}

#[derive(Clone, Copy, PartialEq)]
enum ViewState {
    NeedsScreen,
    Live,
    /// Waiting until everything queued was read.
    Behind,
}

struct Core {
    target: TmuxTarget,
    spawner: client::Spawner,
    msgs: mpsc::Sender<Msg>,
    tree: watch::Sender<TmuxTree>,
    list: Listing,
    list_wanted: bool,
    /// One is running.
    listing: bool,
    listed_at: Option<Instant>,
    /// The failure to list was logged, and is not logged again until it works.
    complained: bool,
    clients: HashMap<u64, Client>,
    /// Clients whose command queue broke. Removed when the current message is done.
    broken: Vec<u64>,
    our_pids: VecDeque<u32>,
    attach_after: Instant,
    panes: HashMap<u32, Pane>,
    /// Asks for panes that are not in the tree, and whether a listing began since.
    opens: Vec<(Open, bool)>,
    parked: Vec<Input>,
    /// Windows that have the size of a viewer.
    sized: HashMap<u32, (u16, u16)>,
    /// Ends when this process does, and then gives those sizes back.
    undo: Option<std::process::ChildStdin>,
    next_id: u64,
}

pub async fn run(
    target: TmuxTarget,
    spawner: client::Spawner,
    mut opens: mpsc::Receiver<Open>,
    tree: watch::Sender<TmuxTree>,
) {
    let (msgs, mut inbox) = mpsc::channel(64);
    let mut core = Core {
        target,
        spawner,
        msgs,
        tree,
        list: Listing::default(),
        list_wanted: true,
        listing: false,
        listed_at: None,
        complained: false,
        clients: HashMap::new(),
        broken: Vec::new(),
        our_pids: VecDeque::new(),
        attach_after: Instant::now(),
        panes: HashMap::new(),
        opens: Vec::new(),
        parked: Vec::new(),
        sized: HashMap::new(),
        undo: None,
        next_id: 0,
    };
    loop {
        let list_at = core.next_list();
        let wake = list_at
            .into_iter()
            .chain(core.pushes().map(|(_, at)| at))
            .min();
        tokio::select! {
            msg = inbox.recv() => match msg {
                Some(msg) => core.handle(msg),
                None => break,
            },
            open = opens.recv() => match open {
                Some(open) => core.open(open),
                None => break,
            },
            () = async {
                match wake {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            } => {
                if list_at.is_some_and(|at| at <= Instant::now()) {
                    core.start_list();
                }
                core.push_silent();
            }
        }
        while let Some(id) = core.broken.pop() {
            core.client_gone(id);
        }
    }
}

impl Core {
    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Client { id, events } => {
                if let Some(client) = self.clients.get_mut(&id) {
                    client.silent_since = Instant::now();
                }
                for event in events {
                    self.event(id, event);
                }
            }
            Msg::ClientGone { id } => self.client_gone(id),
            Msg::Listed(listed) => self.listed(listed),
            Msg::Input(input) => {
                self.used(input.pane, input.view);
                self.input(input);
            }
            Msg::Size { pane, view, size } => {
                let clamp = |(cols, rows): (u16, u16)| (cols.clamp(20, 500), rows.clamp(5, 300));
                if let Some(v) = self.view(pane, view) {
                    v.size = size.map(clamp);
                }
                self.used(pane, view);
            }
            Msg::Resync { pane, view } => {
                self.set_view(pane, view, ViewState::Live, ViewState::NeedsScreen);
            }
            Msg::CaughtUp { pane, view } => {
                self.set_view(pane, view, ViewState::Behind, ViewState::NeedsScreen);
            }
            Msg::ViewGone { pane, view } => {
                if let Some(p) = self.panes.get_mut(&pane) {
                    p.views.retain(|v| v.id != view);
                    self.drive(pane);
                    self.fit();
                }
            }
        }
    }

    fn view(&mut self, pane: u32, view: u64) -> Option<&mut View> {
        let views = &mut self.panes.get_mut(&pane)?.views;
        views.iter_mut().find(|v| v.id == view)
    }

    /// Somebody looks at this view or types in it.
    fn used(&mut self, pane: u32, view: u64) {
        if let Some(v) = self.view(pane, view)
            && v.size.is_some()
        {
            v.used = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            self.fit();
        }
    }

    /// Gives each window the size of the screen that was used last, which is what tmux does between
    /// ordinary terminals. It has no way for a control client to take part in that: the size that
    /// one names is cut to that of the other terminals, and changes windows it did not name. So a
    /// window that is looked at here gets a fixed size, and loses it when nobody looks any more or
    /// somebody types in another terminal.
    fn fit(&mut self) {
        let Some(client) = self.clients.iter().find(|(_, c)| c.attached) else {
            return;
        };
        let client = *client.0;
        let mut wanted: HashMap<u32, (Duration, (u16, u16))> = HashMap::new();
        for pane in self.panes.values() {
            let window = pane.info.window;
            let typed = self.list.typed.get(&window).copied().unwrap_or(0);
            if pane.info.policy == Policy::Other && !self.sized.contains_key(&window) {
                continue;
            }
            for view in &pane.views {
                if let Some(size) = view.size
                    && view.used.as_secs() >= typed
                    && wanted.get(&window).is_none_or(|w| w.0 < view.used)
                {
                    wanted.insert(window, (view.used, size));
                }
            }
        }
        // Marked windows that are not known here were left by a DeskRoost that is gone.
        let marked = self
            .list
            .panes
            .values()
            .filter(|p| p.policy == Policy::Ours);
        let mut ends: HashSet<u32> = marked.map(|p| p.window).collect();
        ends.extend(self.sized.keys());
        ends.retain(|w| !wanted.contains_key(w));
        for window in ends {
            self.sized.remove(&window);
            let line = format!(
                "set-option -wqu -t @{window} @deskroost-size ; set-option -wqu -t @{window} window-size"
            );
            self.request(client, &line, 2, RequestKind::Size);
        }
        for (window, (_, size)) in wanted {
            if self.sized.insert(window, size) == Some(size) {
                continue;
            }
            if self.undo.is_none() {
                self.undo = client::undo_sizes(&self.target)
                    .inspect_err(|e| tracing::warn!("cannot prepare to give sizes back: {e}"))
                    .ok();
            }
            let (cols, rows) = size;
            let line = format!(
                "set-option -w -t @{window} @deskroost-size 1 ; resize-window -t @{window} -x {cols} -y {rows}"
            );
            self.request(client, &line, 2, RequestKind::Size);
        }
        // Until the next listing says so.
        for pane in self.list.panes.values_mut() {
            if self.sized.contains_key(&pane.window) {
                pane.policy = Policy::Ours;
            } else if pane.policy == Policy::Ours {
                pane.policy = Policy::Latest;
            }
        }
        for (id, pane) in &mut self.panes {
            if let Some(info) = self.list.panes.get(id) {
                pane.info.policy = info.policy;
            }
        }
    }

    fn set_view(&mut self, pane: u32, view: u64, from: ViewState, to: ViewState) {
        if let Some(p) = self.panes.get_mut(&pane) {
            for v in p.views.iter_mut().filter(|v| v.id == view) {
                if v.state == from {
                    v.state = to;
                }
            }
            self.drive(pane);
        }
    }

    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    // ------------------------------------------------------------ listing

    fn next_list(&self) -> Option<Instant> {
        if self.listing {
            return None;
        }
        let Some(last) = self.listed_at else {
            return Some(Instant::now());
        };
        Some(if self.list_wanted {
            last + LIST_SPACING
        } else if self.list.server.is_some() {
            last + LIST_PERIOD
        } else {
            last + NO_SERVER_PERIOD
        })
    }

    fn start_list(&mut self) {
        self.listing = true;
        self.list_wanted = false;
        for (_, began) in &mut self.opens {
            *began = true;
        }
        let ready = self.clients.iter().find(|(_, c)| c.attached);
        if let Some(id) = ready.map(|(id, _)| *id) {
            self.request(id, &tree::command(), tree::REPLIES, RequestKind::List);
            return;
        }
        let mut command = self.target.command();
        command.args(tree::args());
        command.stderr(std::process::Stdio::piped());
        let msgs = self.msgs.clone();
        let ours: HashSet<u32> = self.our_pids.iter().copied().collect();
        tokio::spawn(async move {
            let listed = match tokio::time::timeout(Duration::from_secs(5), command.output()).await
            {
                Err(_) => Listed::Failed("no answer".into()),
                Ok(Err(e)) => Listed::Failed(e.to_string()),
                Ok(Ok(out)) if out.status.success() => {
                    let text = String::from_utf8_lossy(&out.stdout);
                    Listed::Tree(tree::parse(&text, |pid| ours.contains(&pid)))
                }
                Ok(Ok(out)) => {
                    let text = String::from_utf8_lossy(&out.stderr);
                    let gone = text.contains("no server running")
                        || text.contains("No such file or directory")
                        // The server exited while it was asked.
                        || text.contains("server exited")
                        || text.contains("lost server");
                    if gone {
                        Listed::NoServer
                    } else {
                        Listed::Failed(text.trim().into())
                    }
                }
            };
            // Fails only when the core has ended.
            let _ = msgs.send(Msg::Listed(listed)).await;
        });
    }

    fn listed(&mut self, listed: Listed) {
        self.listing = false;
        self.listed_at = Some(Instant::now());
        let list = match listed {
            Listed::Tree(list) => list,
            Listed::NoServer => Listing::default(),
            Listed::Failed(why) => {
                if !std::mem::replace(&mut self.complained, true) {
                    tracing::warn!("cannot list tmux panes, will keep trying: {why}");
                }
                for (open, _) in self.opens.drain(..) {
                    let error = ApiError::Unavailable("tmux does not answer".into());
                    // Fails when the caller stopped waiting.
                    let _ = open.reply.send(Err(error));
                }
                return;
            }
        };
        self.complained = false;

        if self.list.server != list.server {
            // Another server reuses the same ids for other programs.
            for (_, pane) in self.panes.drain() {
                close(pane);
            }
            self.parked.clear();
            self.sized.clear();
            self.retire(|_| true);
        }
        self.list = list;
        self.tree.send_if_modified(|tree| {
            let changed = *tree != self.list.tree;
            if changed {
                tree.clone_from(&self.list.tree);
            }
            changed
        });

        let gone: Vec<u32> = self
            .panes
            .keys()
            .filter(|p| !self.list.panes.contains_key(p))
            .copied()
            .collect();
        for pane in gone.iter().filter_map(|p| self.panes.remove(p)) {
            close(pane);
        }
        self.parked
            .retain(|i| self.list.panes.contains_key(&i.pane));
        for client in self.clients.values_mut() {
            client.flow.retain(|p, _| self.list.panes.contains_key(p));
        }
        for (id, pane) in &mut self.panes {
            let Some(info) = self.list.panes.get(id) else {
                continue;
            };
            // A respawned pane starts with an empty screen and says nothing about it.
            let respawned = info.pid != pane.info.pid;
            let resized = pane.shown.is_some_and(|s| s != info.size);
            let moved = pane.client.is_some_and(|c| {
                self.clients
                    .get(&c)
                    .is_none_or(|c| !info.sessions.contains(&c.session))
            });
            pane.info = info.clone();
            if moved {
                pane.client = None;
                pane.capture = None;
            }
            if respawned || resized || moved {
                pane.all_need_screen();
            }
        }

        for (open, began) in std::mem::take(&mut self.opens) {
            if self.list.panes.contains_key(&open.pane) || !began {
                self.open(open);
                continue;
            }
            let error = if self.list.server.is_some() {
                ApiError::NotFound(format!("pane %{}", open.pane))
            } else {
                ApiError::Unavailable("no tmux server is running".into())
            };
            // Fails when the caller stopped waiting.
            let _ = open.reply.send(Err(error));
        }
        self.assign();
    }

    /// Gives every open pane a client in its session, keeps one client for notifications, and
    /// detaches the rest.
    fn assign(&mut self) {
        let list = &self.list;
        let others = |session: u32| {
            list.sessions
                .iter()
                .any(|s| s.id == session && s.other_clients > 0)
        };
        let mut wanted: Vec<u32> = Vec::new();
        for pane in self.panes.values() {
            let attached = pane.client.and_then(|c| self.clients.get(&c));
            let sessions = &pane.info.sessions;
            let session = attached
                .map(|c| c.session)
                .or_else(|| sessions.iter().find(|s| wanted.contains(s)).copied())
                .or_else(|| {
                    let mut existing = self.clients.values().map(|c| c.session);
                    existing.find(|s| sessions.contains(s))
                })
                .or_else(|| sessions.iter().find(|s| others(**s)).copied())
                .or_else(|| sessions.first().copied());
            wanted.extend(session);
        }
        if wanted.is_empty() {
            // tmux prefers sessions without clients, then recent ones, when the user types a bare
            // `tmux attach`. This choice changes that answer least.
            let listed = |s: &&tree::Session| self.clients.values().any(|c| c.session == s.id);
            let best = list.sessions.iter().find(listed).or_else(|| {
                list.sessions
                    .iter()
                    .min_by_key(|s| (s.other_clients == 0, s.activity))
            });
            wanted.extend(best.map(|s| s.id));
        }
        self.retire(|c| !wanted.contains(&c.session));
        wanted.sort_unstable();
        wanted.dedup();
        wanted.retain(|s| !self.clients.values().any(|c| c.session == *s));
        if Instant::now() >= self.attach_after {
            for session in wanted {
                self.attach(session);
            }
        }
        for pane in self.panes.values_mut().filter(|p| p.client.is_none()) {
            let mut clients = self.clients.iter();
            pane.client = clients
                .find(|(_, c)| pane.info.sessions.contains(&c.session))
                .map(|(id, _)| *id);
        }
        let open: Vec<u32> = self.panes.keys().copied().collect();
        for pane in open {
            self.drive(pane);
        }
        self.fit();
    }

    // ------------------------------------------------------------ clients

    fn attach(&mut self, session: u32) {
        let id = self.id();
        match client::spawn(&self.spawner, &self.target, session, id, self.msgs.clone()) {
            Ok(handle) => {
                self.our_pids.push_back(handle.pid);
                if self.our_pids.len() > 64 {
                    self.our_pids.pop_front();
                }
                self.clients.insert(
                    id,
                    Client {
                        session,
                        lines: handle.lines,
                        pending: VecDeque::new(),
                        replies: Vec::new(),
                        attached: false,
                        silent_since: Instant::now(),
                        keep_control: "",
                        flow: HashMap::new(),
                    },
                );
            }
            Err(e) => {
                self.attach_after = Instant::now() + ATTACH_BACKOFF;
                tracing::warn!("cannot start a tmux client: {e}");
            }
        }
    }

    fn client_gone(&mut self, id: u64) {
        let Some(client) = self.clients.remove(&id) else {
            return;
        };
        if !client.attached {
            self.attach_after = Instant::now() + ATTACH_BACKOFF;
        }
        self.abandon(client.pending);
        for pane in self.panes.values_mut().filter(|p| p.client == Some(id)) {
            pane.client = None;
            pane.capture = None;
            pane.all_need_screen();
        }
        // Its last commands may not have arrived.
        self.sized.clear();
        self.list_wanted = true;
    }

    /// Detaches the clients that match.
    fn retire(&mut self, matches: impl Fn(&Client) -> bool) {
        let gone: Vec<Client> = self
            .clients
            .extract_if(|_, c| matches(c))
            .map(|(_, c)| c)
            .collect();
        for client in gone {
            self.abandon(client.pending);
        }
    }

    fn abandon(&mut self, pending: VecDeque<Request>) {
        for request in pending {
            match request.kind {
                RequestKind::List => {
                    self.listing = false;
                    self.list_wanted = true;
                }
                // Its text is incomplete, so the paste has to stop. Drops `done`.
                RequestKind::Paste { input, .. } if matches!(input.step, Step::Collect(_)) => {}
                RequestKind::Keys(i) | RequestKind::Paste { input: i, .. } => {
                    // It may or may not have arrived. Typing it twice would be worse.
                    tracing::warn!("a tmux client ended while keys were on their way");
                    // Fails when the viewer is gone.
                    let _ = i.done.send(());
                }
                _ => {}
            }
        }
    }

    fn request(&mut self, id: u64, line: &str, replies: usize, kind: RequestKind) {
        let Some(client) = self.clients.get_mut(&id) else {
            return;
        };
        if client.pending.is_empty() {
            client.silent_since = Instant::now();
        }
        client.pending.push_back(Request { replies, kind });
        if client.lines.try_send(line.to_owned()).is_err() {
            self.broken.push(id);
        }
    }

    /// When each client is due for a push, if it stays silent.
    fn pushes(&self) -> impl Iterator<Item = (u64, Instant)> {
        self.clients.iter().filter_map(|(id, c)| {
            let is_push = |r: &&Request| matches!(r.kind, RequestKind::Push);
            let viewed = || self.panes.values().any(|p| p.client == Some(*id));
            let silence = if c.pending.iter().filter(is_push).count() >= PUSH_LIMIT {
                return None;
            } else if !c.pending.is_empty() {
                SILENCE_OWING
            } else if c.attached && viewed() {
                SILENCE_VIEWED
            } else {
                return None;
            };
            Some((*id, c.silent_since + silence))
        })
    }

    fn push_silent(&mut self) {
        let now = Instant::now();
        let due: Vec<u64> = self
            .pushes()
            .filter(|(_, at)| *at <= now)
            .map(|(id, _)| id)
            .collect();
        for id in due {
            if let Some(client) = self.clients.get_mut(&id) {
                client.silent_since = now;
            }
            self.request(id, "display-message -p push", 1, RequestKind::Push);
        }
    }

    fn event(&mut self, id: u64, event: Event) {
        let Some(client) = self.clients.get_mut(&id) else {
            return;
        };
        match event {
            Event::Output { pane, data } => self.output(id, pane, data),
            Event::TreeChanged => self.list_wanted = true,
            Event::Attached(session) if session == client.session => {
                client.attached = true;
                let ask = "list-commands paste-buffer";
                self.request(id, ask, 1, RequestKind::PasteFlags);
                self.list_wanted = true;
                let open: Vec<u32> = self.panes.keys().copied().collect();
                for pane in open {
                    self.drive(pane);
                }
                for input in std::mem::take(&mut self.parked) {
                    self.input(input);
                }
                self.fit();
            }
            Event::Attached(_) => {
                // The session ended or someone moved this client. It would send the wrong panes.
                self.client_gone(id);
            }
            Event::Paused(pane) => {
                if *client.flow.get(&pane).unwrap_or(&Flow::On) != Flow::On {
                    return; // The notice about our own pause.
                }
                client.flow.insert(pane, Flow::Paused);
                if let Some(p) = self.panes.get_mut(&pane).filter(|p| p.client == Some(id)) {
                    if let Some(capture) = &mut p.capture {
                        capture.void = true;
                    }
                    p.all_need_screen();
                    self.drive(pane);
                }
            }
            Event::Reply { ok, body } => {
                let Some(request) = client.pending.front() else {
                    tracing::warn!("tmux answered a question nobody asked");
                    return;
                };
                client.replies.push(body);
                // An error drops the rest of its command line.
                if ok && client.replies.len() < request.replies {
                    return;
                }
                let replies = std::mem::take(&mut client.replies);
                if let Some(request) = client.pending.pop_front() {
                    self.reply(id, request.kind, ok, &replies);
                }
            }
        }
    }

    fn reply(&mut self, id: u64, kind: RequestKind, ok: bool, replies: &[Bytes]) {
        let Some(client) = self.clients.get_mut(&id) else {
            return;
        };
        match kind {
            RequestKind::List if ok => {
                let text = String::from_utf8_lossy(&replies.concat()).into_owned();
                let list = tree::parse(&text, |pid| self.our_pids.contains(&pid));
                self.listed(Listed::Tree(list));
            }
            RequestKind::List => {
                self.listed(Listed::Failed("list-panes was refused".into()));
            }
            RequestKind::PasteFlags => {
                let usage = String::from_utf8_lossy(&replies.concat()).into_owned();
                if usage
                    .split(['[', ']'])
                    .any(|f| f.starts_with('-') && !f.contains(' ') && f.contains('S'))
                {
                    client.keep_control = "-S";
                }
            }
            RequestKind::Pause(pane) => {
                client.flow.insert(pane, Flow::Paused);
                self.drive(pane);
            }
            RequestKind::Capture {
                pane,
                capture,
                kind,
            } => self.captured(id, pane, capture, kind, ok.then_some(replies)),
            RequestKind::Keys(input) => {
                if ok {
                    // Fails when the viewer is gone.
                    let _ = input.done.send(());
                } else if replies.last().is_some_and(|r| r.starts_with(keys::REFUSED)) {
                    self.paste(id, input);
                } else {
                    self.list_wanted = true; // Most likely the pane is gone. Drops `done`.
                }
            }
            RequestKind::Paste { input, buffer } => {
                if ok {
                    let _ = input.done.send(());
                } else {
                    // What was typed must not stay in the list of buffers.
                    let line = format!("delete-buffer -b {buffer}");
                    self.request(id, &line, 1, RequestKind::DeleteBuffer);
                    self.list_wanted = true;
                }
            }
            RequestKind::DeleteBuffer | RequestKind::Push | RequestKind::Size => {}
        }
    }

    // ------------------------------------------------------------ input

    fn input(&mut self, input: Input) {
        let of_pane = self.panes.get(&input.pane).and_then(|p| p.client);
        let ready = |id: &u64| self.clients.get(id).is_some_and(|c| c.attached);
        let Some(id) = of_pane
            .filter(ready)
            .or_else(|| self.clients.keys().copied().find(ready))
        else {
            self.parked.push(input); // At most one per viewer: each waits for `done`.
            return;
        };
        let (line, buffer) = match &input.step {
            Step::Type => {
                let (line, commands) = keys::command(input.pane, &input.data);
                self.request(id, &line, commands, RequestKind::Keys(input));
                return;
            }
            Step::Collect(b) => (format!("set-buffer -a -b {b} -- {}", quote(&input.data)), b),
            // -p adds the paste markers if the program asked for them. Lines end in CR, as if typed.
            // tmux looks for that wish on the visible screen, which in copy mode is not the program's.
            Step::Release(b) => {
                let pane = input.pane;
                let keep = self.clients.get(&id).map_or("", |c| c.keep_control);
                let line = format!(
                    "copy-mode -q -t %{pane} ; paste-buffer -d -p {keep} -b {b} -t %{pane}"
                );
                let buffer = b.clone();
                self.request(id, &line, 2, RequestKind::Paste { input, buffer });
                return;
            }
            Step::Discard(b) => {
                let line = format!("delete-buffer -b {b}");
                self.request(id, &line, 1, RequestKind::DeleteBuffer);
                return;
            }
        };
        let buffer = buffer.clone();
        self.request(id, &line, 1, RequestKind::Paste { input, buffer });
    }

    /// Types into a pane that is in copy mode. A paste reaches the program without leaving the mode.
    fn paste(&mut self, id: u64, input: Input) {
        let data: Vec<u8> = input.data.iter().copied().filter(|b| *b != 0).collect();
        if data.len() != input.data.len() {
            tracing::warn!("tmux cannot pass NUL to a pane in copy mode, dropped it");
        }
        if data.is_empty() {
            let _ = input.done.send(());
            return;
        }
        let buffer = format!("deskroost-{}-{}", std::process::id(), self.id());
        let Some(client) = self.clients.get(&id) else {
            return;
        };
        let line = format!(
            "set-buffer -b {buffer} -- {} ; paste-buffer -d -r {} -b {buffer} -t %{}",
            quote(&data),
            client.keep_control,
            input.pane
        );
        self.request(id, &line, 2, RequestKind::Paste { input, buffer });
    }

    // ------------------------------------------------------------ open panes

    fn open(&mut self, open: Open) {
        let Some(info) = self.list.panes.get(&open.pane).cloned() else {
            // Maybe newer than the last listing.
            self.opens.push((open, false));
            self.list_wanted = true;
            return;
        };
        let (events_tx, events) = mpsc::channel(QUEUE_EVENTS);
        let (input, input_rx) = mpsc::channel(64);
        if open.reply.send(Ok(PaneStream { events, input })).is_err() {
            return;
        }
        let id = self.id();
        let pump = tokio::spawn(pump(
            open.pane,
            id,
            input_rx,
            events_tx.clone(),
            self.msgs.clone(),
        ));
        let pane = self.panes.entry(open.pane).or_insert_with(|| Pane {
            info,
            client: None,
            views: Vec::new(),
            capture: None,
            beside_failed: 0,
            track: Tracker::default(),
            after_gap: false,
            shown: None,
            captured_at: Instant::now(),
        });
        pane.views.push(View {
            id,
            events: events_tx,
            sizes: VecDeque::new(),
            bytes: 0,
            state: ViewState::NeedsScreen,
            pump: pump.abort_handle(),
            size: None,
            used: Duration::ZERO,
        });
        self.assign();
    }

    fn output(&mut self, id: u64, pane: u32, data: Bytes) {
        for (other, p) in &mut self.panes {
            if *other != pane
                && p.client == Some(id)
                && let Some(capture) = &mut p.capture
            {
                capture.other_output = true;
            }
        }
        let msgs = &self.msgs;
        if let Some(p) = self.panes.get_mut(&pane).filter(|p| p.client == Some(id)) {
            match &mut p.capture {
                Some(c) if c.kind == Kind::Restart => {
                    c.held_bytes += data.len();
                    if c.held_bytes > HELD_BYTES {
                        c.held.clear();
                    } else {
                        c.held.push(data);
                    }
                    return;
                }
                Some(c) => c.own_output = true,
                None => {}
            }
            p.deliver(pane, &data, msgs);
        }
        self.drive(pane);
        self.quiet(id, pane);
    }

    /// Pauses a pane nobody looks at. Never `off`: with no other client attached tmux would stop
    /// reading the pane and block its program.
    fn quiet(&mut self, id: u64, pane: u32) {
        if self.panes.get(&pane).is_some_and(|p| p.client == Some(id)) {
            return;
        }
        if let Some(client) = self.clients.get(&id).filter(|c| c.attached)
            && *client.flow.get(&pane).unwrap_or(&Flow::On) == Flow::On
        {
            self.pause(id, pane);
        }
    }

    fn pause(&mut self, id: u64, pane: u32) {
        if let Some(client) = self.clients.get_mut(&id) {
            client.flow.insert(pane, Flow::Pausing);
        }
        let line = format!("refresh-client -A '%{pane}:pause'");
        self.request(id, &line, 1, RequestKind::Pause(pane));
    }

    /// Takes the next step towards every viewer having a screen and live output.
    fn drive(&mut self, pane: u32) {
        let Some(p) = self.panes.get_mut(&pane) else {
            return;
        };
        if p.views.is_empty() {
            let client = p.client;
            self.panes.remove(&pane);
            if let Some(id) = client {
                self.quiet(id, pane);
            }
            // The listing detaches clients of sessions without open panes.
            self.list_wanted = true;
            return;
        }
        let Some(id) = p.client else { return };
        let Some(client) = self.clients.get_mut(&id).filter(|c| c.attached) else {
            return;
        };
        if p.capture.is_some() {
            return;
        }
        let waiting = p.any(ViewState::NeedsScreen);
        if p.beside_failed >= BESIDE_TRIES {
            p.all_need_screen();
        }
        let live = p.any(ViewState::Live);
        let kind = match client.flow.get(&pane).unwrap_or(&Flow::On) {
            Flow::On if !live => {
                self.pause(id, pane);
                return;
            }
            Flow::On if waiting => Kind::Beside,
            Flow::Paused if waiting => Kind::Restart,
            _ => return,
        };
        let mut line = snapshot::command(pane);
        let mut replies = snapshot::REPLIES;
        if kind == Kind::Restart {
            client.flow.insert(pane, Flow::Resuming);
            let _ = write!(line, " ; refresh-client -A '%{pane}:continue'");
            replies += 1;
        }
        let capture = self.id();
        if let Some(p) = self.panes.get_mut(&pane) {
            p.capture = Some(Capture {
                id: capture,
                asked_at: Instant::now(),
                kind,
                held: Vec::new(),
                held_bytes: 0,
                own_output: false,
                other_output: false,
                void: false,
            });
        }
        let kind = RequestKind::Capture {
            pane,
            capture,
            kind,
        };
        self.request(id, &line, replies, kind);
    }

    fn captured(
        &mut self,
        client: u64,
        pane: u32,
        capture: u64,
        kind: Kind,
        replies: Option<&[Bytes]>,
    ) {
        if kind == Kind::Restart
            && let Some(c) = self.clients.get_mut(&client)
        {
            // tmux resumes the pane last, so an error before that leaves it paused.
            let flow = if replies.is_some() {
                Flow::On
            } else {
                Flow::Paused
            };
            c.flow.insert(pane, flow);
        }
        let msgs = &self.msgs;
        let current = self
            .panes
            .get_mut(&pane)
            .filter(|p| p.capture.as_ref().is_some_and(|c| c.id == capture));
        let Some(p) = current else {
            // Its viewers left meanwhile, or new ones came.
            self.drive(pane);
            self.quiet(client, pane);
            return;
        };
        let Some(done) = p.capture.take() else { return };
        let Some(replies) = replies else {
            // Most likely the pane is gone. The listing tells, and tries again if not.
            self.list_wanted = true;
            return;
        };
        if kind == Kind::Beside && !done.void && done.own_output && done.other_output {
            let slow = done.asked_at.elapsed() > SLOW_ANSWER;
            p.beside_failed = if slow {
                BESIDE_TRIES
            } else {
                p.beside_failed + 1
            };
            self.drive(pane);
            return;
        }
        if done.void {
            self.drive(pane);
            return;
        }
        p.beside_failed = 0;
        if kind == Kind::Restart {
            p.track.gap();
        }
        let Some(screen) = snapshot::build(replies, &mut p.track) else {
            tracing::error!("tmux described pane %{pane} in an unknown form");
            self.panes.remove(&pane);
            self.quiet(client, pane);
            return;
        };
        p.after_gap = kind == Kind::Restart;
        p.shown = Some((screen.cols, screen.rows));
        p.captured_at = Instant::now();
        let at = p.captured_at;
        for view in &mut p.views {
            if view.state == ViewState::NeedsScreen {
                view.state = ViewState::Live;
                let event = PaneEvent::Snapshot {
                    cols: screen.cols,
                    rows: screen.rows,
                    data: screen.data.clone(),
                };
                view.push(pane, event, at, msgs);
            }
        }
        if done.held_bytes > HELD_BYTES {
            // tmux took long to answer and the pane is busy. Show this screen, then a newer one.
            for view in p.views.iter_mut().filter(|v| v.state == ViewState::Live) {
                view.fall_behind(pane, at, msgs);
            }
        }
        for data in done.held {
            p.deliver(pane, &data, msgs);
        }
        self.drive(pane);
    }
}

impl Pane {
    fn any(&self, state: ViewState) -> bool {
        self.views.iter().any(|v| v.state == state)
    }

    fn all_need_screen(&mut self) {
        self.beside_failed = 0;
        for view in &mut self.views {
            if view.state == ViewState::Live {
                view.state = ViewState::NeedsScreen;
            }
        }
    }

    fn deliver(&mut self, pane: u32, data: &Bytes, msgs: &mpsc::Sender<Msg>) {
        if std::mem::take(&mut self.after_gap) && matches!(data.first(), Some(0x80..=0xbf)) {
            // The start of this character came before the capture, and tmux does not mention it.
            self.all_need_screen();
        }
        self.track.feed(data);
        for view in self.views.iter_mut().filter(|v| v.state == ViewState::Live) {
            let event = PaneEvent::Output(data.clone());
            view.push(pane, event, self.captured_at, msgs);
        }
    }
}

impl Drop for View {
    fn drop(&mut self) {
        // The pump holds a sender, which would keep the viewer waiting.
        self.pump.abort();
    }
}

impl View {
    fn push(
        &mut self,
        pane: u32,
        event: PaneEvent,
        captured_at: Instant,
        msgs: &mpsc::Sender<Msg>,
    ) {
        let unread = self.events.max_capacity() - self.events.capacity();
        while self.sizes.len() > unread {
            self.bytes -= self.sizes.pop_front().unwrap_or(0);
        }
        let size = match &event {
            PaneEvent::Snapshot { data, .. } | PaneEvent::Output(data) => data.len(),
            PaneEvent::Closed => 0,
        };
        let fits = self.sizes.is_empty() || self.bytes + size <= QUEUE_BYTES;
        if fits && self.events.try_send(event).is_ok() {
            self.sizes.push_back(size);
            self.bytes += size;
            return;
        }
        // A viewer that is gone reports that itself.
        self.fall_behind(pane, captured_at, msgs);
    }

    /// Sends nothing more until the viewer has read everything, then asks for a new screen.
    fn fall_behind(&mut self, pane: u32, captured_at: Instant, msgs: &mpsc::Sender<Msg>) {
        self.state = ViewState::Behind;
        let (view, events, msgs) = (self.id, self.events.clone(), msgs.clone());
        tokio::spawn(async move {
            if events.reserve_many(events.max_capacity()).await.is_ok() {
                tokio::time::sleep_until(captured_at + CATCH_UP).await;
                // Fails only when the core has ended.
                let _ = msgs.send(Msg::CaughtUp { pane, view }).await;
            }
        });
    }
}

/// Tells every viewer that the pane is gone, however full its queue is.
fn close(pane: Pane) {
    for view in &pane.views {
        let events = view.events.clone();
        // Fails when the viewer is gone.
        tokio::spawn(async move { events.send(PaneEvent::Closed).await });
    }
}

/// False when tmux did not take it.
async fn step(core: &mpsc::Sender<Msg>, (pane, view): (u32, u64), data: Bytes, step: Step) -> bool {
    let (done, written) = oneshot::channel();
    let message = Msg::Input(Input {
        pane,
        view,
        data,
        step,
        done,
    });
    core.send(message).await.is_ok() && written.await.is_ok()
}

async fn paste(core: &mpsc::Sender<Msg>, pane: u32, view: u64, text: &[u8]) {
    let mut text = keys::pasteable(text);
    if text.is_empty() {
        return;
    }
    let buffer = format!("deskroost-{}-paste-{view}", std::process::id());
    while !text.is_empty() {
        let piece = text.split_to(keys::PIECE.min(text.len()));
        if !step(core, (pane, view), piece, Step::Collect(buffer.clone())).await {
            tracing::warn!("tmux did not take a paste, nothing was typed");
            step(core, (pane, view), Bytes::new(), Step::Discard(buffer)).await;
            return;
        }
    }
    step(core, (pane, view), Bytes::new(), Step::Release(buffer)).await;
}

/// Carries one viewer's input to the core, one piece at a time so that order is kept, and notices
/// when the viewer goes away.
async fn pump(
    pane: u32,
    view: u64,
    mut input: mpsc::Receiver<PaneInput>,
    events: mpsc::Sender<PaneEvent>,
    core: mpsc::Sender<Msg>,
) {
    let mut open = true;
    let mut pasted = Some(BytesMut::new());
    let mut next = None;
    loop {
        if next.is_none() {
            next = tokio::select! {
                // Keys sent just before the viewer left still count.
                biased;
                got = input.recv(), if open => {
                    open = got.is_some();
                    got
                }
                () = events.closed() => break,
            };
        }
        match next.take() {
            None => {}
            Some(PaneInput::Bytes(bytes)) => {
                let mut data = BytesMut::from(bytes);
                while data.len() < INPUT_BATCH && next.is_none() {
                    match input.try_recv() {
                        Ok(PaneInput::Bytes(more)) => data.extend_from_slice(&more),
                        Ok(other) => next = Some(other),
                        Err(_) => break,
                    }
                }
                let mut data = data.freeze();
                while !data.is_empty() {
                    let piece = data.split_to(keys::piece(&data));
                    if !step(&core, (pane, view), piece, Step::Type).await {
                        break;
                    }
                }
            }
            Some(PaneInput::Paste { data, last }) => {
                // Nothing of a paste that is too long is typed: half a paste is worse than none.
                pasted = pasted.filter(|p| p.len() + data.len() <= PASTE_LIMIT);
                if let Some(all) = &mut pasted {
                    all.extend_from_slice(&data);
                }
                if last {
                    match pasted.replace(BytesMut::new()) {
                        Some(all) => paste(&core, pane, view, &all).await,
                        None => tracing::warn!("a paste of more than 8 MB was refused"),
                    }
                }
            }
            Some(PaneInput::Resync) => {
                // Fails only when the core has ended, which also closes `events`.
                let _ = core.send(Msg::Resync { pane, view }).await;
            }
            Some(PaneInput::Size(size)) => {
                // The same.
                let _ = core.send(Msg::Size { pane, view, size }).await;
            }
        }
    }
    // Fails only when the core has ended.
    let _ = core.send(Msg::ViewGone { pane, view }).await;
}
