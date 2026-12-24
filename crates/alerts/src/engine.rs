//! Decides when an alert starts, repeats and ends. No clock, no I/O.

use std::collections::{BTreeMap, BTreeSet};

use deskroost_proto::{Millis, PcId};
use serde::{Deserialize, Serialize};

use crate::model::{DAY, HOUR, MINUTE, Rule, RuleId};

/// Readings further apart than this say nothing about the time between them.
const GAP: Millis = 2 * MINUTE;
/// A value must stay normal this long, so one that swings around the threshold stays one alert.
const CALM: Millis = MINUTE;
/// An alert without any data for this long ends without a message.
const FORGET: Millis = DAY;
/// Two reports of one limit window differ by less than this.
const SAME_WINDOW: Millis = 30 * MINUTE;
/// A reset that is older than this is no news.
const RESET_NEWS: Millis = 12 * HOUR;

/// What an alert is about.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct Key {
    pub rule: RuleId,
    /// `None` for a Claude account.
    pub pc: Option<PcId>,
    /// A drive, process, chat or account.
    pub item: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Reading {
    /// 0 normal, 1 over the threshold, 2 so far over that it is said again.
    pub level: u8,
    pub value: f64,
    /// Bytes, where the rule has them.
    pub used: u64,
    pub total: u64,
    /// Name of the process, drive or account.
    pub name: String,
    /// Name of the chat and where it runs. Only for DeskRoost itself and the user's own browsers.
    pub chat: Option<String>,
    pub pane: Option<String>,
    /// When it started, if the source knows.
    pub since: Option<Millis>,
    /// End of the limit window.
    pub until: Option<Millis>,
}

/// Everything learned in one round.
#[derive(Debug, Default)]
pub(crate) struct Round {
    pub readings: BTreeMap<Key, Reading>,
    /// Lists that arrived complete: what is missing in them has ended.
    pub complete: BTreeSet<(RuleId, PcId)>,
    /// In the list, but without a usable state.
    pub unknown: BTreeSet<Key>,
    pub known: BTreeSet<PcId>,
    /// Chats that stopped working: when they began, and `since` for the end.
    pub finished: Vec<(Key, Millis, Reading)>,
    /// Account and window (`5-hour` or `weekly`), percent used, reset time.
    pub limits: Vec<(String, &'static str, f64, Millis)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    Normal,
    /// The process or chat is gone.
    Gone,
    /// Nothing to tell: rule off, PC removed, limit window over, no data for a day.
    Quietly(&'static str),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum What {
    Started,
    Repeated,
    Ended(End),
    /// A limit that was used up is free again.
    WasReset {
        window: String,
    },
    /// A chat is done with its task.
    Finished,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Change {
    pub key: Key,
    pub what: What,
    /// For an end, only the name is known.
    pub reading: Reading,
    pub began: Millis,
    /// Row in the history, once there is one.
    pub event: Option<i64>,
}

#[derive(Debug, Clone, Default)]
struct Track {
    kept: Kept,
    seen: Millis,
    /// Start of the unbroken time over the threshold.
    steady: Option<Millis>,
    calm: Option<Millis>,
}

/// The part that survives a restart.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Kept {
    active: bool,
    began: Millis,
    /// Highest level told in this alert.
    level: u8,
    sent: Option<Millis>,
    until: Option<Millis>,
    name: String,
    event: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Engine {
    tracks: BTreeMap<Key, Track>,
    /// Used up limits and their reset time.
    hits: BTreeMap<(String, String), Millis>,
}

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    tracks: Vec<(Key, Kept)>,
    hits: Vec<(String, String, Millis)>,
}

impl Engine {
    pub fn load(json: &str, now: Millis) -> serde_json::Result<Self> {
        let saved: Saved = serde_json::from_str(json)?;
        let track = |kept| Track {
            kept,
            seen: now,
            ..Track::default()
        };
        Ok(Self {
            tracks: saved
                .tracks
                .into_iter()
                .map(|(key, kept)| (key, track(kept)))
                .collect(),
            hits: saved
                .hits
                .into_iter()
                .map(|(account, window, at)| ((account, window), at))
                .collect(),
        })
    }
    pub fn save(&self) -> serde_json::Result<String> {
        serde_json::to_string(&Saved {
            tracks: self
                .tracks
                .iter()
                .filter(|(_, t)| t.kept.active || t.kept.sent.is_some())
                .map(|(k, t)| (k.clone(), t.kept.clone()))
                .collect(),
            hits: self
                .hits
                .iter()
                .map(|((account, window), at)| (account.clone(), window.clone(), *at))
                .collect(),
        })
    }
    /// True while something of this rule and PC is watched, so its normal values matter too.
    pub fn follows(&self, rule: RuleId, pc: &PcId) -> bool {
        self.tracks
            .keys()
            .any(|k| k.rule == rule && k.pc.as_ref() == Some(pc))
    }
    pub fn set_event(&mut self, key: &Key, event: i64) {
        if let Some(t) = self.tracks.get_mut(key) {
            t.kept.event = Some(event);
        }
    }

    pub fn step(
        &mut self,
        now: Millis,
        round: &Round,
        rule_of: &dyn Fn(&Key) -> Rule,
    ) -> Vec<Change> {
        let mut changes = Vec::new();
        for (key, reading) in &round.readings {
            let rule = rule_of(key);
            if rule.on && (reading.level > 0 || self.tracks.contains_key(key)) {
                let track = self.tracks.entry(key.clone()).or_default();
                track.read(now, key, reading, &rule, &mut changes);
            }
        }
        self.tracks.retain(|key, track| {
            let rule = rule_of(key);
            let gone = key.pc.as_ref().is_some_and(|pc| !round.known.contains(pc));
            let end = if gone {
                Some(End::Quietly("the PC was removed"))
            } else if !rule.on {
                Some(End::Quietly("the rule was turned off"))
            } else if round.readings.contains_key(key) {
                None
            } else if !round.unknown.contains(key)
                && key
                    .pc
                    .as_ref()
                    .is_some_and(|pc| round.complete.contains(&(key.rule, pc.clone())))
            {
                Some(End::Gone)
            } else if track.kept.until.is_some_and(|until| until <= now) {
                Some(End::Quietly("the limit was reset"))
            } else if now - track.seen >= FORGET {
                Some(End::Quietly("no data for a day"))
            } else {
                None
            };
            let forget = matches!(end, Some(End::Quietly(_)));
            if let Some(end) = end {
                track.end(key, end, &mut changes);
            }
            !forget && (track.kept.active || track.steady.is_some() || track.cooling(now, &rule))
        });
        for (key, began, reading) in &round.finished {
            let rule = rule_of(key);
            let worked = reading.since.unwrap_or(now) - began;
            if rule.on && worked >= Millis::from(rule.lasts) * MINUTE {
                changes.push(Change {
                    key: key.clone(),
                    what: What::Finished,
                    reading: reading.clone(),
                    began: *began,
                    event: None,
                });
            }
        }
        self.resets(now, round, rule_of, &mut changes);
        changes
    }

    fn resets(
        &mut self,
        now: Millis,
        round: &Round,
        rule_of: &dyn Fn(&Key) -> Rule,
        changes: &mut Vec<Change>,
    ) {
        // Before the new readings, which may already belong to the next window.
        self.hits.retain(|(account, window), resets_at| {
            // The clocks of the PCs can differ, so a report of the next window counts too.
            let next_window = round.limits.iter().any(|(a, w, _, at)| {
                a == account && *w == window.as_str() && at - *resets_at > SAME_WINDOW
            });
            if *resets_at > now && !next_window {
                return true;
            }
            let key = Key {
                rule: RuleId::Reset,
                pc: None,
                item: account.clone(),
            };
            if rule_of(&key).on && now - *resets_at < RESET_NEWS {
                changes.push(Change {
                    key,
                    what: What::WasReset {
                        window: window.clone(),
                    },
                    reading: Reading {
                        name: account.clone(),
                        until: Some(*resets_at),
                        ..Reading::default()
                    },
                    began: now,
                    event: None,
                });
            }
            false
        });
        for (account, window, used, resets_at) in &round.limits {
            let key = (account.clone(), (*window).to_owned());
            if *resets_at <= now {
                continue;
            }
            if *used >= 100.0 {
                self.hits.insert(key, *resets_at);
            } else {
                self.hits.remove(&key);
            }
        }
    }
}

impl Track {
    fn read(
        &mut self,
        now: Millis,
        key: &Key,
        reading: &Reading,
        rule: &Rule,
        changes: &mut Vec<Change>,
    ) {
        let next_window = matches!((self.kept.until, reading.until), (Some(old), Some(new)) if new - old > SAME_WINDOW);
        // A chat that was answered and waits again.
        let next_wait = self.kept.active && reading.since.is_some_and(|s| s > self.kept.began);
        if next_window || next_wait {
            self.end(key, End::Quietly("a new one started"), changes);
            if next_window {
                self.kept = Kept::default();
            }
        }
        if now - self.seen > GAP {
            self.steady = None;
            self.calm = None;
        }
        self.seen = now;
        self.kept.name.clone_from(&reading.name);
        if reading.until.is_some() {
            self.kept.until = reading.until;
        }
        if reading.level == 0 {
            self.steady = None;
            // Being online and having answered are facts, not values that swing.
            let wait = match key.rule {
                RuleId::Offline | RuleId::Waiting => 0,
                _ => CALM,
            };
            if now - *self.calm.get_or_insert(now) >= wait {
                self.end(key, End::Normal, changes);
            }
            return;
        }
        self.calm = None;
        let steady = *self.steady.get_or_insert(now);
        if !self.kept.active {
            self.kept.began = reading.since.unwrap_or(steady);
        }
        let from = reading.since.unwrap_or(steady);
        if now - from < Millis::from(rule.lasts) * MINUTE {
            return;
        }
        let rest = Millis::from(rule.repeat) * MINUTE;
        let rested = match self.kept.sent {
            None => true,
            Some(sent) if rule.repeat > 0 => now - sent >= rest,
            // Without a repeat time: once per limit window, and once per alert elsewhere.
            Some(_) => !self.kept.active && reading.until.is_none(),
        };
        let raised = self.kept.sent.is_some() && reading.level > self.kept.level;
        if !(rested || raised) {
            return;
        }
        let what = if self.kept.active {
            What::Repeated
        } else {
            What::Started
        };
        if what == What::Started {
            self.kept.event = None;
        }
        self.kept.active = true;
        self.kept.level = self.kept.level.max(reading.level);
        self.kept.sent = Some(now);
        changes.push(Change {
            key: key.clone(),
            what,
            reading: reading.clone(),
            began: self.kept.began,
            event: self.kept.event,
        });
    }

    fn end(&mut self, key: &Key, end: End, changes: &mut Vec<Change>) {
        self.steady = None;
        if !self.kept.active {
            return;
        }
        self.kept.active = false;
        self.calm = None;
        changes.push(Change {
            key: key.clone(),
            what: What::Ended(end),
            reading: Reading {
                name: self.kept.name.clone(),
                ..Reading::default()
            },
            began: self.kept.began,
            event: self.kept.event,
        });
    }

    /// Still within the repeat time, or in a limit window that was already reported.
    fn cooling(&self, now: Millis, rule: &Rule) -> bool {
        self.kept.sent.is_some_and(|sent| {
            now - sent < Millis::from(rule.repeat) * MINUTE
                || self.kept.until.is_some_and(|until| until > now)
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const T0: Millis = 1_766_000_000_000;

    struct Lab {
        engine: Engine,
        now: Millis,
        rule: Rule,
        key: Key,
    }
    impl Lab {
        fn new(id: RuleId) -> Self {
            Self {
                engine: Engine::default(),
                now: T0,
                rule: Rule {
                    on: true,
                    ..id.suggested()
                },
                key: Key {
                    rule: id,
                    pc: (!id.per_account()).then(|| PcId("a".into())),
                    item: "x".into(),
                },
            }
        }
        fn round(&self) -> Round {
            Round {
                known: [PcId("a".into())].into(),
                ..Round::default()
            }
        }
        fn run(&mut self, round: &Round) -> Vec<What> {
            let rule = self.rule.clone();
            let changes = self.engine.step(self.now, round, &|_| rule.clone());
            changes.into_iter().map(|c| c.what).collect()
        }
        /// A reading every 15 seconds for some minutes.
        fn read(&mut self, minutes: i64, reading: &Reading) -> Vec<(i64, What)> {
            let mut out = Vec::new();
            for _ in 0..minutes * 4 {
                self.now += 15_000;
                let mut round = self.round();
                round.readings.insert(self.key.clone(), reading.clone());
                let at = (self.now - T0) / 1000;
                out.extend(self.run(&round).into_iter().map(|w| (at, w)));
            }
            out
        }
        fn nothing(&mut self, minutes: i64) -> Vec<What> {
            let mut out = Vec::new();
            for _ in 0..minutes * 4 {
                self.now += 15_000;
                let round = self.round();
                out.extend(self.run(&round));
            }
            out
        }
        fn restart(&mut self) {
            self.engine = Engine::load(&self.engine.save().unwrap(), self.now).unwrap();
        }
    }
    fn at(level: u8) -> Reading {
        Reading {
            level,
            ..Reading::default()
        }
    }
    fn whats(v: Vec<(i64, What)>) -> Vec<What> {
        v.into_iter().map(|(_, w)| w).collect()
    }

    #[test]
    fn must_last_then_repeats_then_ends() {
        let mut lab = Lab::new(RuleId::Ram);
        assert_eq!(lab.read(4, &at(1)), []);
        assert_eq!(lab.read(1, &at(0)), [], "a short peak");
        // Over from 5:15 on, so five minutes are full at 10:15, and a repeat comes 30 min later.
        assert_eq!(
            lab.read(40, &at(1)),
            [(615, What::Started), (2415, What::Repeated)]
        );
        assert_eq!(whats(lab.read(3, &at(0))), [What::Ended(End::Normal)]);
    }

    #[test]
    fn a_swinging_value_stays_one_alert() {
        let mut lab = Lab::new(RuleId::Drive);
        assert_eq!(whats(lab.read(3, &at(1))), [What::Started]);
        for _ in 0..40 {
            for level in [0, 0, 1] {
                lab.now += 15_000;
                let mut round = lab.round();
                round.readings.insert(lab.key.clone(), at(level));
                assert_eq!(lab.run(&round), []);
            }
        }
    }

    #[test]
    fn a_new_alert_respects_the_repeat_time_unless_it_is_worse() {
        let mut lab = Lab::new(RuleId::Drive);
        assert_eq!(whats(lab.read(3, &at(1))), [What::Started]);
        assert_eq!(whats(lab.read(3, &at(0))), [What::Ended(End::Normal)]);
        assert_eq!(lab.read(30, &at(1)), [], "six hours have not passed");
        assert_eq!(whats(lab.read(1, &at(2))), [What::Started]);
        assert_eq!(whats(lab.read(3, &at(0))), [What::Ended(End::Normal)]);
        lab.nothing(6 * 60);
        assert_eq!(whats(lab.read(3, &at(1))), [What::Started]);
        assert_eq!(whats(lab.read(3, &at(2))), [What::Repeated], "worse");
    }

    #[test]
    fn no_data_is_not_back_to_normal() {
        let mut lab = Lab::new(RuleId::Ram);
        assert_eq!(whats(lab.read(6, &at(1))), [What::Started]);
        assert_eq!(lab.nothing(120), []);
        assert_eq!(whats(lab.read(6, &at(1))), [What::Repeated]);
        // Time without data does not count as time over the threshold.
        let mut lab = Lab::new(RuleId::Ram);
        assert_eq!(lab.read(2, &at(1)), []);
        assert_eq!(lab.nothing(10), []);
        assert_eq!(lab.read(4, &at(1)), []);
        assert_eq!(whats(lab.read(2, &at(1))), [What::Started]);
        // Only after a day does it end, without a message.
        assert_eq!(
            lab.nothing(25 * 60),
            [What::Ended(End::Quietly("no data for a day"))]
        );
    }

    #[test]
    fn a_restart_repeats_nothing() {
        let mut lab = Lab::new(RuleId::Ram);
        assert_eq!(whats(lab.read(6, &at(1))), [What::Started]);
        lab.restart();
        assert_eq!(lab.read(25, &at(1)), []);
        assert_eq!(whats(lab.read(6, &at(1))), [What::Repeated]);
        lab.restart();
        assert_eq!(whats(lab.read(2, &at(0))), [What::Ended(End::Normal)]);
        // The hub was off for hours: PCs that connect a moment later are not "offline".
        let mut lab = Lab::new(RuleId::Offline);
        assert_eq!(whats(lab.read(3, &at(1))), [What::Started]);
        lab.restart();
        lab.now += 5 * HOUR;
        assert_eq!(lab.read(1, &at(1)), []);
        assert_eq!(whats(lab.read(1, &at(0))), [What::Ended(End::Normal)]);
    }

    #[test]
    fn a_missing_process_has_ended_only_in_a_complete_list() {
        let mut lab = Lab::new(RuleId::Process);
        assert_eq!(whats(lab.read(11, &at(1))), [What::Started]);
        assert_eq!(lab.nothing(1), []);
        let mut round = lab.round();
        round.complete.insert((RuleId::Process, PcId("a".into())));
        assert_eq!(lab.run(&round), [What::Ended(End::Gone)]);
    }

    #[test]
    fn a_chat_counts_from_its_own_start_and_each_wait_is_new() {
        let mut lab = Lab::new(RuleId::Waiting);
        let waits = |since| Reading {
            level: 1,
            since: Some(since),
            ..Reading::default()
        };
        lab.rule.lasts = 10;
        assert_eq!(lab.read(4, &waits(T0 - 8 * MINUTE)), [(120, What::Started)]);
        // Answered and waiting again between two readings.
        assert_eq!(
            whats(lab.read(9, &waits(T0 + 5 * MINUTE))),
            [What::Ended(End::Quietly("a new one started"))]
        );
        assert_eq!(whats(lab.read(8, &waits(T0 + 5 * MINUTE))), [What::Started]);
        assert_eq!(whats(lab.read(1, &at(0))), [What::Ended(End::Normal)]);
    }

    #[test]
    fn a_limit_is_told_once_per_window_and_again_when_worse() {
        let mut lab = Lab::new(RuleId::Weekly);
        let end = T0 + 3 * HOUR;
        let used = |level, until| Reading {
            level,
            until: Some(until),
            ..Reading::default()
        };
        assert_eq!(whats(lab.read(60, &used(1, end))), [What::Started]);
        lab.restart();
        assert_eq!(lab.read(30, &used(1, end + MINUTE)), []);
        assert_eq!(whats(lab.read(60, &used(2, end))), [What::Repeated]);
        assert_eq!(
            whats(lab.read(60, &used(1, end + 168 * HOUR))),
            [
                What::Ended(End::Quietly("a new one started")),
                What::Started
            ]
        );
    }

    #[test]
    fn a_reset_is_told_once_and_only_after_the_limit_was_hit() {
        let mut lab = Lab::new(RuleId::Reset);
        let hit = |lab: &mut Lab, used, reset| {
            let mut round = lab.round();
            round.limits.push(("work".into(), "5-hour", used, reset));
            lab.run(&round)
        };
        let reset = T0 + HOUR;
        assert_eq!(hit(&mut lab, 99.0, reset), []);
        lab.now = reset;
        assert_eq!(lab.nothing(1), [], "it was never used up");
        let reset = lab.now + HOUR;
        assert_eq!(hit(&mut lab, 100.0, reset), []);
        lab.restart();
        lab.now = reset - 1;
        assert_eq!(hit(&mut lab, 100.0, reset), []);
        lab.now = reset;
        let told = What::WasReset {
            window: "5-hour".into(),
        };
        assert_eq!(hit(&mut lab, 0.0, reset + 5 * HOUR), [told]);
        lab.restart();
        assert_eq!(lab.nothing(5), []);
    }

    #[test]
    fn turning_a_rule_off_or_removing_a_pc_ends_without_a_message() {
        let mut lab = Lab::new(RuleId::Ram);
        assert_eq!(whats(lab.read(6, &at(1))), [What::Started]);
        lab.rule.on = false;
        assert_eq!(
            whats(lab.read(1, &at(1))),
            [What::Ended(End::Quietly("the rule was turned off"))]
        );
        lab.rule.on = true;
        assert_eq!(whats(lab.read(6, &at(1))), [What::Started]);
        assert_eq!(
            lab.run(&Round::default()),
            [What::Ended(End::Quietly("the PC was removed"))]
        );
    }
}
