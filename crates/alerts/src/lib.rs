//! Watches every PC beside the hub and tells the user on the channels of their choice.

mod bot;
mod clock;
mod curl;
mod engine;
mod model;
mod push;
mod services;
mod store;
mod text;
mod watch;
mod web;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result};
use deskroost_proto::{Limits, Millis, PcId, Pcs};
use tokio::sync::{Notify, watch as signal};

use clock::Clock;
use engine::Engine;
use model::{Channel, HOUR, Kind, MINUTE, Secret, Settings, Setup};
use push::{Device, Sent};
use services::{Failure, Services};
use store::{Delivery, Store};
use text::{Message, PcNow, State};

pub struct AlertsConfig {
    pub db_path: PathBuf,
    /// `https://…` of the hub that sends the alerts while it can be reached.
    pub after: Option<String>,
}

/// Runs beside the hub and watches every PC.
pub struct Alerts {
    pcs: Arc<dyn Pcs>,
    clock: Clock,
    services: Services,
    live: Mutex<Live>,
    other: Option<Other>,
    /// A message may wait for this channel.
    wake: BTreeMap<Kind, Notify>,
    /// Raised when the Telegram setup changes.
    bot: signal::Sender<u64>,
    /// Two readers of one bot disturb each other.
    finding: tokio::sync::Mutex<()>,
}

/// Another hub that watches the same PCs and sends the alerts.
struct Other {
    address: String,
    /// When it answered last. 0 while it is known to be away.
    seen: AtomicI64,
}
/// A short trouble of the network is no reason to send everything twice.
const AWAY_AFTER: Millis = 45_000;

struct Live {
    store: Store,
    settings: Settings,
    channels: BTreeMap<Kind, Channel>,
    engine: Engine,
    engine_saved: String,
    seen: BTreeMap<PcId, PcNow>,
    limits: BTreeMap<String, Limits>,
    /// When the chats that work now were given their task, by PC and process.
    working: BTreeMap<(PcId, u32), Millis>,
    /// Browsers that get notifications while DeskRoost is closed.
    devices: Vec<Device>,
    push_key: Secret,
    /// Setups that are not finished. They are never stored.
    pending: BTreeMap<Kind, Pending>,
    /// Why commands get no answer now.
    bot_problem: Option<String>,
}
struct Pending {
    setup: Setup,
    since: Millis,
    /// Next Telegram message to read.
    offset: i64,
}

/// For other parts of the hub, such as the power schedule.
#[derive(Debug, Clone, Default)]
pub struct Notice {
    pub pc: Option<PcId>,
    /// Short and without the name of the PC.
    pub title: String,
    /// Goes to outside services: no paths, commands or chat text.
    pub lines: Vec<String>,
    /// Comes through in quiet hours.
    pub urgent: bool,
}

/// Pauses before the next try. After the last one the message is dropped.
const TRIES: [Millis; 7] = [
    15_000,
    MINUTE,
    3 * MINUTE,
    10 * MINUTE,
    30 * MINUTE,
    HOUR,
    2 * HOUR,
];
/// Old news is not sent.
const TOO_OLD: Millis = 6 * HOUR;
/// From here on a message says that it is late.
const LATE: Millis = 5 * MINUTE;
const EVERY: Duration = Duration::from_secs(15);
/// Chat services limit how fast one sender may write.
const BETWEEN: Duration = Duration::from_millis(1100);

#[derive(Debug, PartialEq, Eq)]
enum Next {
    Sent,
    NotBefore(Millis),
    Nothing,
}

impl Alerts {
    pub async fn start(cfg: AlertsConfig, pcs: Arc<dyn Pcs>) -> Result<Arc<Self>> {
        let services = match std::env::var(services::TEST_SERVER) {
            Ok(server) => {
                tracing::warn!("alerts go to the test server {server}");
                Services::test(&server)?
            }
            Err(_) => Services::real(),
        };
        let alerts = Self::open(cfg, pcs, Clock::system(), services).await?;
        tokio::spawn(alerts.clone().watch());
        tokio::spawn(alerts.clone().answer());
        for kind in Kind::SENT {
            tokio::spawn(alerts.clone().deliver(kind));
        }
        tokio::spawn(alerts.clone().deliver_push());
        if alerts.other.is_some() {
            tokio::spawn(alerts.clone().look_for_other());
        }
        Ok(alerts)
    }

    async fn open(
        cfg: AlertsConfig,
        pcs: Arc<dyn Pcs>,
        clock: Clock,
        services: Services,
    ) -> Result<Arc<Self>> {
        let now = clock.now();
        let other = cfg.after.map(|a| Other {
            address: a.trim_end_matches('/').to_owned(),
            seen: AtomicI64::new(now),
        });
        let live = tokio::task::spawn_blocking(move || -> Result<Live> {
            let store = Store::open(&cfg.db_path)?;
            let saved = store.text("engine")?.unwrap_or_default();
            let engine = if saved.is_empty() {
                Engine::default()
            } else {
                Engine::load(&saved, now).context("cannot read the saved state of the rules")?
            };
            let channels = store.channels()?;
            let mut settings: Settings = store.get("settings")?.unwrap_or_default();
            if settings.upgrade(&channels.keys().copied().collect()) {
                store.put("settings", &settings)?;
            }
            let push_key = match store.get("push key")? {
                Some(key) => key,
                None => {
                    let key = push::new_key()?;
                    store.put("push key", &key)?;
                    key
                }
            };
            Ok(Live {
                settings,
                channels,
                devices: store.get("push devices")?.unwrap_or_default(),
                push_key,
                working: BTreeMap::new(),
                engine,
                engine_saved: saved,
                seen: BTreeMap::new(),
                limits: BTreeMap::new(),
                pending: BTreeMap::new(),
                bot_problem: None,
                store,
            })
        })
        .await??;
        Ok(Arc::new(Self {
            pcs,
            clock,
            services,
            live: Mutex::new(live),
            other,
            wake: Kind::ALL.map(|k| (k, Notify::new())).into(),
            bot: signal::channel(0).0,
            finding: tokio::sync::Mutex::new(()),
        }))
    }

    /// Everything under `/api/alerts`. The hub adds the login check.
    pub fn routes(self: &Arc<Self>) -> axum::Router {
        web::routes(self.clone())
    }

    /// Sends a message of another part of DeskRoost to every connected channel and keeps it in the history.
    pub async fn notify(self: &Arc<Self>, notice: Notice) -> Result<()> {
        let pc = notice.pc.as_ref().and_then(|id| {
            let pcs = self.pcs.pcs();
            pcs.into_iter().find(|p| p.id == *id).map(|p| p.name)
        });
        let pc = pc.as_deref().map(text::clean);
        let message = Message {
            title: match &pc {
                Some(pc) => format!("{pc}: {}", notice.title),
                None => notice.title,
            },
            lines: notice.lines,
            good: false,
            at: self.clock.now(),
            pc,
            rule: None,
            state: State::Info,
            pane: None,
        };
        self.work(move |a, live| {
            let kinds: Vec<Kind> = live.channels.keys().copied().collect();
            let Live {
                store,
                channels,
                settings,
                ..
            } = live;
            store.all(|store| {
                let event = store.add_event(&message, "info")?;
                for kind in kinds {
                    a.queue(
                        store,
                        channels,
                        settings,
                        kind,
                        event,
                        &message,
                        notice.urgent,
                    )?;
                }
                Ok(())
            })
        })
        .await?;
        self.wake_all();
        Ok(())
    }

    /// Runs on a thread that may wait for the disk.
    async fn work<T: Send + 'static>(
        self: &Arc<Self>,
        job: impl FnOnce(&Self, &mut Live) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut live = this.live.lock().unwrap_or_else(PoisonError::into_inner);
            job(&this, &mut live)
        })
        .await?
    }

    fn quiet_now(&self, settings: &Settings, channel: &Channel) -> bool {
        channel.follow_quiet && settings.quiet.covers(self.clock.minute(self.clock.now()))
    }

    #[expect(clippy::too_many_arguments, reason = "borrowed parts of one state")]
    fn queue(
        &self,
        store: &Store,
        channels: &BTreeMap<Kind, Channel>,
        settings: &Settings,
        kind: Kind,
        event: i64,
        message: &Message,
        urgent: bool,
    ) -> Result<()> {
        let Some(channel) = channels.get(&kind) else {
            return Ok(());
        };
        let state = if channel.muted(self.clock.now()) {
            Delivery::Muted
        } else if self.other_sends() {
            Delivery::Other
        } else if !urgent && self.quiet_now(settings, channel) {
            Delivery::Held
        } else {
            Delivery::Waiting
        };
        store.add_delivery(Some(event), kind, message, state)
    }

    fn other_sends(&self) -> bool {
        self.other
            .as_ref()
            .is_some_and(|o| o.seen.load(Ordering::Acquire) > 0)
    }

    async fn look_for_other(self: Arc<Self>) {
        loop {
            if let Err(e) = self.look_once().await {
                tracing::error!("alerts of the other hub were not taken over: {e:#}");
            }
            tokio::time::sleep(EVERY).await;
        }
    }

    async fn look_once(self: &Arc<Self>) -> Result<()> {
        let Some(other) = &self.other else {
            return Ok(());
        };
        let url = format!("{}/api/session", other.address);
        let answer = self.services.web(&url, 8).run().await;
        let now = self.clock.now();
        if answer.is_ok_and(|a| a.status == 200) {
            if other.seen.swap(now, Ordering::AcqRel) == 0 {
                tracing::info!("the other hub is back and sends the alerts");
            }
            return Ok(());
        }
        let seen = other.seen.load(Ordering::Acquire);
        if seen == 0 || now - seen < AWAY_AFTER {
            return Ok(());
        }
        tracing::info!("the other hub is away, alerts are sent from here");
        let taken = self.work(move |a, live| {
            // Together with `queue`, which runs under the same lock: nothing falls in between.
            if let Some(o) = &a.other {
                o.seen.store(0, Ordering::Release);
            }
            live.store.take_over(seen, now)
        });
        taken.await?;
        self.wake_all();
        Ok(())
    }

    fn wake_all(&self) {
        for w in self.wake.values() {
            w.notify_one();
        }
    }

    // -------------------------------------------------------- sending

    async fn deliver(self: Arc<Self>, kind: Kind) {
        loop {
            let wait = match self.deliver_one(kind).await {
                Ok(Next::Sent) => {
                    tokio::time::sleep(BETWEEN).await;
                    continue;
                }
                Ok(Next::NotBefore(at)) => (at - self.clock.now()).clamp(1000, HOUR) as u64,
                Ok(Next::Nothing) => HOUR as u64,
                Err(e) => {
                    tracing::error!("messages for {} are stuck: {e:#}", kind.id());
                    MINUTE as u64
                }
            };
            if let Some(wake) = self.wake.get(&kind) {
                let _ = tokio::time::timeout(Duration::from_millis(wait), wake.notified()).await;
            }
        }
    }

    async fn deliver_push(self: Arc<Self>) {
        loop {
            let wait = match self.push_one().await {
                Ok(Next::Sent) => continue,
                Ok(Next::NotBefore(at)) => (at - self.clock.now()).clamp(1000, HOUR) as u64,
                Ok(Next::Nothing) => HOUR as u64,
                Err(e) => {
                    tracing::error!("notifications are stuck: {e:#}");
                    MINUTE as u64
                }
            };
            if let Some(wake) = self.wake.get(&Kind::Browser) {
                let _ = tokio::time::timeout(Duration::from_millis(wait), wake.notified()).await;
            }
        }
    }

    /// Sends one message to one browser. Each browser has its own place in the list of messages.
    async fn push_one(self: &Arc<Self>) -> Result<Next> {
        let now = self.clock.now();
        let found = self
            .work(move |_, live| {
                let mut later = None;
                for d in &live.devices {
                    let Some((id, message)) = live.store.next_push(d.last, now - TOO_OLD)? else {
                        continue;
                    };
                    if d.next_at <= now {
                        return Ok(Ok((live.push_key.clone(), d.clone(), id, message)));
                    }
                    later = Some(later.map_or(d.next_at, |l: Millis| l.min(d.next_at)));
                }
                Ok(Err(later.map_or(Next::Nothing, Next::NotBefore)))
            })
            .await?;
        let (key, device, id, message) = match found {
            Ok(found) => found,
            Err(other) => return Ok(other),
        };
        let sent = self.services.push(&key, &device, id, &message, now).await;
        self.work(move |a, live| {
            let now = a.clock.now();
            let mut devices = live.devices.clone();
            // It may have been turned off meanwhile.
            let Some(at) = devices.iter().position(|d| d.id == device.id) else {
                return Ok(());
            };
            let d = &mut devices[at];
            let mut arrived = false;
            match sent {
                Sent::Done => {
                    arrived = true;
                    (d.last, d.tries, d.next_at, d.failed) = (id, 0, 0, None);
                }
                Sent::Gone => {
                    tracing::info!("a browser does not take notifications any more");
                    devices.remove(at);
                }
                Sent::Failed(failure) => {
                    let pause = match &failure {
                        Failure::Later(_, after) => TRIES
                            .get(d.tries as usize)
                            .map(|p| (*p).max(after.unwrap_or(0).min(3600) as Millis * 1000)),
                        Failure::Never(_) => None,
                    };
                    let why = failure.text();
                    tracing::warn!("a notification was not delivered: {why}");
                    match pause {
                        Some(pause) => {
                            d.tries += 1;
                            d.next_at = now + pause;
                        }
                        None => (d.last, d.tries, d.next_at) = (id, 0, 0),
                    }
                    d.failed = Some(why);
                }
            }
            live.store.put("push devices", &devices)?;
            live.devices = devices;
            if arrived {
                live.store.arrived(id)?;
                if let Some(c) = live.channels.get_mut(&Kind::Browser) {
                    c.last_sent = Some(now);
                    live.store.put_channel(c)?;
                }
            }
            Ok(())
        })
        .await?;
        Ok(Next::Sent)
    }

    /// Tries the oldest message of a channel.
    async fn deliver_one(self: &Arc<Self>, kind: Kind) -> Result<Next> {
        let now = self.clock.now();
        let found = self
            .work(move |_, live| {
                let Some(next) = live.store.next_waiting(kind)? else {
                    return Ok(Err(Next::Nothing));
                };
                let Some(channel) = live.channels.get(&kind) else {
                    live.store
                        .finish(next.id, "dropped", Some("The channel was removed."))?;
                    return Ok(Err(Next::NotBefore(now)));
                };
                if channel.muted(now) {
                    live.store.finish(next.id, "muted", None)?;
                    return Ok(Err(Next::NotBefore(now)));
                }
                if next.next_at > now {
                    return Ok(Err(Next::NotBefore(next.next_at)));
                }
                Ok(Ok((
                    next,
                    channel.setup.clone(),
                    live.settings.address.clone(),
                )))
            })
            .await?;
        let (next, setup, address) = match found {
            Ok(found) => found,
            Err(other) => return Ok(other),
        };
        let mut message = next.message;
        let late = now - next.created > LATE;
        if late {
            let at = self.clock.moment(next.created);
            message.lines.push(format!("Sent late. This was at {at}."));
        }
        let sent = self
            .services
            .send(&setup, &message, address.as_deref(), &self.clock)
            .await;
        self.work(move |a, live| {
            let now = a.clock.now();
            let tries = next.tries + 1;
            let (result, problem) = match sent {
                Ok(()) => {
                    live.store
                        .finish(next.id, "sent", late.then_some("sent late"))?;
                    (Next::Sent, None)
                }
                Err(Failure::Later(why, after)) => {
                    let pause = TRIES
                        .get(next.tries as usize)
                        .map(|p| (*p).max(after.unwrap_or(0).min(3600) as Millis * 1000));
                    match pause {
                        Some(pause) if now + pause - next.created < TOO_OLD => {
                            live.store.retry(next.id, tries, now + pause, &why)?;
                            // A short trouble is not shown as a broken channel.
                            (Next::NotBefore(now + pause), (tries > 2).then_some(why))
                        }
                        _ => {
                            live.store.finish(next.id, "dropped", Some(&why))?;
                            (Next::NotBefore(now), Some(why))
                        }
                    }
                }
                Err(Failure::Never(why)) => {
                    live.store.finish(next.id, "dropped", Some(&why))?;
                    (Next::NotBefore(now), Some(why))
                }
            };
            let ok = result == Next::Sent;
            if let Some(why) = &problem {
                tracing::warn!("no alerts through {}: {why}", kind.id());
            }
            // The setup may have been replaced meanwhile.
            if let Some(c) = live.channels.get_mut(&kind).filter(|c| c.setup == setup)
                && (ok || problem.is_some())
            {
                c.failed = problem;
                if ok {
                    c.last_sent = Some(now);
                }
                live.store.put_channel(c)?;
            }
            Ok(result)
        })
        .await
    }
}
