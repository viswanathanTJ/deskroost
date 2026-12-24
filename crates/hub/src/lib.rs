//! The server that browsers connect to, and the link that connects each PC's agent to it.
//!
//! See docs/superpowers/specs/2026-12-23-deskroost-backend-design.md

mod agent;
mod auth;
mod closing;
mod lanes;
pub mod link;
mod net;
mod origin;
mod routing;
mod secret;
mod socket;
mod squeeze;
mod store;
mod viewer;
mod web;

#[cfg(test)]
mod tests;

use std::{
    future::Future,
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use deskroost_proto::{Millis, PcId, PcInfo};
use tokio::{sync::Semaphore, time::MissedTickBehavior};

use crate::{
    auth::{Hasher, Limiter},
    origin::Origins,
    routing::Routing,
    secret::{Digest32, checked_label, normal_code, random_code},
    store::Store,
};

pub use crate::store::PendingPc;

#[derive(Debug, Clone)]
pub struct HubConfig {
    /// The way in for the agent on this PC and for `tailscale serve unix:/path`. Absolute, in a
    /// folder of its own with mode 0700, which is created when missing. Choose a place where no
    /// other user could create that folder first, such as `$XDG_RUNTIME_DIR/deskroost/hub.sock`.
    pub socket: PathBuf,
    /// Only for a browser on this PC during development. `None` opens no port.
    pub tcp: Option<TcpListen>,
    /// Exactly what browsers show, such as `https://laptop.example.ts.net`. No trailing slash.
    pub public_origins: Vec<String>,
    pub db_path: PathBuf,
    /// The built web app. `None` serves the API only.
    pub web_dir: Option<PathBuf>,
}

/// Any account on this PC can take a free TCP port, so a password typed there may reach someone
/// else while the hub is down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcpListen(SocketAddr);

impl TcpListen {
    pub fn loopback(address: SocketAddr) -> Result<Self, HubError> {
        if !address.ip().is_loopback() {
            return Err(HubError::Config(format!(
                "{address} is not a loopback address"
            )));
        }
        Ok(Self(address))
    }

    /// Other PCs can connect without HTTPS. Call it only when the user asked for exactly that.
    pub fn exposed(address: SocketAddr) -> Self {
        Self(address)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum HubError {
    #[error("config: {0}")]
    Config(String),
    #[error("database: {0}")]
    Database(#[from] rusqlite::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("another hub already uses {0}")]
    SocketInUse(PathBuf),
    #[error("a password is already set")]
    AlreadySetUp,
    #[error("no PC waits with this code")]
    NoSuchCode,
    #[error("no such PC")]
    NoSuchPc,
    #[error("a PC name has 1 to 64 letters, digits, spaces or ASCII signs")]
    BadName,
    #[error("another PC has this name")]
    NameTaken,
    #[error("busy, try again")]
    Busy,
    #[error("internal error")]
    Internal,
}

/// Shown once on the hub PC and typed into the browser.
#[derive(Clone)]
pub struct SetupCode {
    pub code: String,
    pub expires_at: Millis,
}

/// Times in milliseconds. Not public: tests shorten them.
#[derive(Debug, Clone)]
pub(crate) struct Tuning {
    pub setup_life: Millis,
    pub setup_tries: u32,
    pub session_idle: Millis,
    pub session_max: Millis,
    pub address_burst: f64,
    pub address_refill: Millis,
    pub total_burst: f64,
    pub total_refill: Millis,
    pub max_pending: u32,
    pub max_pending_per_address: u32,
    pub pending_life: Millis,
    pub max_viewers: usize,
    pub max_streams_per_viewer: usize,
    pub max_streams_per_pc: usize,
    pub max_requests_per_viewer: usize,
    pub max_requests_per_pc: usize,
    pub max_connections: usize,
    pub request_timeout: Duration,
    pub head_within: Duration,
    pub ping_every: Duration,
    pub dead_after: Duration,
    pub stall: Duration,
    pub viewer_stream_bytes: usize,
    pub viewer_terminal_bytes: usize,
    pub sweep_every: Duration,
    pub own_uid: u32,
    /// The only user whose `X-Forwarded-For` counts. Tailscale Serve runs as root.
    pub proxy_uid: u32,
}

const DAY: Millis = 24 * 3600 * 1000;

impl Default for Tuning {
    fn default() -> Self {
        Self {
            setup_life: 15 * 60_000,
            setup_tries: 5,
            session_idle: 7 * DAY,
            session_max: 30 * DAY,
            address_burst: 5.0,
            address_refill: 20_000,
            total_burst: 20.0,
            total_refill: 5_000,
            max_pending: 8,
            max_pending_per_address: 4,
            pending_life: 10 * 60_000,
            max_viewers: 32,
            max_streams_per_viewer: 32,
            max_streams_per_pc: 256,
            max_requests_per_viewer: 32,
            max_requests_per_pc: 64,
            max_connections: 256,
            request_timeout: Duration::from_secs(15),
            head_within: Duration::from_secs(15),
            ping_every: Duration::from_secs(10),
            dead_after: Duration::from_secs(25),
            stall: Duration::from_secs(15),
            viewer_stream_bytes: 256 * 1024,
            viewer_terminal_bytes: 4 << 20,
            sweep_every: Duration::from_secs(30),
            own_uid: socket::own_uid(),
            proxy_uid: 0,
        }
    }
}

/// Wall time, so limits keep running while a laptop sleeps.
#[derive(Default)]
pub(crate) struct Clock(AtomicI64);

impl Clock {
    pub fn now(&self) -> Millis {
        let real = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as Millis);
        real + self.0.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub fn advance(&self, by: Millis) {
        self.0.fetch_add(by, Ordering::Relaxed);
    }
}

#[derive(Clone)]
pub struct Hub(pub(crate) Arc<Inner>);

pub(crate) struct Inner {
    socket: PathBuf,
    tcp: Option<TcpListen>,
    web_dir: Option<PathBuf>,
    pub origins: Origins,
    pub policy: String,
    pub store: Store,
    pub routing: Arc<Routing>,
    pub hasher: Hasher,
    pub limiter: Mutex<Limiter>,
    pub clock: Clock,
    pub t: Arc<Tuning>,
    /// Sockets of agents nobody has approved yet.
    pub strangers: Arc<Semaphore>,
    /// Keeps approvals, revocations and reloads from overtaking each other.
    admin: tokio::sync::Mutex<()>,
    maintained: AtomicBool,
    pub extra: std::sync::OnceLock<axum::Router>,
}

#[async_trait::async_trait]
impl deskroost_proto::Pcs for Hub {
    fn pcs(&self) -> Vec<PcInfo> {
        self.0.routing.pcs()
    }
    async fn request(
        &self,
        pc: &PcId,
        req: deskroost_proto::AgentReq,
    ) -> Result<deskroost_proto::AgentReply, deskroost_proto::ApiError> {
        self.0.routing.request_from_hub(pc, req).await
    }
}

impl Hub {
    /// Adds routes under `/api/` that need a login. Call it once, before serving.
    pub fn add_routes(&self, routes: axum::Router) {
        assert!(self.0.extra.set(routes).is_ok(), "routes are added once");
    }

    /// Also used by commands in another process while the hub runs; it starts nothing.
    pub fn open(cfg: HubConfig) -> Result<Self, HubError> {
        Self::open_tuned(cfg, Tuning::default())
    }

    pub(crate) fn open_tuned(cfg: HubConfig, t: Tuning) -> Result<Self, HubError> {
        let origins = Origins::parse(&cfg.public_origins).map_err(HubError::Config)?;
        let web_dir = cfg
            .web_dir
            .map(|d| {
                d.canonicalize()
                    .map_err(|e| HubError::Config(format!("web_dir {}: {e}", d.display())))
            })
            .transpose()?;
        let store = Store::open(&cfg.db_path)?;
        let (pcs, known) =
            store.read_now(|db| Ok((store::pcs(db)?, store::known_addresses(db)?)))?;
        let t = Arc::new(t);
        let clock = Clock::default();
        Ok(Self(Arc::new(Inner {
            socket: cfg.socket,
            tcp: cfg.tcp,
            web_dir,
            policy: origins.content_security_policy(),
            origins,
            store,
            routing: Arc::new(Routing::new(pcs, t.clone())),
            hasher: Hasher::new(),
            limiter: Mutex::new(Limiter::new(known, t.clone(), clock.now())),
            clock,
            t,
            strangers: Arc::new(Semaphore::new(16)),
            admin: tokio::sync::Mutex::new(()),
            maintained: AtomicBool::new(false),
            extra: std::sync::OnceLock::new(),
        })))
    }

    // ---- for the `deskroost` command line, in this or another process

    pub async fn is_set_up(&self) -> Result<bool, HubError> {
        self.0.is_set_up().await
    }

    /// Makes a new code and cancels the one before.
    pub async fn new_setup_code(&self) -> Result<SetupCode, HubError> {
        self.make_setup_code(false).await
    }

    /// For a forgotten password: removes it, ends every session and starts the setup again.
    /// Approved PCs stay. Open sockets close at once in this process, and within about a second
    /// from another one.
    pub async fn reset_password(&self) -> Result<SetupCode, HubError> {
        let code = self.make_setup_code(true).await?;
        self.0.routing.end_sessions(|_, _| true);
        tracing::warn!("password removed, all sessions ended");
        Ok(code)
    }

    async fn make_setup_code(&self, reset: bool) -> Result<SetupCode, HubError> {
        let code = random_code(3);
        let digest = setup_digest(&code).ok_or(HubError::Internal)?;
        let expires_at = self.0.clock.now() + self.0.t.setup_life;
        let tries = self.0.t.setup_tries;
        let made = self
            .0
            .store
            .write(move |tx| {
                if reset {
                    store::remove_account(tx)?;
                }
                store::put_setup_code(tx, digest, expires_at, tries)
            })
            .await?;
        if made {
            Ok(SetupCode { code, expires_at })
        } else {
            Err(HubError::AlreadySetUp)
        }
    }

    /// Whether a PC is online is known only in the process that serves the hub.
    pub async fn pcs(&self) -> Result<Vec<PcInfo>, HubError> {
        let mut stored = self.0.store.with(|db| store::pcs(db)).await?;
        let live = self.0.routing.pcs();
        for pc in &mut stored {
            pc.online = live.iter().any(|l| l.id == pc.id && l.online);
        }
        Ok(stored)
    }

    pub async fn pending_pcs(&self) -> Result<Vec<PendingPc>, HubError> {
        let (now, t) = (self.0.clock.now(), self.0.t.clone());
        self.0
            .store
            .with(move |db| store::pending(db, now, &t))
            .await
    }

    /// `code` is the one shown on that PC.
    pub async fn approve_pc(&self, code: &str) -> Result<PcInfo, HubError> {
        let code = normal_code(code, 2).ok_or(HubError::NoSuchCode)?;
        let (now, t) = (self.0.clock.now(), self.0.t.clone());
        let _admin = self.0.admin.lock().await;
        let pc = self
            .0
            .store
            .write(move |tx| store::approve(tx, &code, now, &t))
            .await?
            .ok_or(HubError::NoSuchCode)?;
        self.0.routing.add_pc(pc.clone());
        tracing::info!(pc = %pc.id, "PC approved");
        Ok(pc)
    }

    /// Names are unique without regard to case.
    pub async fn rename_pc(&self, pc: &PcId, name: &str) -> Result<(), HubError> {
        let name = checked_label(name).ok_or(HubError::BadName)?;
        let (id, new) = (pc.clone(), name.clone());
        let _admin = self.0.admin.lock().await;
        self.0
            .store
            .write(move |tx| store::rename(tx, &id, &new))
            .await??;
        self.0.routing.rename_pc(pc, name);
        Ok(())
    }

    /// Closes the link at once in this process, and within about a second from another one.
    pub async fn revoke_pc(&self, pc: &PcId) -> Result<(), HubError> {
        let id = pc.clone();
        let _admin = self.0.admin.lock().await;
        let done = self.0.store.with(move |db| store::revoke(db, &id)).await?;
        self.0.routing.remove_pc(pc);
        if !done {
            return Err(HubError::NoSuchPc);
        }
        tracing::info!(pc = %pc, "PC revoked");
        Ok(())
    }

    // ---- serving

    pub async fn serve(
        &self,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> Result<(), HubError> {
        self.bind().await?.serve(shutdown).await
    }

    /// Takes the socket and, if configured, the TCP port. For a caller that must know when agents
    /// can connect, or which port port 0 became.
    pub async fn bind(&self) -> Result<Bound, HubError> {
        let doors = net::bind(&self.0.socket, self.0.tcp.map(|t| t.0), &self.0.t).await?;
        tracing::info!(socket = %self.0.socket.display(), "hub listens");
        if let Some(address) = doors.tcp_address() {
            tracing::info!(%address, "hub listens on TCP too");
            if !address.ip().is_loopback() {
                tracing::warn!(%address, "the hub can be reached from other PCs without a proxy");
            }
        }
        Ok(Bound {
            hub: self.clone(),
            doors,
        })
    }
}

/// A hub that has its socket. Connections wait until [`Bound::serve`].
pub struct Bound {
    hub: Hub,
    doors: net::Doors,
}

impl Bound {
    pub fn tcp_address(&self) -> Option<SocketAddr> {
        self.doors.tcp_address()
    }

    pub async fn serve(
        self,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> Result<(), HubError> {
        self.hub.0.start_maintenance();
        net::serve(self.hub, self.doors, shutdown).await
    }
}

pub(crate) fn setup_digest(typed: &str) -> Option<Digest32> {
    normal_code(typed, 3).map(|c| Digest32::of("setup", c.as_bytes()))
}

impl Inner {
    /// Always asks the database: another process may have reset the password.
    pub async fn is_set_up(&self) -> Result<bool, HubError> {
        Ok(self.store.password().await?.is_some())
    }

    pub fn limiter(&self) -> std::sync::MutexGuard<'_, Limiter> {
        self.limiter.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub async fn session_valid(&self, session: Digest32) -> Result<bool, HubError> {
        let (now, t) = (self.clock.now(), self.t.clone());
        self.store
            .with(move |db| store::use_session(db, session, now, &t))
            .await
    }

    /// Makes the running hub agree with the database.
    pub async fn reload(&self) -> Result<(), HubError> {
        let _admin = self.admin.lock().await;
        // A viewer that connects during the query may be missing in its result.
        let before = self.routing.next_serial();
        let used = self.routing.used_sessions();
        let (now, t) = (self.clock.now(), self.t.clone());
        let (pcs, sessions) = self
            .store
            .with(move |db| {
                for session in used {
                    store::use_session(db, session, now, &t)?;
                }
                Ok((store::pcs(db)?, store::live_sessions(db, now, &t)?))
            })
            .await?;
        self.routing.follow(pcs);
        self.routing
            .end_sessions(|session, serial| serial < before && !sessions.contains(session));
        Ok(())
    }

    fn start_maintenance(self: &Arc<Self>) {
        if self.maintained.swap(true, Ordering::Relaxed) {
            return;
        }
        let hub = Arc::downgrade(self);
        let sweep_every = self.t.sweep_every;
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
            let mut version = None;
            let mut swept = tokio::time::Instant::now();
            loop {
                tick.tick().await;
                let Some(hub) = hub.upgrade() else { return };
                let result = async {
                    let new = hub.store.external_version().await?;
                    let changed = version.is_some_and(|v| v != new);
                    if changed || version.is_none() || swept.elapsed() >= sweep_every {
                        hub.reload().await?;
                        swept = tokio::time::Instant::now();
                    }
                    version = Some(new);
                    Ok::<_, HubError>(())
                };
                if let Err(e) = result.await {
                    tracing::error!("hub upkeep failed: {e}");
                }
            }
        });
    }
}
