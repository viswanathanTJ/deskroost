//! One PC as the hub sees it: the other crates behind [`AgentBackend`].

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use async_trait::async_trait;
use deskroost_claude::{Change, ClaudeConfig, ClaudeMonitor};
use deskroost_files::{Files, FilesConfig};
use deskroost_metrics::{Metrics, MetricsConfig, end_process};
use deskroost_power::{Power, PowerConfig};
use deskroost_proto::{
    AgentBackend, AgentEvent, AgentReply, AgentReq, ApiError, PaneId, PaneStream, TmuxTree,
    WindowId,
};
use deskroost_shell::Shells;
use deskroost_space::{Space, SpaceConfig};
use deskroost_tmux::{TmuxServer, TmuxTarget};
use tokio::sync::{Notify, broadcast};
use tokio::task::spawn_blocking;

use crate::once::Once;
use crate::sleep::Naps;
use crate::{git, talk};

/// Memory per chat changes without any announcement.
const CHATS_EVERY: Duration = Duration::from_secs(5);
/// How often tmux-continuum may look whether its time to save has come.
const SAVE_EVERY: Duration = Duration::from_secs(60);

pub struct AgentConfig {
    pub tmux: TmuxTarget,
    pub claude: ClaudeConfig,
    pub metrics: MetricsConfig,
    pub runs_hub: bool,
    pub home: PathBuf,
    pub data: PathBuf,
}

pub struct LocalPc {
    tmux: TmuxServer,
    shells: Shells,
    home: PathBuf,
    claude: Arc<ClaudeMonitor>,
    naps: Arc<Naps>,
    said: Once,
    metrics: Arc<Metrics>,
    files: Arc<Files>,
    space: Arc<Space>,
    /// Set right after the start: it needs the PC it belongs to.
    power: OnceLock<Arc<Power>>,
    events: broadcast::Sender<AgentEvent>,
    watched: AtomicBool,
    /// Hubs where somebody looks at this PC.
    watching: Mutex<usize>,
    watch_started: Notify,
}

impl LocalPc {
    pub async fn start(cfg: AgentConfig) -> anyhow::Result<Arc<Self>> {
        let (runs_hub, home, data) = (cfg.runs_hub, cfg.home, cfg.data);
        let (claude, metrics) = spawn_blocking(move || {
            anyhow::Ok((
                ClaudeMonitor::start(cfg.claude)?,
                Metrics::start(cfg.metrics)?,
            ))
        })
        .await??;
        let tmux = TmuxServer::start(cfg.tmux).await?;
        let (claude, metrics) = (Arc::new(claude), Arc::new(metrics));
        let pc = Arc::new(Self {
            naps: Naps::start(tmux.clone(), claude.clone(), metrics.clone(), &data),
            said: Once::default(),
            tmux,
            shells: Shells::start(),
            home: home.clone(),
            claude,
            metrics,
            files: Files::start(FilesConfig {
                home: home.clone(),
                data: data.clone(),
            })
            .await?,
            space: Space::start(SpaceConfig {
                home: home.clone(),
                data: data.clone(),
            })
            .await?,
            power: OnceLock::new(),
            events: broadcast::channel(64).0,
            watched: AtomicBool::new(false),
            watching: Mutex::new(0),
            watch_started: Notify::new(),
        });
        let me: Weak<dyn AgentBackend> = Arc::<Self>::downgrade(&pc);
        let power = Power::start(PowerConfig {
            runs_hub,
            home,
            data,
            pc: me,
        })
        .await?;
        let _ = pc.power.set(power);
        tokio::spawn(push_events(Arc::downgrade(&pc)));
        tokio::spawn(save_layout(Arc::downgrade(&pc)));
        Ok(pc)
    }

    /// Every terminal: the tmux sessions, then the normal ones.
    fn tree(&self) -> TmuxTree {
        let mut tree = self.tmux.tree();
        tree.sessions.extend(self.shells.session());
        tree
    }

    /// Where a new terminal opens.
    fn start_in(&self, beside: Option<&PaneId>, folder: Option<&str>) -> Result<PathBuf, ApiError> {
        if let Some(folder) = folder {
            return existing(folder);
        }
        let near = beside.and_then(|pane| {
            self.shells.folder(pane).or_else(|| {
                let tree = self.tmux.tree();
                let windows = tree.sessions.iter().flat_map(|s| &s.windows);
                let found = windows.flat_map(|w| &w.panes).find(|p| p.id == *pane)?;
                Some(PathBuf::from(&found.cwd))
            })
        });
        Ok(near
            .filter(|f| f.is_dir())
            .unwrap_or_else(|| self.home.clone()))
    }

    fn send(&self, event: AgentEvent) {
        // No receiver means no hub link right now. A viewer asks for the state when it returns.
        let _ = self.events.send(event);
    }

    async fn send_chats(&self) {
        match self.request(AgentReq::Chats).await {
            Ok(AgentReply::Chats(chats)) => self.send(AgentEvent::Chats(chats)),
            Ok(_) => {}
            Err(e) => tracing::warn!("cannot list chats: {e}"),
        }
    }

    async fn send_limits(&self) {
        match self.request(AgentReq::Limits).await {
            Ok(AgentReply::Limits(limits)) => self.send(AgentEvent::Limits(limits)),
            Ok(_) => {}
            Err(e) => tracing::warn!("cannot read limits: {e}"),
        }
    }
}

/// Else the tabs of someone who uses only DeskRoost are not there after a restart of the PC.
async fn save_layout(pc: Weak<LocalPc>) {
    loop {
        tokio::time::sleep(SAVE_EVERY).await;
        let Some(tmux) = pc.upgrade().map(|pc| pc.tmux.clone()) else {
            return;
        };
        // Without a server there is nothing to save.
        if let Err(e) = tmux.save_layout().await {
            tracing::debug!("tmux-continuum was not run: {e}");
        }
    }
}

/// Sends changes while somebody looks at this PC, and everything once when they start to.
async fn push_events(pc: std::sync::Weak<LocalPc>) {
    let Some(first) = pc.upgrade() else { return };
    let mut tree = first.tmux.watch();
    let mut shells = first.shells.watch();
    let mut sample = first.metrics.watch();
    let mut claude = first.claude.changes();
    let mut files = first.files.watch();
    let mut space = first.space.watch();
    let Some(mut power) = first.power.get().map(|p| p.watch()) else {
        return;
    };
    drop(first);
    let mut every = tokio::time::interval(CHATS_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut all = true;
    loop {
        let Some(this) = pc.upgrade() else { return };
        if !this.watched.load(Ordering::Acquire) {
            this.watch_started.notified().await;
            all = true;
        }
        if std::mem::take(&mut all) {
            tree.mark_changed();
            sample.mark_changed();
            files.mark_changed();
            space.mark_changed();
            power.mark_changed();
            this.send_limits().await;
        }
        tokio::select! {
            r = tree.changed() => {
                if r.is_err() { return }
                tree.borrow_and_update();
                this.send(AgentEvent::Tmux(this.tree()));
                this.send_chats().await;
            }
            r = shells.changed() => {
                if r.is_err() { return }
                shells.borrow_and_update();
                this.send(AgentEvent::Tmux(this.tree()));
            }
            r = sample.changed() => {
                if r.is_err() { return }
                let now = sample.borrow_and_update().clone();
                this.send(AgentEvent::Sample(now));
            }
            r = files.changed() => {
                if r.is_err() { return }
                let now = files.borrow_and_update().clone();
                this.send(AgentEvent::Files(now));
            }
            r = space.changed() => {
                if r.is_err() { return }
                let now = space.borrow_and_update().clone();
                this.send(AgentEvent::Space(now));
            }
            r = power.changed() => {
                if r.is_err() { return }
                let now = power.borrow_and_update().clone();
                this.send(AgentEvent::Power(now));
            }
            change = claude.recv() => match change {
                Ok(Change::Chats) => this.send_chats().await,
                Ok(Change::Limits) => this.send_limits().await,
                // The viewer asks for usage when it opens that screen.
                Ok(Change::Usage) => {}
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    this.send_chats().await;
                    this.send_limits().await;
                }
                Err(broadcast::error::RecvError::Closed) => return,
            },
            () = this.naps.changed.notified() => this.send_chats().await,
            _ = every.tick() => this.send_chats().await,
            // Another hub has somebody new, who knows nothing yet.
            () = this.watch_started.notified() => all = true,
        }
    }
}

#[async_trait]
impl AgentBackend for LocalPc {
    async fn request(&self, req: AgentReq) -> Result<AgentReply, ApiError> {
        // Claude chats are typed to through tmux, so only its panes can have one.
        let tree = self.tmux.tree();
        let req = match req {
            AgentReq::Tmux => return Ok(AgentReply::Tmux(self.tree())),
            AgentReq::NewWindow {
                session,
                beside,
                folder,
            } => {
                let folder = folder
                    .map(|f| existing(&f).and_then(for_tmux))
                    .transpose()?;
                let made = self
                    .tmux
                    .new_window(&session, &beside, folder.as_deref())
                    .await?;
                return Ok(AgentReply::Created(made));
            }
            AgentReq::NewSession { beside, folder } => {
                let folder = self.start_in(beside.as_ref(), folder.as_deref())?;
                let made = self.tmux.new_session(&for_tmux(folder)?).await?;
                return Ok(AgentReply::Created(made));
            }
            AgentReq::NewShell { beside, folder } => {
                let folder = self.start_in(beside.as_ref(), folder.as_deref())?;
                let made = self.shells.open_new(folder).await?;
                return Ok(AgentReply::Created(made));
            }
            AgentReq::SplitPane { pane, below } => {
                if deskroost_shell::is_shell(&pane) {
                    return Err(ApiError::Unavailable(
                        "only tmux windows can be split".into(),
                    ));
                }
                let made = self.tmux.split_pane(&pane, below).await?;
                return Ok(AgentReply::Created(made));
            }
            AgentReq::Files(req) => return self.files.request(req).await.map(AgentReply::Files),
            AgentReq::Space(req) => return self.space.request(req).await.map(AgentReply::Space),
            AgentReq::Power(req) => {
                let power = self.power.get();
                let power = power.ok_or_else(|| ApiError::Unavailable("still starting".into()))?;
                return power.request(req).await.map(AgentReply::Power);
            }
            AgentReq::Sleep(mut req) => {
                let once = match &mut req {
                    deskroost_proto::sleep::Req::Wake { once, .. } => once.take(),
                    _ => None,
                };
                let naps = self.naps.clone();
                let work = async move { naps.answer(req).await.map(AgentReply::Sleep) };
                return match once {
                    Some(name) => self.said.run(name, work).await,
                    None => work.await,
                };
            }
            AgentReq::Talk(mut req) => {
                let once = match &mut req {
                    deskroost_proto::talk::Req::Say { once, .. } => once.take(),
                    _ => None,
                };
                let (naps, tmux) = (self.naps.clone(), self.tmux.clone());
                let claude = self.claude.clone();
                let work = async move {
                    let req = match naps.before(req).await? {
                        Some(req) => req,
                        // It sleeps, and gets the message when it is awake.
                        None => return Ok(AgentReply::Talk(deskroost_proto::talk::Reply::Done)),
                    };
                    talk::answer(&tmux, &claude, req)
                        .await
                        .map(AgentReply::Talk)
                };
                return match once {
                    Some(name) => self.said.run(name, work).await,
                    None => work.await,
                };
            }
            AgentReq::Git(req) => return git::answer(req).await.map(AgentReply::Git),
            AgentReq::MoveWindow {
                window,
                beside,
                after,
            } => {
                let is_shell = |w: &WindowId| deskroost_shell::is_shell(&PaneId(w.0.clone()));
                match (is_shell(&window), is_shell(&beside)) {
                    (true, true) => self.shells.move_beside(&window.0, &beside.0, after)?,
                    (false, false) => self.tmux.move_window(&window, &beside, after).await?,
                    _ => return Err(ApiError::BadRequest("not in the same session".into())),
                }
                return Ok(AgentReply::Done);
            }
            AgentReq::CloseWindow { window } => {
                if deskroost_shell::is_shell(&PaneId(window.0.clone())) {
                    self.shells.close(&window.0)?;
                    return Ok(AgentReply::Done);
                }
                self.tmux.close_window(&window).await?;
                return Ok(AgentReply::Done);
            }
            AgentReq::ClosePane { pane } => {
                if deskroost_shell::is_shell(&pane) {
                    self.shells.close(&pane.0)?;
                    return Ok(AgentReply::Done);
                }
                self.tmux.close_pane(&pane).await?;
                return Ok(AgentReply::Done);
            }
            AgentReq::EndProcess {
                pid,
                start_ticks,
                force,
            } => {
                let tree = self.tree();
                let windows = tree.sessions.iter().flat_map(|s| &s.windows);
                let shells: Vec<u32> = windows.flat_map(|w| &w.panes).map(|p| p.pid).collect();
                self.naps.ends(pid);
                let claude = self.claude.clone();
                let end = move || {
                    if !force && claude.stop_in_service(pid, start_ticks) {
                        return Ok(());
                    }
                    end_process(pid, start_ticks, force, &shells)
                };
                spawn_blocking(end)
                    .await
                    .map_err(|_| ApiError::Internal)??;
                return Ok(AgentReply::Done);
            }
            other => other,
        };
        let (claude, metrics) = (self.claude.clone(), self.metrics.clone());
        let mut reply = spawn_blocking(move || {
            anyhow::Ok(match req {
                AgentReq::Tmux
                | AgentReq::NewWindow { .. }
                | AgentReq::NewSession { .. }
                | AgentReq::NewShell { .. }
                | AgentReq::SplitPane { .. }
                | AgentReq::MoveWindow { .. }
                | AgentReq::CloseWindow { .. }
                | AgentReq::ClosePane { .. }
                | AgentReq::EndProcess { .. }
                | AgentReq::Files(_)
                | AgentReq::Space(_)
                | AgentReq::Power(_)
                | AgentReq::Talk(_)
                | AgentReq::Git(_)
                | AgentReq::Sleep(_) => {
                    unreachable!("answered above")
                }
                AgentReq::Chats => AgentReply::Chats(claude.chats(&tree)),
                AgentReq::Usage { from, to } => AgentReply::Usage(claude.usage(from, to)),
                AgentReq::Limits => AgentReply::Limits(claude.limits()),
                AgentReq::Sample => AgentReply::Sample(metrics.latest()),
                AgentReq::Processes => AgentReply::Processes(metrics.processes()?),
                AgentReq::History { from, to } => AgentReply::History(metrics.history(from, to)?),
                AgentReq::ProcessesAt { at } => {
                    let (at, processes) = metrics.processes_at(at)?;
                    AgentReply::ProcessesAt { at, processes }
                }
            })
        })
        .await
        .map_err(anyhow::Error::from)
        .flatten()
        .map_err(|e| {
            tracing::error!("request failed: {e:#}");
            ApiError::Internal
        })?;
        if let AgentReply::Chats(chats) = &mut reply {
            talk::count_running(&self.tmux, &self.claude, chats).await;
            self.naps.follow_terminals().await;
            self.naps.follow_copies(chats).await;
            self.naps.follow_service(chats).await;
            self.naps.add_to(chats, &self.tmux.tree());
        }
        Ok(reply)
    }

    async fn open_pane(&self, pane: PaneId) -> Result<PaneStream, ApiError> {
        if deskroost_screen::is_screen(&pane) {
            return deskroost_screen::open(&pane).await;
        }
        if deskroost_shell::is_shell(&pane) {
            return self.shells.open(&pane);
        }
        let stream = self.tmux.open_pane(pane.clone()).await?;
        self.naps.viewed(pane, &stream);
        Ok(stream)
    }

    fn events(&self) -> broadcast::Receiver<AgentEvent> {
        self.events.subscribe()
    }

    fn set_watched(&self, watched: bool) {
        self.metrics.set_watched(watched);
        self.watched.store(watched, Ordering::Release);
        if watched {
            self.watch_started.notify_one();
        }
    }
}

/// This PC as one of its hubs has it. Each hub says only whether its own viewers look here.
pub struct Seat {
    pc: Arc<LocalPc>,
    watched: AtomicBool,
}
impl Seat {
    pub fn new(pc: Arc<LocalPc>) -> Self {
        Self {
            pc,
            watched: AtomicBool::new(false),
        }
    }
}
impl Drop for Seat {
    fn drop(&mut self) {
        self.set_watched(false);
    }
}

#[async_trait]
impl AgentBackend for Seat {
    async fn request(&self, req: AgentReq) -> Result<AgentReply, ApiError> {
        self.pc.request(req).await
    }
    async fn open_pane(&self, pane: PaneId) -> Result<PaneStream, ApiError> {
        self.pc.open_pane(pane).await
    }
    fn events(&self) -> broadcast::Receiver<AgentEvent> {
        self.pc.events()
    }
    fn set_watched(&self, watched: bool) {
        let mut n = self
            .pc
            .watching
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.watched.swap(watched, Ordering::AcqRel) == watched {
            return;
        }
        if watched {
            *n += 1;
        } else {
            *n -= 1;
        }
        // Under the lock, so that the last word is the right one.
        if watched || *n == 0 {
            self.pc.set_watched(*n > 0);
        }
    }
}

/// A terminal would quietly start in the home folder instead.
fn existing(folder: &str) -> Result<PathBuf, ApiError> {
    let path = deskroost_proto::files::decode(folder)
        .ok_or_else(|| ApiError::BadRequest("folder".into()))?;
    if !path.is_dir() {
        return Err(ApiError::NotFound("this folder".into()));
    }
    Ok(path)
}
fn for_tmux(folder: PathBuf) -> Result<String, ApiError> {
    folder
        .into_os_string()
        .into_string()
        .map_err(|_| ApiError::Unavailable("tmux cannot start in a folder with this name".into()))
}
