//! Decides what happens when. No clock, no processes: [`crate::Power`] brings the facts and acts.

use deskroost_proto::power::{
    Action, AwakeOption, Battery, Entry, Keep, Outcome, Pending, Planned, Rule, Schedule, State,
    Stopped, When,
};
use deskroost_proto::{ApiError, Millis};
use serde::{Deserialize, Serialize};

use crate::zone::{Zone, parse_date, parse_time};

pub const MINUTE: Millis = 60_000;
const DAY: Millis = 1440 * MINUTE;
const EVERY_DAY: [u8; 7] = [0, 1, 2, 3, 4, 5, 6];
/// A run seen later than this is missed, not run late.
const GRACE: Millis = MINUTE;
/// Time left to react when the PC wakes up in the middle of a warning.
const REACT: Millis = 2 * MINUTE;
/// A pause between two steps that means the clock jumped or the program stood still.
const JUMP: Millis = 90_000;
const POSTPONE: Millis = 30 * MINUTE;
const BUSY_PERCENT: f32 = 50.0;
pub const LOW_BATTERY: u8 = 20;
const HISTORY: usize = 30;
const SCHEDULES: usize = 50;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Plan {
    schedule: Schedule,
    /// Runs up to here are dealt with.
    since: Millis,
    /// For [`When::Chats`]: when one was first seen running.
    saw_chat: Option<Millis>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Run {
    id: u64,
    schedule: u64,
    action: Action,
    by: String,
    /// Started by a person, who was asked already.
    manual: bool,
    /// `None` while it waits.
    at: Option<Millis>,
    waiting_since: Option<Millis>,
    gives_up: Option<Millis>,
    waits_for: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    keep: Option<Keep>,
    until: Option<Millis>,
    stopped: Option<Stopped>,
    auto: bool,
    pub screen: bool,
    pub lid: bool,
    low_battery: bool,
    last_id: u64,
    plans: Vec<Plan>,
    runs: Vec<Run>,
    history: Vec<Entry>,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            keep: None,
            until: None,
            stopped: None,
            auto: false,
            screen: false,
            lid: false,
            low_battery: true,
            last_id: 0,
            plans: Vec::new(),
            runs: Vec::new(),
            history: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Chats {
    /// Names of chats that work or wait for an answer.
    pub running: Vec<String>,
    /// Names of chats that report no state.
    pub silent: Vec<String>,
    /// At least one chat reports its state, so the hooks are installed.
    pub hooks: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Conditions {
    pub someone: Option<bool>,
    pub cpu_percent: Option<f32>,
}

/// What is known now. `None` means not read or not readable.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub chats: Option<Chats>,
    /// `None` until read. Runs wait for them.
    pub conditions: Option<Conditions>,
    pub battery: Option<Battery>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Now {
    pub at: Millis,
    /// Total time this PC slept since it started.
    pub slept: Millis,
    pub booted: Millis,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Gap {
    None,
    Asleep,
    Started,
    Jumped,
}

pub struct Core {
    pub saved: Saved,
    zone: Zone,
    last: Option<Now>,
}

fn bad(text: impl Into<String>) -> ApiError {
    ApiError::BadRequest(text.into())
}

impl Core {
    pub fn new(saved: Saved, zone: Zone) -> Self {
        Self {
            saved,
            zone,
            last: None,
        }
    }

    fn id(&mut self) -> u64 {
        self.saved.last_id += 1;
        self.saved.last_id
    }

    pub fn note(&mut self, entry: Entry) {
        self.saved.history.insert(0, entry);
        self.saved.history.truncate(HISTORY);
    }

    // ------------------------------------------------------------ keep awake

    pub fn keep_awake(
        &mut self,
        keep: Option<Keep>,
        now: Millis,
        facts: &Facts,
    ) -> Result<(), ApiError> {
        let until = match &keep {
            None | Some(Keep::Forever) => None,
            Some(Keep::Minutes { minutes }) => {
                if !(1..=1440).contains(minutes) {
                    return Err(bad("Choose between 1 minute and 24 hours."));
                }
                Some(now + Millis::from(*minutes) * MINUTE)
            }
            Some(Keep::Time { time }) => {
                let time = parse_time(time).ok_or_else(|| bad("That is not a time."))?;
                self.zone.next(now, time, &EVERY_DAY)
            }
            Some(Keep::Chats) => {
                let chats = facts.chats.as_ref().ok_or_else(|| {
                    ApiError::Unavailable("The Claude chats cannot be read right now.".into())
                })?;
                if !chats.silent.is_empty() {
                    return Err(ApiError::Unavailable(if chats.hooks {
                        let names = chats.silent.join(", ");
                        format!(
                            "DeskRoost cannot tell when all chats finish: {names} reports no state."
                        )
                    } else {
                        "DeskRoost cannot tell when chats finish: Claude's hooks are not installed."
                            .into()
                    }));
                }
                if chats.running.is_empty() {
                    return Err(bad("No Claude chat is running now."));
                }
                None
            }
        };
        if keep.is_some() && self.battery_low(facts) {
            return Err(bad(format!(
                "The battery is below {LOW_BATTERY}%. Connect the charger, or turn off the battery rule first."
            )));
        }
        self.saved.keep = keep;
        self.saved.until = until;
        self.saved.stopped = None;
        Ok(())
    }

    pub fn set(&mut self, option: AwakeOption, on: bool) {
        *match option {
            AwakeOption::Auto => &mut self.saved.auto,
            AwakeOption::Screen => &mut self.saved.screen,
            AwakeOption::Lid => &mut self.saved.lid,
            AwakeOption::LowBattery => &mut self.saved.low_battery,
        } = on;
    }

    fn battery_low(&self, facts: &Facts) -> bool {
        self.saved.low_battery
            && facts
                .battery
                .is_some_and(|b| b.in_use && b.percent < LOW_BATTERY)
    }

    /// Whether the PC should be kept awake.
    pub fn awake(&self, facts: &Facts) -> bool {
        let chat_runs = || facts.chats.as_ref().is_some_and(|c| !c.running.is_empty());
        self.saved.keep.is_some() || (self.saved.auto && !self.battery_low(facts) && chat_runs())
    }

    fn end_awake(&mut self, now: Millis, facts: &Facts) {
        let finished = facts
            .chats
            .as_ref()
            .is_some_and(|c| c.running.is_empty() && c.silent.is_empty());
        let why = match &self.saved.keep {
            None => return,
            Some(_) if self.battery_low(facts) => {
                format!("the battery is below {LOW_BATTERY}%")
            }
            Some(Keep::Chats) if finished => "all Claude chats have finished".into(),
            Some(_) if self.saved.until.is_some_and(|u| u <= now) => "the time is over".into(),
            Some(_) => return,
        };
        self.saved.keep = None;
        self.saved.until = None;
        self.saved.stopped = Some(Stopped { at: now, why });
    }

    // ------------------------------------------------------------ schedules

    pub fn save(&mut self, mut schedule: Schedule, now: Millis) -> Result<(), ApiError> {
        self.check(&mut schedule, now)?;
        if schedule.id == 0 {
            if self.saved.plans.len() >= SCHEDULES {
                return Err(bad(format!("There can be at most {SCHEDULES} schedules.")));
            }
            schedule.id = self.id();
            self.saved.plans.push(Plan {
                schedule,
                since: now,
                saw_chat: None,
            });
            return Ok(());
        }
        let at = self.position(schedule.id)?;
        self.drop_runs(schedule.id, now, "The schedule was changed.");
        self.saved.plans[at] = Plan {
            schedule,
            since: now,
            saw_chat: None,
        };
        Ok(())
    }

    fn check(&self, s: &mut Schedule, now: Millis) -> Result<(), ApiError> {
        if s.action == Action::Lock {
            return Err(bad("A schedule cannot lock the screen."));
        }
        if !(5..=720).contains(&s.wait_minutes) {
            return Err(bad("Wait at most between 5 and 720 minutes."));
        }
        if s.warn_minutes > 120 {
            return Err(bad("Warn at most 120 minutes before."));
        }
        let time_ok = |t: &str| {
            parse_time(t)
                .map(|_| ())
                .ok_or_else(|| bad("Choose a time."))
        };
        match &mut s.when {
            When::Once { date, time } => {
                time_ok(time)?;
                parse_date(date).ok_or_else(|| bad("Choose a date."))?;
                if s.on && self.due(&s.when, now).is_none() {
                    return Err(bad("That date and time has passed."));
                }
            }
            When::Daily { time } => time_ok(time)?,
            When::Days { days, time } => {
                time_ok(time)?;
                days.sort_unstable();
                days.dedup();
                if days.is_empty() || days.iter().any(|d| *d > 6) {
                    return Err(bad("Choose at least one day."));
                }
            }
            When::After { minutes } => {
                if !(1..=1440).contains(minutes) {
                    return Err(bad("Choose between 1 and 1440 minutes."));
                }
            }
            When::Chats => {}
        }
        Ok(())
    }

    fn position(&self, id: u64) -> Result<usize, ApiError> {
        let at = self.saved.plans.iter().position(|p| p.schedule.id == id);
        at.ok_or_else(|| ApiError::NotFound("this schedule is gone".into()))
    }

    pub fn delete(&mut self, id: u64, now: Millis) -> Result<(), ApiError> {
        let at = self.position(id)?;
        self.drop_runs(id, now, "The schedule was deleted.");
        self.saved.plans.remove(at);
        Ok(())
    }

    pub fn turn(&mut self, id: u64, on: bool, now: Millis) -> Result<(), ApiError> {
        let at = self.position(id)?;
        let when = &self.saved.plans[at].schedule.when;
        if on && matches!(when, When::Once { .. }) && self.due(when, now).is_none() {
            return Err(bad("That date and time has passed. Edit it first."));
        }
        if !on {
            self.drop_runs(id, now, "The schedule was switched off.");
        }
        let plan = &mut self.saved.plans[at];
        plan.schedule.on = on;
        plan.since = now;
        plan.saw_chat = None;
        Ok(())
    }

    fn drop_runs(&mut self, schedule: u64, now: Millis, why: &str) {
        let (gone, kept) = std::mem::take(&mut self.saved.runs)
            .into_iter()
            .partition(|r| r.schedule == schedule);
        self.saved.runs = kept;
        for run in gone {
            self.finish(&run, now, Outcome::Cancelled, why.into());
        }
    }

    /// Starts the warning of a schedule now.
    pub fn run(&mut self, id: u64, by: &str, now: Millis) -> Result<(), ApiError> {
        let s = self.saved.plans[self.position(id)?].schedule.clone();
        if self.saved.runs.iter().any(|r| r.schedule == id) {
            return Err(bad("This schedule is about to run already."));
        }
        let id = self.id();
        self.saved.runs.push(Run {
            id,
            schedule: s.id,
            action: s.action,
            by: format!("{by}, schedule: {}", describe(&s.when)),
            manual: true,
            at: Some(now + Millis::from(s.warn_minutes) * MINUTE),
            waiting_since: None,
            gives_up: None,
            waits_for: Vec::new(),
        });
        Ok(())
    }

    fn pending(&self, id: u64) -> Result<usize, ApiError> {
        let at = self.saved.runs.iter().position(|r| r.id == id);
        at.ok_or_else(|| ApiError::NotFound("nothing is about to run any more".into()))
    }

    pub fn postpone(&mut self, id: u64) -> Result<(), ApiError> {
        let at = self.pending(id)?;
        let run = &mut self.saved.runs[at];
        let when = run
            .at
            .as_mut()
            .ok_or_else(|| bad("It waits and is not counting down. It can be cancelled."))?;
        *when += POSTPONE;
        if let Some(end) = &mut run.gives_up {
            *end += POSTPONE;
        }
        Ok(())
    }

    pub fn cancel(&mut self, id: u64, now: Millis) -> Result<(), ApiError> {
        let run = self.saved.runs.remove(self.pending(id)?);
        self.finish(&run, now, Outcome::Cancelled, String::new());
        Ok(())
    }

    fn finish(&mut self, run: &Run, at: Millis, outcome: Outcome, detail: String) {
        self.note(Entry {
            at,
            action: run.action,
            by: run.by.clone(),
            outcome,
            detail,
        });
        if run.manual {
            return;
        }
        let plan = self
            .saved
            .plans
            .iter_mut()
            .find(|p| p.schedule.id == run.schedule);
        if let Some(plan) = plan.filter(|p| once(&p.schedule.when)) {
            plan.schedule.on = false;
        }
    }

    /// The first run after `since`, for schedules with a time.
    fn due(&self, when: &When, since: Millis) -> Option<Millis> {
        match when {
            When::Once { date, time } => {
                let at = self.zone.instant(parse_date(date)?, parse_time(time)?);
                (at > since).then_some(at)
            }
            When::Daily { time } => self.zone.next(since, parse_time(time)?, &EVERY_DAY),
            When::Days { days, time } => self.zone.next(since, parse_time(time)?, days),
            When::After { minutes } => Some(since + Millis::from(*minutes) * MINUTE),
            When::Chats => None,
        }
    }

    pub fn needs_chats(&self) -> bool {
        let s = &self.saved;
        s.auto
            || s.keep == Some(Keep::Chats)
            || !s.runs.is_empty()
            || s.plans
                .iter()
                .any(|p| p.schedule.on && p.schedule.when == When::Chats)
    }

    pub fn needs_conditions(&self, now: Millis) -> bool {
        self.saved
            .runs
            .iter()
            .any(|r| !r.manual && r.at.is_none_or(|at| at - now <= 30_000))
    }

    /// Moves on to `now`. The actions returned are already in the history as done, so that they
    /// can be stored before they run and never run twice.
    pub fn step(&mut self, now: Now, facts: &Facts) -> Vec<(Action, Entry)> {
        let gap = match self.last {
            None => Gap::Started,
            Some(l) if now.slept - l.slept > 1_000 => Gap::Asleep,
            Some(l) if (now.at - l.at).abs() > JUMP => Gap::Jumped,
            Some(_) => Gap::None,
        };
        self.last = Some(now);
        let Now {
            at: now, booted, ..
        } = now;
        self.end_awake(now, facts);
        let runs = self.move_runs(now, booted, gap, facts);
        for i in 0..self.saved.plans.len() {
            self.start(i, now, booted, gap, facts);
        }
        runs
    }

    fn start(&mut self, i: usize, now: Millis, booted: Millis, gap: Gap, facts: &Facts) {
        let plan = &mut self.saved.plans[i];
        if plan.since > now + DAY {
            // The clock was wrong before.
            plan.since = now;
        }
        let s = plan.schedule.clone();
        if !s.on
            || self
                .saved
                .runs
                .iter()
                .any(|r| !r.manual && r.schedule == s.id)
        {
            return;
        }
        let warn = Millis::from(s.warn_minutes) * MINUTE;
        let mut restarted = false;
        let due = if s.when == When::Chats {
            let Some(chats) = &facts.chats else { return };
            restarted = plan.saw_chat.is_some_and(|saw| saw < booted);
            if !chats.running.is_empty() && !restarted {
                plan.saw_chat.get_or_insert(now);
            }
            let finished = chats.running.is_empty() && chats.silent.is_empty();
            if !restarted && (plan.saw_chat.is_none() || !finished) {
                return;
            }
            plan.saw_chat = None;
            now
        } else {
            let since = plan.since;
            match self.due(&s.when, since) {
                Some(due) if now >= due - warn => due,
                _ => return,
            }
        };
        let id = self.id();
        let run = Run {
            id,
            schedule: s.id,
            action: s.action,
            by: format!("Schedule: {}", describe(&s.when)),
            manual: false,
            at: Some(due.max(now + warn)),
            waiting_since: None,
            gives_up: None,
            waits_for: Vec::new(),
        };
        if restarted {
            let why = "This PC was restarted before the chats had finished.";
            self.finish(&run, now, Outcome::Skipped, why.into());
            return;
        }
        if now <= due + GRACE {
            self.saved.plans[i].since = due;
            self.saved.runs.push(run);
            return;
        }
        let (mut last, mut missed) = (due, 1);
        if !once(&s.when) {
            while let Some(next) = self.due(&s.when, last).filter(|n| now > n + GRACE) {
                (last, missed) = (next, missed + 1);
            }
        }
        self.saved.plans[i].since = last;
        let why = match gap {
            Gap::Asleep => "This PC was asleep at that time.",
            Gap::Started => "This PC or DeskRoost was not running at that time.",
            Gap::Jumped => "The clock of this PC jumped past that time.",
            Gap::None => "An earlier run of this schedule was still open.",
        };
        let detail = match missed {
            1 => why.to_owned(),
            n => format!("{n} runs were missed, this was the last. {why}"),
        };
        self.finish(&run, last, Outcome::Skipped, detail);
    }

    fn move_runs(
        &mut self,
        now: Millis,
        booted: Millis,
        gap: Gap,
        facts: &Facts,
    ) -> Vec<(Action, Entry)> {
        let mut out: Vec<(Action, Entry)> = Vec::new();
        for mut run in std::mem::take(&mut self.saved.runs) {
            let rules = self
                .saved
                .plans
                .iter()
                .find(|p| p.schedule.id == run.schedule)
                .map(|p| p.schedule.clone());
            let skip = |why: String| Some((Outcome::Skipped, why));
            let end = match run.at {
                Some(at) if now > at + GRACE => skip(
                    match gap {
                        Gap::Asleep => "This PC was asleep at that time.",
                        Gap::Started => "This PC or DeskRoost was not running at that time.",
                        _ => "The clock of this PC jumped past that time.",
                    }
                    .into(),
                ),
                None if gap == Gap::Asleep => skip(format!(
                    "This PC went to sleep while the run waited: {}.",
                    run.waits_for.join(", ")
                )),
                None if run.waiting_since.is_some_and(|since| since < booted) => {
                    skip("This PC was restarted while the run waited.".into())
                }
                Some(_) if !out.is_empty() && run.at.is_some_and(|at| at <= now + GRACE) => {
                    skip("Another schedule ran at the same moment.".into())
                }
                Some(at) if gap != Gap::None => {
                    let warn = rules
                        .as_ref()
                        .map_or(0, |r| Millis::from(r.warn_minutes) * MINUTE);
                    run.at = Some(at.max(now + warn.min(REACT)));
                    None
                }
                Some(at) if now < at => None,
                Some(_) if run.manual => Some((Outcome::Done, String::new())),
                _ => match (&rules, &facts.conditions) {
                    (Some(rules), Some(c)) => self.weigh(&mut run, rules, c, facts, now),
                    _ => None,
                },
            };
            match end {
                None => self.saved.runs.push(run),
                Some((outcome, detail)) => {
                    self.finish(&run, now, outcome, detail);
                    if outcome == Outcome::Done {
                        out.push((run.action, self.saved.history[0].clone()));
                    }
                }
            }
        }
        out
    }

    /// Runs, waits on or gives up, by the rules of the schedule.
    fn weigh(
        &self,
        run: &mut Run,
        s: &Schedule,
        c: &Conditions,
        facts: &Facts,
        now: Millis,
    ) -> Option<(Outcome, String)> {
        // A chat that starts again during the warning means that they have not all finished.
        let chat_rule = if s.when == When::Chats {
            Rule::Wait
        } else {
            s.chat
        };
        let mut waits = Vec::new();
        for (rule, going_on) in [
            (chat_rule, chats_running(facts.chats.as_ref())),
            (
                s.user,
                match c.someone {
                    Some(true) => Some("someone is using the PC".into()),
                    Some(false) => None,
                    None => Some("DeskRoost cannot tell whether someone is using the PC".into()),
                },
            ),
            (
                s.cpu,
                match c.cpu_percent {
                    Some(p) if p < BUSY_PERCENT => None,
                    Some(_) => Some("the processor is busy".into()),
                    None => Some("the processor load cannot be read".into()),
                },
            ),
            (
                Rule::Wait,
                (s.action == Action::Suspend && self.awake(facts))
                    .then(|| "keep awake is on".to_owned()),
            ),
        ] {
            match (rule, going_on) {
                (Rule::Skip, Some(why)) => {
                    return Some((Outcome::Skipped, format!("{why}.")));
                }
                (Rule::Wait, Some(why)) => waits.push(why),
                _ => {}
            }
        }
        if waits.is_empty() {
            if run.at.is_none() && s.warn_minutes > 0 {
                run.at = Some(now + Millis::from(s.warn_minutes) * MINUTE);
                return None;
            }
            let detail = match run.waiting_since {
                None => String::new(),
                Some(from) => {
                    let time = match (now - from) / MINUTE {
                        0 => "less than a minute".to_owned(),
                        n => format!("{n} min"),
                    };
                    format!("Waited {time}, because {}.", run.waits_for.join(", "))
                }
            };
            return Some((Outcome::Done, detail));
        }
        let end = *run
            .gives_up
            .get_or_insert(now + Millis::from(s.wait_minutes) * MINUTE);
        run.waiting_since.get_or_insert(now);
        run.at = None;
        if now >= end {
            return Some((
                Outcome::Skipped,
                format!("Waited {} min, but {}.", s.wait_minutes, waits.join(", ")),
            ));
        }
        run.waits_for = waits;
        None
    }

    /// The system did not do what the history says.
    pub fn failed(&mut self, entry: &Entry, why: &str) {
        if let Some(e) = self.saved.history.iter_mut().find(|e| *e == entry) {
            e.outcome = Outcome::Failed;
            e.detail = why.to_owned();
        }
    }

    pub fn show(&self, state: &mut State) {
        let s = &self.saved;
        let a = &mut state.awake;
        a.keep.clone_from(&s.keep);
        a.until = s.until;
        a.stopped.clone_from(&s.stopped);
        (a.auto, a.screen, a.lid, a.low_battery) = (s.auto, s.screen, s.lid, s.low_battery);
        state.history.clone_from(&s.history);
        let about_to_run = |p: &Plan| {
            let mut runs = s.runs.iter();
            runs.any(|r| !r.manual && r.schedule == p.schedule.id)
        };
        state.schedules = s
            .plans
            .iter()
            .map(|p| Planned {
                schedule: p.schedule.clone(),
                next: (p.schedule.on && !(once(&p.schedule.when) && about_to_run(p)))
                    .then(|| self.due(&p.schedule.when, p.since))
                    .flatten(),
            })
            .collect();
        state.pending = s
            .runs
            .iter()
            .map(|r| Pending {
                id: r.id,
                schedule: r.schedule,
                action: r.action,
                by: r.by.clone(),
                at: r.at,
                gives_up: r.gives_up.filter(|_| r.at.is_none()),
                waits_for: if r.at.is_none() {
                    r.waits_for.clone()
                } else {
                    Vec::new()
                },
            })
            .collect();
        state
            .pending
            .sort_by_key(|p| p.at.or(p.gives_up).unwrap_or(Millis::MAX));
    }
}

fn chats_running(chats: Option<&Chats>) -> Option<String> {
    let Some(c) = chats else {
        return Some("the Claude chats cannot be read".into());
    };
    let is = |n: usize| if n == 1 { "is" } else { "are" };
    if !c.running.is_empty() {
        let names = c.running.join(" and ");
        return Some(format!("{names} {} running", is(c.running.len())));
    }
    (!c.silent.is_empty()).then(|| {
        format!(
            "DeskRoost cannot tell whether {} {} running",
            c.silent.join(" and "),
            is(c.silent.len())
        )
    })
}

/// Switches itself off after one run.
fn once(when: &When) -> bool {
    matches!(when, When::Once { .. } | When::After { .. } | When::Chats)
}

pub fn describe(when: &When) -> String {
    const NAMES: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    match when {
        When::Once { date, time } => format!("once on {date} at {time}"),
        When::Daily { time } => format!("every day at {time}"),
        When::Days { days, time } => {
            let names: Vec<_> = days
                .iter()
                .filter_map(|d| NAMES.get(usize::from(*d)).copied())
                .collect();
            format!("{} at {time}", names.join(", "))
        }
        When::After { minutes } => format!("{minutes} min after it was switched on"),
        When::Chats => "when all Claude chats have finished".into(),
    }
}
