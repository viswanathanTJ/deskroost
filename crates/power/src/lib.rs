//! Keeps the PC awake, turns it off and runs power schedules, with or without a browser.

mod core;
mod lock;
mod system;
mod zone;

#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use anyhow::Context;
use deskroost_proto::power::{
    Action, Blocker, Display, Entry, Keep, Outcome, Permission, Permissions, Reply, Req, State,
};
use deskroost_proto::{AgentBackend, AgentReply, AgentReq, ApiError, ChatState, Millis};
use tokio::sync::{Notify, watch};

use crate::core::{Chats, Conditions, Core, Facts, Now, Saved};
use lock::{Lock, Status};
use system::System;
use zone::Zone;

const STEP: Duration = Duration::from_secs(1);
/// How old chats, sessions and the processor load may get while they matter.
const FRESH: Millis = 5_000;
const LOADS: usize = 6;
const RETRY_LOCK: Duration = Duration::from_secs(20);
const ASK_PC_WITHIN: Duration = Duration::from_secs(5);
/// DeskRoost's own locks come back this long after a suspend that did not put the PC to sleep.
const SUSPEND_WITHIN: Millis = 60_000;

pub struct PowerConfig {
    /// DeskRoost itself goes offline for every PC when this one is off.
    pub runs_hub: bool,
    pub home: PathBuf,
    /// A private folder that exists; this crate's own files start with `power`.
    pub data: PathBuf,
    /// The PC itself, for its chats and stats.
    pub pc: Weak<dyn AgentBackend>,
}

pub struct Power {
    state: watch::Sender<State>,
    held: Mutex<Held>,
    seen: Mutex<Seen>,
    system: System,
    pc: Weak<dyn AgentBackend>,
    clock: Clock,
    file: PathBuf,
    runs_hub: bool,
    sleep: Lock,
    idle: Lock,
    lid: Lock,
    /// Something changed that the next step should not wait for.
    kick: Arc<Notify>,
    /// One power action at a time.
    acting: tokio::sync::Mutex<()>,
}

type Clock = Arc<dyn Fn() -> Now + Send + Sync>;

struct Held {
    core: Core,
    written: Saved,
    cannot_write: bool,
}

#[derive(Default)]
struct Seen {
    facts: Facts,
    chats_at: Millis,
    conditions_at: Millis,
    /// Processor load with the time of the reading.
    loads: VecDeque<(Millis, f32)>,
    can: Permissions,
    others: Vec<Blocker>,
    display: Option<Display>,
    gnome: bool,
    refreshed_at: Millis,
    /// DeskRoost's own locks are let go for a suspend, since then.
    paused: Option<Now>,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Power {
    pub async fn start(cfg: PowerConfig) -> anyhow::Result<Arc<Self>> {
        let clock: Clock = Arc::new(system::now);
        let power = Self::build(cfg, System::default(), Zone::system(), clock)?;
        let weak = Arc::downgrade(&power);
        tokio::spawn(async move {
            let mut every = tokio::time::interval(STEP);
            every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            while let Some(kick) = weak.upgrade().map(|p| p.kick.clone()) {
                tokio::select! {
                    _ = every.tick() => {}
                    () = kick.notified() => {}
                }
                let Some(power) = weak.upgrade() else { return };
                power.step().await;
            }
        });
        let first = power.clone();
        tokio::spawn(async move { first.refresh().await });
        Ok(power)
    }

    fn build(
        cfg: PowerConfig,
        system: System,
        zone: Zone,
        clock: Clock,
    ) -> anyhow::Result<Arc<Self>> {
        let file = cfg.data.join("power.json");
        let saved = read(&file, clock().at)?;
        let kick = Arc::new(Notify::new());
        let lock = |what| Lock::new(system.clone(), what, kick.clone(), RETRY_LOCK);
        let power = Arc::new(Self {
            state: watch::Sender::new(State::default()),
            held: Mutex::new(Held {
                core: Core::new(saved.clone(), zone),
                written: saved,
                cannot_write: false,
            }),
            seen: Mutex::default(),
            sleep: lock("sleep"),
            idle: lock("idle"),
            lid: lock("handle-lid-switch"),
            system,
            pc: cfg.pc,
            clock,
            file,
            runs_hub: cfg.runs_hub,
            kick,
            acting: tokio::sync::Mutex::new(()),
        });
        locked(&power.seen).facts.battery = power.system.battery();
        power.publish();
        Ok(power)
    }

    pub fn watch(&self) -> watch::Receiver<State> {
        self.state.subscribe()
    }

    pub async fn request(self: &Arc<Self>, req: Req) -> Result<Reply, ApiError> {
        let now = (self.clock)().at;
        match req {
            Req::State => return Ok(Reply::State(Box::new(self.state.borrow().clone()))),
            Req::Refresh => {
                let me = self.clone();
                tokio::spawn(async move { me.refresh().await });
            }
            Req::Awake { keep } => {
                if keep == Some(Keep::Chats) {
                    self.read_chats(now).await;
                }
                let facts = locked(&self.seen).facts.clone();
                self.change(|core| core.keep_awake(keep, now, &facts))?;
            }
            Req::Set { option, on } => self.change(|core| {
                core.set(option, on);
                Ok(())
            })?,
            Req::Now { action, phone } => {
                let entry = Entry {
                    at: now,
                    action,
                    by: you(phone),
                    outcome: Outcome::Done,
                    detail: String::new(),
                };
                // Before it runs: afterwards there may be no time left.
                self.change(|core| {
                    core.note(entry.clone());
                    Ok(())
                })?;
                self.act(action, &entry).await?;
            }
            Req::Screen { on } => {
                let done = self.system.screen(on).await;
                self.read_display().await;
                done?;
            }
            Req::BlankAfter { seconds } => {
                let done = self.system.blank_after(seconds).await;
                self.read_display().await;
                done?;
            }
            Req::Save { schedule } => self.change(|core| core.save(schedule, now))?,
            Req::Delete { id } => self.change(|core| core.delete(id, now))?,
            Req::Turn { id, on } => self.change(|core| core.turn(id, on, now))?,
            Req::Run { id, phone } => self.change(|core| core.run(id, &you(phone), now))?,
            Req::Postpone { pending } => self.change(|core| core.postpone(pending))?,
            Req::Cancel { pending } => self.change(|core| core.cancel(pending, now))?,
        }
        Ok(Reply::Done)
    }

    /// Changes and stores, or neither.
    fn change(&self, f: impl FnOnce(&mut Core) -> Result<(), ApiError>) -> Result<(), ApiError> {
        {
            let mut held = locked(&self.held);
            f(&mut held.core)?;
            if let Err(e) = self.store(&mut held) {
                held.core.saved = held.written.clone();
                return Err(ApiError::Unavailable(format!(
                    "This could not be saved, so nothing was changed. ({e})"
                )));
            }
        }
        self.publish();
        self.kick.notify_one();
        Ok(())
    }

    fn store(&self, held: &mut Held) -> std::io::Result<()> {
        if held.core.saved == held.written {
            return Ok(());
        }
        let done = write(&self.file, &held.core.saved);
        match &done {
            Ok(()) => held.written = held.core.saved.clone(),
            Err(e) if !held.cannot_write => {
                tracing::error!("cannot write {}: {e}", self.file.display());
            }
            Err(_) => {}
        }
        held.cannot_write = done.is_err();
        done
    }

    // ------------------------------------------------------------ one step

    async fn step(self: &Arc<Self>) {
        let now = (self.clock)();
        locked(&self.seen).facts.battery = self.system.battery();
        let (chats, conditions) = {
            let held = locked(&self.held);
            (held.core.needs_chats(), held.core.needs_conditions(now.at))
        };
        let (read_chats, read_conditions) = {
            let mut seen = locked(&self.seen);
            if !chats {
                seen.facts.chats = None;
            }
            if !conditions {
                seen.facts.conditions = None;
                seen.loads.clear();
            }
            let old = |at: Millis| (now.at - at).abs() >= FRESH;
            (
                chats && (seen.facts.chats.is_none() || old(seen.chats_at)),
                conditions && (seen.facts.conditions.is_none() || old(seen.conditions_at)),
            )
        };
        if read_chats {
            self.read_chats(now.at).await;
        }
        if read_conditions {
            self.read_conditions(now.at).await;
        }

        let runs = {
            let facts = locked(&self.seen).facts.clone();
            let mut held = locked(&self.held);
            let mut runs = held.core.step(now, &facts);
            // What is not stored could run again after a restart.
            if let Err(e) = self.store(&mut held) {
                for (_, entry) in runs.drain(..) {
                    let why = format!("Not started, because it could not be saved. ({e})");
                    held.core.failed(&entry, &why);
                }
            }
            runs
        };
        {
            let mut seen = locked(&self.seen);
            let over = |p: Now| now.slept - p.slept > 1_000 || now.at - p.at > SUSPEND_WITHIN;
            if seen.paused.is_some_and(over) {
                seen.paused = None;
            }
        }
        self.hold();
        self.publish();
        for (action, entry) in runs {
            // The failure is in the history.
            let _ = self.act(action, &entry).await;
        }
    }

    async fn ask(&self, req: AgentReq) -> Option<AgentReply> {
        let pc = self.pc.upgrade()?;
        match tokio::time::timeout(ASK_PC_WITHIN, pc.request(req)).await {
            Ok(Ok(reply)) => Some(reply),
            Ok(Err(e)) => {
                tracing::warn!("this PC did not answer: {e}");
                None
            }
            Err(_) => {
                tracing::warn!("this PC did not answer in time");
                None
            }
        }
    }

    async fn read_chats(&self, now: Millis) {
        let chats = match self.ask(AgentReq::Chats).await {
            Some(AgentReply::Chats(all)) => {
                let mut chats = Chats::default();
                for c in all {
                    chats.hooks |= c.state != ChatState::Unknown;
                    let name = c.cwd.rsplit('/').find(|p| !p.is_empty()).unwrap_or("/");
                    match c.state {
                        // A chat that waits for an answer has not finished.
                        ChatState::Running | ChatState::Waiting => &mut chats.running,
                        ChatState::Unknown => &mut chats.silent,
                        ChatState::Idle => continue,
                    }
                    .push(name.to_owned());
                }
                Some(chats)
            }
            _ => None,
        };
        let mut seen = locked(&self.seen);
        seen.facts.chats = chats;
        seen.chats_at = now;
    }

    async fn read_conditions(&self, now: Millis) {
        let (someone, sample) = tokio::join!(self.system.someone(), self.ask(AgentReq::Sample));
        let mut seen = locked(&self.seen);
        if let Some(AgentReply::Sample(s)) = sample
            && let Some(load) = s.cpu_percent
            && seen.loads.back().is_none_or(|(at, _)| *at != s.at)
        {
            seen.loads.push_back((s.at, load));
            if seen.loads.len() > LOADS {
                seen.loads.pop_front();
            }
        }
        let count = seen.loads.len();
        let sum: f32 = seen.loads.iter().map(|(_, l)| l).sum();
        seen.facts.conditions = Some(Conditions {
            someone,
            cpu_percent: (count > 0).then(|| sum / count as f32),
        });
        seen.conditions_at = now;
    }

    /// Takes or lets go of the locks, as things are now.
    fn hold(&self) {
        let seen = locked(&self.seen);
        let held = locked(&self.held);
        let on = held.core.awake(&seen.facts) && seen.paused.is_none();
        let saved = &held.core.saved;
        self.sleep.want(on);
        self.idle.want(on && saved.screen && !seen.gnome);
        self.lid
            .want(on && saved.lid && seen.facts.battery.is_some());
    }

    async fn act(&self, action: Action, entry: &Entry) -> Result<(), ApiError> {
        let _one = self.acting.lock().await;
        if action == Action::Suspend {
            // Its own lock would refuse it.
            locked(&self.seen).paused = Some((self.clock)());
            self.hold();
            tokio::join!(
                self.sleep.released(),
                self.idle.released(),
                self.lid.released()
            );
        }
        let done = self.system.act(action).await;
        if let Err(e) = &done {
            tracing::warn!("power action failed: {e}");
            locked(&self.seen).paused = None;
            let ApiError::Unavailable(why) = e else {
                return done;
            };
            let mut held = locked(&self.held);
            held.core.failed(entry, why);
            // Logged there. The history entry lives on in memory.
            let _ = self.store(&mut held);
            drop(held);
            self.hold();
            self.publish();
        }
        done
    }

    async fn read_display(&self) {
        let display = self.system.display().await;
        locked(&self.seen).display = display;
        self.publish();
    }

    async fn refresh(&self) {
        let now = (self.clock)().at;
        {
            let mut seen = locked(&self.seen);
            if (now - seen.refreshed_at).abs() < 3_000 {
                return;
            }
            seen.refreshed_at = now;
        }
        let system = self.system.clone();
        let (can, others, display, gnome) = tokio::join!(
            self.system.permissions(),
            self.system.blockers(),
            self.system.display(),
            tokio::task::spawn_blocking(move || system.is_gnome()),
        );
        {
            let mut seen = locked(&self.seen);
            seen.can = can;
            seen.others = others.unwrap_or_default();
            seen.display = display;
            seen.gnome = gnome.unwrap_or(false);
        }
        self.hold();
        self.publish();
    }

    fn publish(&self) {
        let mut state = State {
            zone: zone::name(),
            runs_hub: self.runs_hub,
            ..State::default()
        };
        let mut refused = false;
        {
            let seen = locked(&self.seen);
            state.awake.battery = seen.facts.battery;
            state.awake.screen_unsupported = seen.gnome;
            state.others.clone_from(&seen.others);
            state.display = seen.display;
            state.can = seen.can.clone();
        }
        locked(&self.held).core.show(&mut state);
        state.awake.held = self.sleep.status() == Status::Held;
        for (lock, what) in [
            (&self.sleep, ""),
            (&self.lid, "Lid closed: "),
            (&self.idle, "Screen on: "),
        ] {
            if let Status::Failed(why) = lock.status() {
                refused |= why.contains("administrator password");
                state
                    .awake
                    .problem
                    .get_or_insert_with(|| format!("{what}{why}"));
            }
        }
        let no = |p: Permission| matches!(p, Permission::Password | Permission::No);
        let can = &state.can;
        if refused || no(can.power_off) || no(can.restart) || no(can.suspend) {
            state.can.fix = system::fix();
        }
        self.state.send_if_modified(|old| {
            let new = *old != state;
            *old = state;
            new
        });
    }
}

fn you(phone: bool) -> String {
    format!("You, from the {}", if phone { "phone" } else { "browser" })
}

fn read(file: &Path, now: Millis) -> anyhow::Result<Saved> {
    let text = match std::fs::read(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Saved::default()),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", file.display())),
    };
    serde_json::from_slice(&text).or_else(|e| {
        let aside = file.with_extension(format!("broken-{now}"));
        tracing::error!(
            "{} is damaged ({e}). It is kept as {}; schedules start empty.",
            file.display(),
            aside.display()
        );
        std::fs::rename(file, &aside)
            .with_context(|| format!("cannot set {} aside", file.display()))?;
        Ok(Saved::default())
    })
}

/// The old content stays until the new one is on the disk.
fn write(file: &Path, saved: &Saved) -> std::io::Result<()> {
    let new = file.with_extension("new");
    let mut out = std::fs::File::create(&new)?;
    out.write_all(&serde_json::to_vec(saved)?)?;
    out.sync_all()?;
    std::fs::rename(&new, file)?;
    if let Some(dir) = file.parent() {
        std::fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}
