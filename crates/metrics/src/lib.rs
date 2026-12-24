//! Live readings of a Linux PC with stored history.
//!
//! ```no_run
//! # fn main() -> anyhow::Result<()> {
//! let metrics = deskroost_metrics::Metrics::start(deskroost_metrics::MetricsConfig::new("metrics.db"))?;
//! println!("{:?}", metrics.latest().cpu_percent);
//! # Ok(()) }
//! ```

mod apps;
mod average;
mod collector;
mod drives;
mod end;
mod files;
mod nets;
mod procs;
mod store;
mod system;

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, ensure};
use deskroost_proto::{HistoryPage, Millis, Process, Sample};
use tokio::sync::watch;

use collector::{Collector, Moment};
use procs::{Purpose, Scanner};
use store::Store;

pub use end::end_process;
pub use store::Retention;

#[derive(Debug, Clone)]
pub struct MetricsConfig {
    pub db_path: PathBuf,
    /// Time between samples while somebody watches.
    pub live_interval: Duration,
    /// Time between samples otherwise.
    pub idle_interval: Duration,
    pub retention: Retention,
    /// `/proc` and `/sys`, except in tests.
    pub proc_root: PathBuf,
    pub sys_root: PathBuf,
}

impl MetricsConfig {
    pub fn new(db_path: impl Into<PathBuf>) -> Self {
        Self {
            db_path: db_path.into(),
            live_interval: Duration::from_secs(2),
            idle_interval: Duration::from_secs(10),
            retention: Retention::default(),
            proc_root: "/proc".into(),
            sys_root: "/sys".into(),
        }
    }
}

/// Rates over less than this are mostly noise, because the kernel counts CPU time in steps of
/// 10 ms.
const SHORTEST: Duration = Duration::from_millis(500);
/// A process list compares with a scan at most this old, so that it describes "now".
const BASELINE_AGE: Duration = Duration::from_secs(15);
/// While watched, a scan this often keeps such a baseline ready.
const WARM_UP_EVERY: Duration = Duration::from_secs(10);
const STORED_PROCESSES: usize = 10;
const STOP_LIMIT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Control {
    watched: bool,
    stop: bool,
    /// Minute that just ended and is ready to be written.
    ended: Option<Millis>,
}

struct Processes {
    scanner: Scanner,
    latest: Vec<Process>,
}

struct Shared {
    config: MetricsConfig,
    control: Mutex<Control>,
    changed: Condvar,
    store: Store,
    processes: Mutex<Processes>,
    sample: watch::Sender<Sample>,
}

/// Collects until dropped. Dropping writes what is still in memory.
///
/// No tokio runtime is needed. `processes`, `history` and `processes_at` do file work on the
/// calling thread, so async code should call them through `spawn_blocking`.
pub struct Metrics {
    shared: Arc<Shared>,
    // The mutex only makes the receiver shareable between threads.
    threads: Vec<(JoinHandle<()>, Mutex<Receiver<()>>)>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn wall_clock() -> Millis {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| {
        Millis::try_from(d.as_millis()).unwrap_or(Millis::MAX)
    })
}

impl Metrics {
    pub fn start(config: MetricsConfig) -> Result<Self> {
        ensure!(
            config.live_interval >= SHORTEST && config.idle_interval >= config.live_interval,
            "the live interval must be at least {SHORTEST:?} and not above the idle interval"
        );
        let store = Store::open(&config.db_path, config.retention, config.live_interval)?;
        let mut collector = Collector::new(config.proc_root.clone(), config.sys_root.clone());
        let first = collector
            .first_sample(wall_clock(), Moment::now())
            .context("cannot read system metrics")?;
        store.push(first.clone());
        let mut scanner = Scanner::new(config.proc_root.clone());
        scanner
            .scan(Purpose::Minute, Instant::now())
            .context("cannot list processes")?;
        let shared = Arc::new(Shared {
            config,
            control: Mutex::default(),
            changed: Condvar::new(),
            store,
            processes: Mutex::new(Processes {
                scanner,
                latest: Vec::new(),
            }),
            sample: watch::Sender::new(first),
        });
        // Two threads, so that a slow disk or directory service never delays live readings.
        // If the second fails to start, dropping `metrics` stops the first.
        let mut metrics = Self {
            shared,
            threads: Vec::new(),
        };
        metrics.spawn("deskroost-metrics", move |s, _done| s.collect(collector))?;
        metrics.spawn("deskroost-history", |s, _done| s.keep_history())?;
        Ok(metrics)
    }

    fn spawn(
        &mut self,
        name: &str,
        run: impl FnOnce(&Shared, SyncSender<()>) + Send + 'static,
    ) -> Result<()> {
        let shared = self.shared.clone();
        let (done, finished) = sync_channel(1);
        let thread = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || run(&shared, done))?;
        self.threads.push((thread, Mutex::new(finished)));
        Ok(())
    }

    pub fn latest(&self) -> Sample {
        self.shared.sample.borrow().clone()
    }

    pub fn watch(&self) -> watch::Receiver<Sample> {
        self.shared.sample.subscribe()
    }

    /// Switches between the live and the idle interval at once.
    pub fn set_watched(&self, watched: bool) {
        lock(&self.shared.control).watched = watched;
        self.shared.changed.notify_all();
    }

    /// Every process, with rates over the time since the previous scan (0.5 to 15 s). Takes about
    /// half a second longer when there was no recent scan to compare with.
    pub fn processes(&self) -> Result<Vec<Process>> {
        self.shared.processes()
    }

    /// Samples between two moments, both included, at the finest stored resolution that fits in
    /// about 2000. Longer ranges merge neighbouring quarters. Averages carry the start of their
    /// time span; minutes and quarters lag by up to a minute.
    pub fn history(&self, from: Millis, to: Millis) -> Result<HistoryPage> {
        self.shared.store.history(from, to, wall_clock())
    }

    /// The top processes of the stored minute that holds `at`, else of the nearest one. The start
    /// of that minute is returned, so the caller can see how far away it is.
    pub fn processes_at(&self, at: Millis) -> Result<(Option<Millis>, Vec<Process>)> {
        self.shared.store.processes_at(at)
    }
}

impl Drop for Metrics {
    fn drop(&mut self) {
        lock(&self.shared.control).stop = true;
        self.shared.changed.notify_all();
        let deadline = Instant::now() + STOP_LIMIT;
        for (thread, finished) in self.threads.drain(..) {
            let left = deadline.saturating_duration_since(Instant::now());
            // The thread holds the sender until it ends.
            if lock(&finished).recv_timeout(left) == Err(RecvTimeoutError::Timeout) {
                tracing::warn!("a metrics thread did not stop in time");
            } else if thread.join().is_err() {
                tracing::error!("a metrics thread crashed");
            }
        }
        if let Err(e) = self.shared.store.flush(None) {
            tracing::error!("the last metrics were not stored: {e:#}");
        }
    }
}

/// Logs a problem when it starts and when it ends, not on every round.
struct Trouble {
    what: &'static str,
    failing: bool,
}

impl Trouble {
    fn new(what: &'static str) -> Self {
        Self {
            what,
            failing: false,
        }
    }

    fn check<T>(&mut self, result: Result<T>) -> Option<T> {
        match result {
            Ok(v) => {
                if std::mem::take(&mut self.failing) {
                    tracing::info!("{}: working again", self.what);
                }
                Some(v)
            }
            Err(e) => {
                if !std::mem::replace(&mut self.failing, true) {
                    tracing::error!("{}: {e:#}", self.what);
                }
                None
            }
        }
    }
}

impl Shared {
    fn collect(&self, mut collector: Collector) {
        let mut trouble = Trouble::new("cannot read system metrics");
        let mut last = Instant::now();
        let mut minute = self.sample.borrow().at.div_euclid(store::MINUTE);
        loop {
            {
                let mut control = lock(&self.control);
                loop {
                    if control.stop {
                        return;
                    }
                    let interval = if control.watched {
                        self.config.live_interval
                    } else {
                        self.config.idle_interval
                    };
                    let left = (last + interval).saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break;
                    }
                    control = self
                        .changed
                        .wait_timeout(control, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
            }
            last = Instant::now();
            let reading = collector.sample(wall_clock(), Moment::now());
            let Some(sample) = trouble.check(reading) else {
                continue;
            };
            self.store.push(sample.clone());
            let now = sample.at.div_euclid(store::MINUTE);
            self.sample.send_replace(sample);
            if now != minute {
                lock(&self.control).ended = Some(minute * store::MINUTE);
                self.changed.notify_all();
                minute = now;
            }
        }
    }

    fn keep_history(&self) {
        let mut scans = Trouble::new("cannot list processes");
        let mut writes = Trouble::new("cannot store metrics");
        let mut warmed: Option<Instant> = None;
        loop {
            let ended = {
                let mut control = lock(&self.control);
                loop {
                    if control.stop {
                        return;
                    }
                    if let Some(minute) = control.ended.take() {
                        break Some(minute);
                    }
                    let left = if control.watched {
                        let next = warmed.map(|w| w + WARM_UP_EVERY);
                        let left = next.map_or(Duration::ZERO, |n| {
                            n.saturating_duration_since(Instant::now())
                        });
                        if left.is_zero() {
                            break None;
                        }
                        left
                    } else {
                        Duration::MAX
                    };
                    control = self
                        .changed
                        .wait_timeout(control, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
            };
            let Some(minute) = ended else {
                warmed = Some(Instant::now());
                scans.check(self.scan_live());
                continue;
            };
            let scan = lock(&self.processes)
                .scanner
                .scan(Purpose::Minute, Instant::now());
            let top = scans
                .check(scan.map_err(Into::into))
                .flatten()
                .map(|all| procs::top(all, STORED_PROCESSES));
            writes.check(self.store.flush(top.as_deref().map(|t| (minute, t))));
        }
    }

    /// Keeps the baseline recent, unless a caller of `processes` just did.
    fn scan_live(&self) -> Result<()> {
        let mut p = lock(&self.processes);
        let now = Instant::now();
        let age = p.scanner.live_baseline().map(|t| now.duration_since(t));
        if age.is_none_or(|a| a >= self.config.live_interval) {
            p.latest = p.scanner.scan(Purpose::Live, now)?.unwrap_or_default();
        }
        Ok(())
    }

    fn processes(&self) -> Result<Vec<Process>> {
        loop {
            let wait = {
                let mut p = lock(&self.processes);
                let now = Instant::now();
                let age = p.scanner.live_baseline().map(|t| now.duration_since(t));
                match age {
                    // No older: whoever closes a terminal or ends an app decides by this list.
                    Some(age) if age < SHORTEST && !p.latest.is_empty() => {
                        return Ok(p.latest.clone());
                    }
                    Some(age) if age < SHORTEST => SHORTEST - age,
                    Some(age) if age <= BASELINE_AGE => {
                        p.latest = p.scanner.scan(Purpose::Live, now)?.unwrap_or_default();
                        return Ok(p.latest.clone());
                    }
                    _ => {
                        p.latest.clear();
                        p.scanner.scan(Purpose::Live, now)?;
                        SHORTEST
                    }
                }
            };
            std::thread::sleep(wait);
        }
    }
}
