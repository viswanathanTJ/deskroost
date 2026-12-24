//! Asks the PCs, runs the rules and queues what they say.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use anyhow::Result;
use deskroost_proto::{
    AgentReply, AgentReq, Chat, ChatState, Limits, Millis, PcId, PcInfo, Process, Sample,
};
use futures_util::future::join_all;
use tokio::time::MissedTickBehavior;

use crate::engine::{Change, End, Key, Reading, Round, What};
use crate::model::{Channel, HOUR, Kind, MINUTE, RuleId, Settings};
use crate::store::Store;
use crate::text::{self, Context, Message, PcNow, State, part};
use crate::{Alerts, EVERY, Live};

const ANSWER_WITHIN: std::time::Duration = std::time::Duration::from_secs(10);
const BROWSER_WAITS: Millis = 10 * MINUTE;
/// The same when a push service still has to take it.
const PUSH_WAITS: Millis = crate::TOO_OLD;
/// A drive above this comes through in quiet hours.
const DRIVE_URGENT: f64 = 95.0;
const WEEKLY_AGAIN: f64 = 95.0;
const TOP: usize = 5;

#[derive(Default)]
pub(crate) struct Got {
    pub sample: Option<Sample>,
    pub processes: Option<Vec<Process>>,
    pub chats: Option<Vec<Chat>>,
    pub limits: Option<Vec<Limits>>,
}

impl Alerts {
    pub(crate) async fn watch(self: Arc<Self>) {
        let mut every = tokio::time::interval(EVERY);
        every.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut round = 0;
        loop {
            every.tick().await;
            // An error here is most often a full disk. The next round tries the same again.
            if let Err(e) = self.look(round).await {
                tracing::error!("the alert rules could not run: {e:#}");
            }
            round += 1;
        }
    }

    /// One round. The heavier questions are asked less often.
    pub(crate) async fn look(self: &Arc<Self>, round: u64) -> Result<()> {
        let pcs = self.pcs.pcs();
        let asked = pcs.iter().filter(|p| p.online).map(async |p| {
            let ask = async |due: bool, req: AgentReq| {
                if !due {
                    return None;
                }
                let answer = self.pcs.request(&p.id, req);
                match tokio::time::timeout(ANSWER_WITHIN, answer).await {
                    Ok(Ok(reply)) => Some(reply),
                    Ok(Err(e)) => {
                        tracing::debug!("a PC gave no reading: {e}");
                        None
                    }
                    Err(_) => None,
                }
            };
            let (sample, processes, chats, limits) = tokio::join!(
                ask(true, AgentReq::Sample),
                ask(round.is_multiple_of(2), AgentReq::Processes),
                // Someone may be waiting for these.
                ask(true, AgentReq::Chats),
                ask(round.is_multiple_of(4), AgentReq::Limits),
            );
            let mut got = Got::default();
            for reply in [sample, processes, chats, limits].into_iter().flatten() {
                match reply {
                    AgentReply::Sample(s) => got.sample = Some(s),
                    AgentReply::Processes(p) => got.processes = Some(p),
                    AgentReply::Chats(c) => got.chats = Some(c),
                    AgentReply::Limits(l) => got.limits = Some(l),
                    _ => {}
                }
            }
            (p.id.clone(), got)
        });
        let got: Vec<(PcId, Got)> = join_all(asked).await;
        self.work(move |a, live| a.apply(live, round, &pcs, got))
            .await?;
        self.wake_all();
        Ok(())
    }

    fn apply(
        &self,
        live: &mut Live,
        round: u64,
        pcs: &[PcInfo],
        got: Vec<(PcId, Got)>,
    ) -> Result<()> {
        let now = self.clock.now();
        let input = read(live, now, pcs, got);
        let settings = &live.settings;
        let mut engine = live.engine.clone();
        let changes = engine.step(now, &input, &|k: &Key| settings.rule(k.pc.as_ref(), k.rule));
        let names: BTreeMap<&PcId, &str> = pcs.iter().map(|p| (&p.id, p.name.as_str())).collect();
        let (channels, seen) = (&live.channels, &live.seen);
        let devices = !live.devices.is_empty();
        let saved = live.store.all(|store| {
            for change in &changes {
                let pc = change.key.pc.as_ref();
                let name = pc.map(|id| names.get(id).copied().unwrap_or("a removed PC"));
                let now = pc.and_then(|id| seen.get(id));
                if let Some(event) = self.record(store, channels, settings, change, name, now)? {
                    engine.set_event(&change.key, event);
                }
            }
            for (kind, channel) in channels {
                if !self.quiet_now(settings, channel) {
                    self.summarize(store, settings, *kind, channel)?;
                }
            }
            let waits = if devices { PUSH_WAITS } else { BROWSER_WAITS };
            store.expire_browser(now - waits)?;
            if round.is_multiple_of(240) {
                store.prune(now)?;
            }
            let saved = engine.save()?;
            if saved != live.engine_saved {
                store.put_text("engine", &saved)?;
            }
            Ok(saved)
        })?;
        live.engine = engine;
        live.engine_saved = saved;
        Ok(())
    }

    /// Writes a change into the history and queues its messages. Returns the row of a new alert.
    fn record(
        &self,
        store: &Store,
        channels: &BTreeMap<Kind, Channel>,
        settings: &Settings,
        change: &Change,
        pc: Option<&str>,
        now: Option<&PcNow>,
    ) -> Result<Option<i64>> {
        let rule = settings.rule(change.key.pc.as_ref(), change.key.rule);
        let write = |hide, own| {
            let context = Context {
                clock: &self.clock,
                rule: &rule,
                pc,
                now,
                hide,
                own,
            };
            text::message(change, &context)
        };
        // DeskRoost itself always shows the names.
        let kept = write(false, true);
        let mut new = None;
        let mut tell = true;
        let mut urgent = false;
        let event = match (&change.what, change.event) {
            (What::Started, _) => {
                urgent = change.key.rule == RuleId::Offline || is_urgent_drive(change);
                let id = store.add_event(&kept, "active")?;
                new = Some(id);
                id
            }
            (What::Repeated, Some(id)) => {
                urgent = is_urgent_drive(change);
                store.remind_event(id, &kept.lines.join("\n"))?;
                id
            }
            (What::Ended(end), Some(id)) => {
                let how = match end {
                    End::Normal | End::Gone => kept.lines.join(" "),
                    End::Quietly(why) => (*why).to_owned(),
                };
                store.end_event(id, kept.at, &how)?;
                tell = rule.back && !matches!(end, End::Quietly(_));
                id
            }
            (What::WasReset { .. } | What::Finished, _) => store.add_event(&kept, "info")?,
            (What::Repeated | What::Ended(_), None) => return Ok(None),
        };
        if tell {
            for kind in &rule.channels {
                let message = write(settings.hide_names, *kind == Kind::Browser);
                self.queue(store, channels, settings, *kind, event, &message, urgent)?;
            }
        }
        Ok(new)
    }

    /// One message for everything that was held back.
    fn summarize(
        &self,
        store: &Store,
        settings: &Settings,
        kind: Kind,
        channel: &Channel,
    ) -> Result<()> {
        let held = store.held(kind)?;
        if held.is_empty() {
            return Ok(());
        }
        store.release_held(kind)?;
        let now = self.clock.now();
        if channel.muted(now) {
            return Ok(());
        }
        let message = summary(&self.clock, held, settings);
        store.add_delivery(None, kind, &message, crate::store::Delivery::Waiting)
    }
}

fn is_urgent_drive(change: &Change) -> bool {
    change.key.rule == RuleId::Drive && change.reading.level > 1
}

pub(crate) fn summary(
    clock: &crate::clock::Clock,
    held: Vec<crate::store::Held>,
    settings: &Settings,
) -> Message {
    const SHOWN: usize = 12;
    let mut lines: Vec<(i64, String)> = Vec::new();
    for h in held {
        if lines.iter().any(|(event, _)| *event == h.event) {
            continue;
        }
        let mut line = format!("{} {}", clock.moment(h.message.at), h.message.title);
        if let Some(end) = h.ended_at.filter(|_| h.message.state == State::Active) {
            line.push_str(&format!(", over at {}", clock.moment(end)));
        }
        lines.push((h.event, line));
    }
    let count = lines.len();
    let mut lines: Vec<String> = lines.into_iter().take(SHOWN).map(|(_, l)| l).collect();
    if count > SHOWN {
        lines.push(format!(
            "and {} more, see History in DeskRoost",
            count - SHOWN
        ));
    }
    let time = |m: u16| format!("{:02}:{:02}", m / 60, m % 60);
    let q = settings.quiet;
    lines.insert(
        0,
        format!("Quiet hours: {} to {}", time(q.from), time(q.to)),
    );
    Message {
        title: format!(
            "{count} {} in quiet hours",
            if count == 1 { "alert" } else { "alerts" }
        ),
        lines,
        good: false,
        at: clock.now(),
        pc: None,
        rule: None,
        state: State::Info,
        pane: None,
    }
}

/// Keeps the answers and turns them into readings.
fn read(live: &mut Live, now: Millis, pcs: &[PcInfo], got: Vec<(PcId, Got)>) -> Round {
    let mut round = Round {
        known: pcs.iter().map(|p| p.id.clone()).collect(),
        ..Round::default()
    };
    live.seen.retain(|id, _| round.known.contains(id));
    let settings = &live.settings;
    for p in pcs {
        let key = Key {
            rule: RuleId::Offline,
            pc: Some(p.id.clone()),
            item: String::new(),
        };
        let reading = Reading {
            level: u8::from(!p.online),
            ..Reading::default()
        };
        round.readings.insert(key, reading);
    }
    let mut fresh_limits = false;
    for (id, got) in got {
        let seen = live.seen.entry(id.clone()).or_default();
        let mut put = |rule: RuleId, item: String, value: f64, r: Reading| {
            let above = settings.rule(Some(&id), rule).above;
            let level = match rule {
                RuleId::Waiting => r.level,
                RuleId::Drive if value > above && value > DRIVE_URGENT => 2,
                _ => u8::from(value > above),
            };
            let key = Key {
                rule,
                pc: Some(id.clone()),
                item,
            };
            round.readings.insert(key, Reading { level, value, ..r });
        };
        if let Some(s) = got.sample {
            let sized = |used, total| Reading {
                used,
                total,
                ..Reading::default()
            };
            if s.mem_total > 0 {
                let used = text::mem_used(&s);
                let value = part(used, s.mem_total);
                put(RuleId::Ram, String::new(), value, sized(used, s.mem_total));
            }
            if s.swap_total > 0 {
                let value = part(s.swap_used, s.swap_total);
                let r = sized(s.swap_used, s.swap_total);
                put(RuleId::Swap, String::new(), value, r);
            }
            for (rule, value) in [
                (RuleId::Cpu, s.cpu_percent.map(f64::from)),
                (RuleId::Heat, s.cpu_temp_c.map(f64::from)),
                (RuleId::Upload, text::upload(&s)),
            ] {
                if let Some(value) = value {
                    put(rule, String::new(), value, Reading::default());
                }
            }
            for d in s.drives.iter().filter(|d| d.total > 0) {
                let used = text::drive_used(d);
                let r = Reading {
                    name: text::drive_name(d),
                    ..sized(used, d.total)
                };
                put(RuleId::Drive, d.mount.clone(), part(used, d.total), r);
            }
            seen.sample = Some(s);
            seen.at = now;
        }
        if let Some(mut list) = got.processes {
            list.sort_unstable_by_key(|p| std::cmp::Reverse(p.rss_bytes));
            let above = settings.rule(Some(&id), RuleId::Process).above;
            let follows = live.engine.follows(RuleId::Process, &id);
            for p in &list {
                let value = p.rss_bytes as f64 / f64::from(1 << 30);
                // The list is sorted. Small ones matter only as the end of an alert.
                if value <= above && !follows {
                    break;
                }
                let r = Reading {
                    used: p.rss_bytes,
                    name: p.name.clone(),
                    ..Reading::default()
                };
                put(
                    RuleId::Process,
                    format!("{} {}", p.pid, p.start_ticks),
                    value,
                    r,
                );
            }
            list.truncate(TOP);
            seen.top = list;
            round.complete.insert((RuleId::Process, id.clone()));
        }
        if let Some(chats) = got.chats {
            seen.chats = chats.len();
            seen.unknown_chats = 0;
            let pids: BTreeSet<u32> = chats.iter().map(|c| c.pid).collect();
            for c in chats {
                if c.state == ChatState::Unknown {
                    seen.unknown_chats += 1;
                    // Not an answer: the alert of this chat stays as it is.
                    round.unknown.insert(chat_key(&id, &c));
                    continue;
                }
                let about = Reading {
                    name: c.profile.0.clone(),
                    chat: c.name.clone(),
                    pane: c.pane.as_ref().map(|p| p.0.clone()),
                    since: c.state_since,
                    ..Reading::default()
                };
                let this = (id.clone(), c.pid);
                if c.state == ChatState::Running {
                    let began = c.state_since.unwrap_or(now);
                    live.working.entry(this).or_insert(began);
                } else if c.state == ChatState::Idle
                    && let Some(began) = live.working.remove(&this)
                {
                    // A question in between belongs to the same task.
                    let key = Key {
                        rule: RuleId::Done,
                        ..chat_key(&id, &c)
                    };
                    round.finished.push((key, began, about.clone()));
                }
                let waits = c.state == ChatState::Waiting;
                let r = Reading {
                    level: u8::from(waits),
                    since: c.state_since.filter(|_| waits),
                    ..about
                };
                put(RuleId::Waiting, chat_key(&id, &c).item, 0.0, r);
            }
            round.complete.insert((RuleId::Waiting, id.clone()));
            live.working
                .retain(|(pc, pid), _| *pc != id || pids.contains(pid));
        }
        for l in got.limits.unwrap_or_default() {
            fresh_limits = true;
            // An account can be used on several PCs. The newest report counts.
            let known = live.limits.get(&l.profile.0).map(|k| k.updated_at);
            if known.is_none_or(|k| k <= l.updated_at) {
                live.limits.insert(l.profile.0.clone(), l);
            }
        }
    }
    if fresh_limits {
        for l in live.limits.values() {
            read_limits(&mut round, settings, l, now);
        }
    }
    round
}

fn chat_key(pc: &PcId, c: &Chat) -> Key {
    Key {
        rule: RuleId::Waiting,
        pc: Some(pc.clone()),
        // The id of a chat can become known later, the process stays.
        item: format!("pid {}", c.pid),
    }
}

fn read_limits(round: &mut Round, settings: &Settings, l: &Limits, now: Millis) {
    let account = &l.profile.0;
    let mut put = |rule: RuleId, level: u8, value: f64, until: Millis| {
        let key = Key {
            rule,
            pc: None,
            item: account.clone(),
        };
        let reading = Reading {
            level,
            value,
            name: account.clone(),
            until: Some(until),
            ..Reading::default()
        };
        round.readings.insert(key, reading);
    };
    let above = |rule| settings.rule(None, rule).above;
    if let Some(w) = l.five_hour.filter(|w| w.resets_at > now) {
        let level = u8::from(w.used_percent >= above(RuleId::FiveHour));
        put(RuleId::FiveHour, level, w.used_percent, w.resets_at);
        round
            .limits
            .push((account.clone(), "5-hour", w.used_percent, w.resets_at));
    }
    if let Some(w) = l.seven_day.filter(|w| w.resets_at > now) {
        let level = if w.used_percent < above(RuleId::Weekly) {
            0
        } else if w.used_percent < WEEKLY_AGAIN {
            1
        } else {
            2
        };
        put(RuleId::Weekly, level, w.used_percent, w.resets_at);
        // A reading can be hours old, so its pace is taken at its own time.
        let read = l.updated_at.min(now);
        let early = runs_out_early(w.used_percent, w.resets_at, 168.0, read).unwrap_or(0.0);
        let level = u8::from(early >= above(RuleId::Forecast));
        put(RuleId::Forecast, level, early, w.resets_at);
        round
            .limits
            .push((account.clone(), "weekly", w.used_percent, w.resets_at));
    }
}

/// Hours between the end of the limit and its reset, at the average pace since the window began.
/// `None` when it lasts, or when it is too early to tell. The same as `forecast` in `chart.ts`.
pub(crate) fn runs_out_early(
    used: f64,
    resets_at: Millis,
    length: f64,
    now: Millis,
) -> Option<f64> {
    let left = ((resets_at - now) as f64 / HOUR as f64).max(0.0);
    let passed = (length - left).max(0.0);
    if passed < length * 0.05 || used < 1.0 {
        return None;
    }
    let out = ((100.0 - used) * passed / used).max(0.0);
    (out < left).then_some(left - out)
}
