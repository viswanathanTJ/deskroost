//! Looking, dry run and removal, one at a time and only when asked.

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use deskroost_proto::space::{
    Found, Group, Kept, PlanInfo, PlanItem, PlanPage, Removed, State, Step, Work,
};
use deskroost_proto::{ApiError, Millis};
use tokio::sync::watch;

use crate::busy::Busy;
use crate::find::{self, RULES, Rule};
use crate::plan::{End, KEPT_NAMES, Planned, Recorder, Remover, Stay, shown};
use crate::scan::TELL_EVERY;
use crate::sys::{self, Dir};
use crate::{lock, manual, now, reason, unavailable};

const DAY_MS: i64 = 86_400_000;
const PAGE: usize = 300;
const IN_USE: &str = "a running program uses it";

struct Plan {
    info: PlanInfo,
    items: Vec<Planned>,
    left_out: Vec<Kept>,
    left_out_total: u64,
}

struct Inner {
    home: PathBuf,
    /// The list of the dry run.
    list: PathBuf,
    state: watch::Sender<State>,
    /// Set to stop the running step. `None` when nothing runs.
    running: Mutex<Option<Arc<AtomicBool>>>,
    plan: Mutex<Option<Plan>>,
}

pub struct Cleaner(Arc<Inner>);

/// How a step ends when it has no result.
enum Fail {
    Stopped,
    Error(String),
}

impl From<io::Error> for Fail {
    fn from(e: io::Error) -> Self {
        Self::Error(reason(&e))
    }
}

type Outcome = Result<(), Fail>;

impl Cleaner {
    pub fn new(home: PathBuf, list: PathBuf, state: watch::Sender<State>) -> Self {
        Self(Arc::new(Inner {
            home,
            list,
            state,
            running: Mutex::new(None),
            plan: Mutex::new(None),
        }))
    }

    pub fn cancel(&self) {
        if let Some(stop) = &*lock(&self.0.running) {
            stop.store(true, Ordering::Relaxed);
        }
    }

    pub fn look(&self, days: u32) -> Result<(), ApiError> {
        check_days(days)?;
        self.run(Step::Looking, None, move |c, stop| c.look(days, stop))
    }

    pub fn dry_run(&self, groups: Vec<String>, days: u32) -> Result<(), ApiError> {
        check_days(days)?;
        let rule = |id: &String| RULES.iter().find(|r| r.id == id);
        let rules: Option<Vec<&'static Rule>> = groups.iter().map(rule).collect();
        let rules = rules.filter(|r| !r.is_empty());
        let rules = rules.ok_or_else(|| ApiError::BadRequest("Pick what to clean up.".into()))?;
        self.run(Step::DryRun, None, move |c, stop| {
            c.dry_run(&rules, days, stop)
        })
    }

    pub fn drop_plan(&self) {
        // A running step is about to replace or use the list.
        if lock(&self.0.running).is_none() {
            self.0.drop_plan();
        }
    }

    pub fn page(&self, id: Millis, from: usize) -> Result<PlanPage, ApiError> {
        let plan = lock(&self.0.plan);
        let plan = plan.as_ref().filter(|p| p.info.id == id);
        let plan = plan.ok_or_else(|| unavailable(OUTDATED))?;
        let items = plan.items.iter().enumerate().skip(from).take(PAGE);
        let first = from == 0;
        Ok(PlanPage {
            items: items
                .map(|(i, p)| PlanItem {
                    number: i as u32,
                    group: p.item.group.into(),
                    path: shown(&p.item.path()),
                    files: p.files,
                    bytes: p.bytes,
                    last_used: p.item.last_used.map(|ns| ns / 1_000_000),
                })
                .collect(),
            total: plan.items.len(),
            left_out: if first {
                plan.left_out.clone()
            } else {
                Vec::new()
            },
            left_out_total: plan.left_out_total,
        })
    }

    pub fn remove(&self, id: Millis, skip: Vec<u32>) -> Result<(), ApiError> {
        let known = lock(&self.0.plan)
            .as_ref()
            .map(|p| (p.info.id, p.info.files));
        let files = known.filter(|(k, _)| *k == id).map(|(_, files)| files);
        let files = files.ok_or_else(|| unavailable(OUTDATED))?;
        self.run(Step::Removing, Some(files), move |c, stop| {
            c.remove(id, &skip, stop)
        })
    }

    fn run(
        &self,
        step: Step,
        of_files: Option<u64>,
        job: impl FnOnce(&Inner, &AtomicBool) -> Outcome + Send + 'static,
    ) -> Result<(), ApiError> {
        let mut running = lock(&self.0.running);
        if running.is_some() {
            return Err(unavailable(
                "The last step is still running. Wait for it or cancel it.",
            ));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (inner, flag) = (self.0.clone(), stop.clone());
        self.0.state.send_modify(|s| {
            s.clean.work = Some(work(step, of_files));
            s.clean.error = None;
        });
        let thread = std::thread::Builder::new().name("space-clean".into());
        let started = thread.spawn(move || {
            sys::low_priority();
            let result = job(&inner, &flag);
            // Held until the state is right, so that the next step cannot start in between.
            let mut running = lock(&inner.running);
            *running = None;
            inner.state.send_modify(|s| {
                s.clean.work = None;
                if let Err(Fail::Error(why)) = result {
                    s.clean.error = Some(format!("This did not work: {why}."));
                }
            });
        });
        if let Err(e) = started {
            tracing::error!("cannot start a clean-up step: {e}");
            self.0.state.send_modify(|s| s.clean.work = None);
            return Err(ApiError::Internal);
        }
        *running = Some(stop);
        Ok(())
    }
}

const OUTDATED: &str = "This list is out of date. Do the dry run again.";

fn work(step: Step, of_files: Option<u64>) -> Work {
    Work {
        step,
        files: 0,
        bytes: 0,
        of_files,
    }
}

fn check_days(days: u32) -> Result<(), ApiError> {
    if (1..=3650).contains(&days) {
        Ok(())
    } else {
        Err(ApiError::BadRequest("Pick between 1 and 3650 days.".into()))
    }
}

fn limit(days: u32) -> i64 {
    (now() - i64::from(days) * DAY_MS) * 1_000_000
}

impl Inner {
    /// Progress for the viewers, at most twice a second.
    fn tell(&self) -> impl FnMut(u64, u64) {
        let mut told = Instant::now();
        move |files, bytes| {
            if told.elapsed() < TELL_EVERY {
                return;
            }
            told = Instant::now();
            self.state.send_modify(|s| {
                if let Some(work) = &mut s.clean.work {
                    (work.files, work.bytes) = (files, bytes);
                }
            });
        }
    }

    fn drop_plan(&self) {
        *lock(&self.plan) = None;
        if self.list.exists()
            && let Err(e) = std::fs::remove_file(&self.list)
        {
            tracing::warn!("the list of a dry run cannot be deleted: {e}");
        }
        self.state
            .send_if_modified(|s| s.clean.plan.take().is_some());
    }

    fn look(&self, days: u32, stop: &AtomicBool) -> Outcome {
        let home = Dir::open(&self.home)?;
        let rules: Vec<_> = RULES.iter().collect();
        let mut items = find::items(&home, &rules, limit(days), stop)
            .into_iter()
            .peekable();
        let busy = Busy::now();
        let mut groups = Vec::new();
        let mut tell = self.tell();
        let (mut files, mut bytes) = (0, 0);
        for rule in rules {
            let mut group = Group {
                id: rule.id.into(),
                name: rule.name.into(),
                place: rule.place.into(),
                after: rule.after.into(),
                preselect: rule.preselect,
                items: 0,
                files: 0,
                bytes: 0,
                left_out: 0,
            };
            // Each group on its own: files shared between two groups come free only with both.
            let mut tell = |f, b| tell(files + f, bytes + b);
            let mut recorder = Recorder::new(&home, None, stop, &mut tell);
            for item in std::iter::from_fn(|| items.next_if(|i| i.group == rule.id)) {
                if busy.uses(&self.home.join(&item.quiet)) {
                    group.left_out += 1;
                    continue;
                }
                match recorder.add(&item) {
                    Ok(p) => {
                        group.items += 1;
                        group.files += p.files;
                        group.bytes += p.bytes;
                    }
                    Err(Stay::Fresh) => {}
                    Err(Stay::Why(_)) => group.left_out += 1,
                    Err(Stay::Stopped) => return Err(Fail::Stopped),
                    Err(Stay::Broken(e)) => return Err(e.into()),
                }
            }
            files += group.files;
            bytes += group.bytes;
            if group.items + group.left_out > 0 {
                groups.push(group);
            }
        }
        if stop.load(Ordering::Relaxed) {
            return Err(Fail::Stopped);
        }
        let running = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
        let found = Found {
            at: now(),
            days,
            groups,
            manual: manual::manual(Path::new("/"), &self.home, running.trim()),
        };
        self.state.send_modify(|s| s.clean.found = Some(found));
        Ok(())
    }

    fn dry_run(&self, rules: &[&'static Rule], days: u32, stop: &AtomicBool) -> Outcome {
        self.drop_plan();
        self.state.send_modify(|s| s.clean.result = None);
        let result = self.record(rules, days, stop);
        if result.is_err() {
            self.drop_plan();
        }
        result
    }

    fn record(&self, rules: &[&'static Rule], days: u32, stop: &AtomicBool) -> Outcome {
        let home = Dir::open(&self.home)?;
        let found = find::items(&home, rules, limit(days), stop);
        let busy = Busy::now();
        let mut tell = self.tell();
        let list = File::create(&self.list)?;
        let mut recorder = Recorder::new(&home, Some(list), stop, &mut tell);
        let (mut items, mut left_out, mut left_out_total) = (Vec::new(), Vec::new(), 0);
        for item in found {
            let refused = if busy.uses(&self.home.join(&item.quiet)) {
                Err(Stay::Why(IN_USE.into()))
            } else {
                recorder.add(&item)
            };
            match refused {
                Ok(planned) => items.push(planned),
                Err(Stay::Fresh) => {}
                Err(Stay::Why(why)) => {
                    left_out_total += 1;
                    if left_out.len() < KEPT_NAMES {
                        let path = shown(&item.path());
                        left_out.push(Kept { path, why });
                    }
                }
                Err(Stay::Stopped) => return Err(Fail::Stopped),
                Err(Stay::Broken(e)) => return Err(e.into()),
            }
        }
        if stop.load(Ordering::Relaxed) {
            return Err(Fail::Stopped);
        }
        let shared = recorder.shared;
        recorder.finish()?;
        let info = PlanInfo {
            id: now(),
            groups: rules.iter().map(|r| r.id.into()).collect(),
            days,
            items: items.len() as u64,
            files: items.iter().map(|i| i.files).sum(),
            bytes: items.iter().map(|i| i.bytes).sum(),
            shared,
        };
        *lock(&self.plan) = Some(Plan {
            info: info.clone(),
            items,
            left_out,
            left_out_total,
        });
        self.state.send_modify(|s| s.clean.plan = Some(info));
        Ok(())
    }

    fn remove(&self, id: Millis, skip: &[u32], stop: &AtomicBool) -> Outcome {
        // Used once: afterwards the list no longer describes what is there.
        let plan = lock(&self.plan).take().filter(|p| p.info.id == id);
        let plan = plan.ok_or_else(|| Fail::Error("the list is out of date".into()))?;
        let mut tell = self.tell();
        let home = Dir::open(&self.home)?;
        let mut remover = Remover {
            home: &home,
            list: BufReader::new(File::open(&self.list)?),
            stop,
            tell: &mut tell,
            files: 0,
            freed: 0,
            kept: Vec::new(),
            kept_total: 0,
        };
        let skip: HashSet<u32> = skip.iter().copied().collect();
        let busy = Busy::now();
        let mut items = 0;
        let mut cancelled = false;
        let mut broken = None;
        for (i, planned) in plan.items.iter().enumerate() {
            if skip.contains(&(i as u32)) {
                continue;
            }
            if busy.uses(&self.home.join(&planned.item.quiet)) {
                remover.keep(&planned.item.path(), IN_USE);
                continue;
            }
            match remover.remove(planned) {
                Ok(End::Gone) => items += 1,
                Ok(End::Stayed) => {}
                Ok(End::Stopped) => {
                    cancelled = true;
                    break;
                }
                Err(e) => {
                    broken = Some(e);
                    break;
                }
            }
        }
        let result = Removed {
            at: now(),
            items,
            files: remover.files,
            freed: remover.freed,
            cancelled,
            kept: remover.kept,
            kept_total: remover.kept_total,
        };
        self.drop_plan();
        self.state.send_modify(|s| {
            s.clean.result = Some(result);
            s.clean.work = Some(work(Step::Looking, None));
        });
        if let Some(e) = broken {
            return Err(e.into());
        }
        // The sizes on the screen are wrong now. A cancel ends the removal only.
        stop.store(false, Ordering::Relaxed);
        self.look(plan.info.days, stop)
    }
}
