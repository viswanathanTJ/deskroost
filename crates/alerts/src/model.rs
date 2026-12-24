//! What the user can set: rules, quiet hours and channels.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use deskroost_proto::{Millis, PcId};
use serde::{Deserialize, Serialize};

pub(crate) const MINUTE: Millis = 60_000;
pub(crate) const HOUR: Millis = 60 * MINUTE;
pub(crate) const DAY: Millis = 24 * HOUR;

/// One channel of each kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Telegram,
    Discord,
    Ntfy,
    Email,
    Webhook,
    Browser,
}
impl Kind {
    pub const ALL: [Self; 6] = [
        Self::Telegram,
        Self::Discord,
        Self::Ntfy,
        Self::Email,
        Self::Webhook,
        Self::Browser,
    ];
    /// `Browser` fetches its messages itself.
    pub const SENT: [Self; 5] = [
        Self::Telegram,
        Self::Discord,
        Self::Ntfy,
        Self::Email,
        Self::Webhook,
    ];
    pub fn id(self) -> &'static str {
        match self {
            Self::Telegram => "telegram",
            Self::Discord => "discord",
            Self::Ntfy => "ntfy",
            Self::Email => "email",
            Self::Webhook => "webhook",
            Self::Browser => "browser",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RuleId {
    Ram,
    Process,
    Cpu,
    Drive,
    Swap,
    Heat,
    Upload,
    Offline,
    Waiting,
    Done,
    FiveHour,
    Weekly,
    Forecast,
    Reset,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rule {
    pub on: bool,
    /// In the unit of the rule. Not used by the rules without a threshold.
    pub above: f64,
    /// Minutes.
    pub lasts: u32,
    /// Minutes. 0 sends one message only.
    pub repeat: u32,
    pub back: bool,
    pub channels: BTreeSet<Kind>,
}

impl RuleId {
    pub const ALL: [Self; 14] = [
        Self::Ram,
        Self::Process,
        Self::Cpu,
        Self::Drive,
        Self::Swap,
        Self::Heat,
        Self::Upload,
        Self::Offline,
        Self::Waiting,
        Self::Done,
        Self::FiveHour,
        Self::Weekly,
        Self::Forecast,
        Self::Reset,
    ];
    pub fn id(self) -> &'static str {
        match self {
            Self::Ram => "ram",
            Self::Process => "process",
            Self::Cpu => "cpu",
            Self::Drive => "drive",
            Self::Swap => "swap",
            Self::Heat => "heat",
            Self::Upload => "upload",
            Self::Offline => "offline",
            Self::Waiting => "waiting",
            Self::Done => "done",
            Self::FiveHour => "five_hour",
            Self::Weekly => "weekly",
            Self::Forecast => "forecast",
            Self::Reset => "reset",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Ram => "RAM is nearly full",
            Self::Process => "One process uses a lot of RAM",
            Self::Cpu => "CPU is busy",
            Self::Drive => "A drive is nearly full",
            Self::Swap => "Swap is filling up",
            Self::Heat => "CPU is hot",
            Self::Upload => "Upload is unusually high",
            Self::Offline => "PC is offline",
            Self::Waiting => "A Claude chat needs your input",
            Self::Done => "A Claude chat finished its task",
            Self::FiveHour => "5-hour limit is nearly used",
            Self::Weekly => "Weekly limit is nearly used",
            Self::Forecast => "Forecast: limit runs out before reset",
            Self::Reset => "Limit was reset, you can continue",
        }
    }
    /// A limit belongs to a Claude account, not to a PC.
    pub fn per_account(self) -> bool {
        matches!(
            self,
            Self::FiveHour | Self::Weekly | Self::Forecast | Self::Reset
        )
    }
    /// Allowed thresholds.
    pub fn range(self) -> Option<(f64, f64)> {
        Some(match self {
            Self::Ram | Self::Drive | Self::FiveHour | Self::Weekly => (50.0, 99.0),
            Self::Cpu => (50.0, 99.0),
            Self::Process => (1.0, 512.0),
            Self::Swap => (10.0, 99.0),
            Self::Heat => (50.0, 110.0),
            Self::Upload => (1.0, 10_000.0),
            Self::Forecast => (1.0, 72.0),
            Self::Offline | Self::Waiting | Self::Done | Self::Reset => return None,
        })
    }
    pub fn suggested(self) -> Rule {
        let (on, above, lasts, repeat) = match self {
            Self::Ram => (true, 90.0, 5, 30),
            Self::Process => (true, 8.0, 10, 30),
            Self::Cpu => (false, 90.0, 10, 30),
            Self::Drive => (true, 90.0, 1, 360),
            Self::Swap => (true, 50.0, 5, 30),
            Self::Heat => (true, 85.0, 2, 15),
            Self::Upload => (false, 50.0, 10, 60),
            Self::Offline => (true, 0.0, 2, 10),
            Self::Waiting => (true, 0.0, 1, 15),
            Self::Done => (true, 0.0, 2, 0),
            Self::FiveHour | Self::Weekly => (true, 80.0, 0, 0),
            Self::Forecast => (true, 6.0, 30, 0),
            Self::Reset => (true, 0.0, 0, 0),
        };
        Rule {
            on,
            above,
            lasts,
            repeat,
            // One message per question is enough.
            back: !self.per_account() && !matches!(self, Self::Waiting | Self::Done),
            channels: BTreeSet::new(),
        }
    }
    pub fn check(self, rule: &Rule) -> Result<(), String> {
        if let Some((low, high)) = self.range()
            && !(low..=high).contains(&rule.above)
        {
            return Err(format!("Choose a number from {low} to {high}."));
        }
        if rule.lasts > 1440 || rule.repeat > 1440 {
            return Err("Choose at most 1440 minutes, which is one day.".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Quiet {
    pub on: bool,
    /// Minutes after midnight on the hub PC.
    pub from: u16,
    pub to: u16,
}
impl Quiet {
    pub fn covers(self, minute: u16) -> bool {
        self.on
            && if self.from <= self.to {
                (self.from..self.to).contains(&minute)
            } else {
                minute >= self.from || minute < self.to
            }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Settings {
    pub all: BTreeMap<RuleId, Rule>,
    /// Rules that differ on one PC.
    pub own: BTreeMap<String, BTreeMap<RuleId, Rule>>,
    pub hide_names: bool,
    pub quiet: Quiet,
    /// Where people open DeskRoost, learned from the browser that set up a channel.
    pub address: Option<String>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            all: RuleId::ALL.map(|r| (r, r.suggested())).into(),
            own: BTreeMap::new(),
            hide_names: false,
            quiet: Quiet {
                on: false,
                from: 23 * 60,
                to: 7 * 60,
            },
            address: None,
        }
    }
}
impl Settings {
    pub fn rule(&self, pc: Option<&PcId>, id: RuleId) -> Rule {
        pc.and_then(|pc| self.own.get(&pc.0)?.get(&id))
            .or_else(|| self.all.get(&id))
            .cloned()
            .unwrap_or_else(|| id.suggested())
    }
    /// For every PC, or for one.
    pub fn set(&mut self, pc: Option<&PcId>, id: RuleId, rule: Rule) {
        match pc.filter(|_| !id.per_account()) {
            Some(pc) => {
                self.own.entry(pc.0.clone()).or_default().insert(id, rule);
            }
            None => {
                for own in self.own.values_mut() {
                    own.remove(&id);
                }
                self.all.insert(id, rule);
            }
        }
    }
    /// Settings saved before a chat could tell that it finished. True if something changed.
    pub fn upgrade(&mut self, channels: &BTreeSet<Kind>) -> bool {
        if self.all.contains_key(&RuleId::Done) {
            return false;
        }
        let done = Rule {
            channels: channels.clone(),
            ..RuleId::Done.suggested()
        };
        self.all.insert(RuleId::Done, done);
        for rules in std::iter::once(&mut self.all).chain(self.own.values_mut()) {
            // The old suggestion told about a waiting chat only after ten minutes.
            if let Some(w) = rules.get_mut(&RuleId::Waiting)
                && (w.lasts, w.repeat, w.back) == (10, 15, true)
            {
                let new = RuleId::Waiting.suggested();
                (w.lasts, w.back) = (new.lasts, new.back);
            }
        }
        true
    }
    pub fn every_rule(&mut self) -> impl Iterator<Item = &mut Rule> {
        self.all
            .values_mut()
            .chain(self.own.values_mut().flat_map(BTreeMap::values_mut))
    }
}

/// Never printed. Serialized only into the database.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Secret(pub String);
impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("(secret)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TelegramChat {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Setup {
    Telegram {
        token: Secret,
        bot_id: i64,
        bot: String,
        chat: Option<TelegramChat>,
    },
    Discord {
        id: String,
        token: Secret,
        name: String,
    },
    Ntfy {
        server: String,
        topic: Secret,
    },
    Email {
        server: String,
        port: u16,
        user: String,
        password: Secret,
        to: String,
    },
    Webhook {
        url: Secret,
        host: String,
        signing: Option<Secret>,
    },
    Browser,
}
impl Setup {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Telegram { .. } => Kind::Telegram,
            Self::Discord { .. } => Kind::Discord,
            Self::Ntfy { .. } => Kind::Ntfy,
            Self::Email { .. } => Kind::Email,
            Self::Webhook { .. } => Kind::Webhook,
            Self::Browser => Kind::Browser,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Channel {
    pub setup: Setup,
    pub follow_quiet: bool,
    pub muted_until: Option<Millis>,
    /// Why messages do not arrive now.
    pub failed: Option<String>,
    pub last_sent: Option<Millis>,
}
impl Channel {
    pub fn new(setup: Setup) -> Self {
        Self {
            setup,
            follow_quiet: true,
            muted_until: None,
            failed: None,
            last_sent: None,
        }
    }
    pub fn muted(&self, now: Millis) -> bool {
        self.muted_until.is_some_and(|until| until > now)
    }
}
