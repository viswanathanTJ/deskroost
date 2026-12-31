//! Keep awake, power actions and schedules.

use serde::{Deserialize, Serialize};

use crate::Millis;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Req {
    State,
    /// Reads permissions, other locks and the battery again. The answer comes with the next state.
    Refresh,
    /// Keeps the PC awake, or stops doing so.
    Awake {
        keep: Option<Keep>,
    },
    Set {
        option: AwakeOption,
        on: bool,
    },
    /// Runs at once. The viewer has asked the person before.
    Now {
        action: Action,
        phone: bool,
    },
    /// Turns the screen on or off. Only for a PC whose [`State::display`] is set: an older one leaves
    /// the hub on a request it does not know.
    Screen {
        on: bool,
    },
    /// The screen turns itself off after this many seconds without use, never with 0. As above.
    BlankAfter {
        seconds: u32,
    },
    /// Id 0 makes a new schedule.
    Save {
        schedule: Schedule,
    },
    Delete {
        id: u64,
    },
    Turn {
        id: u64,
        on: bool,
    },
    /// Runs a schedule now, with its warning but without its conditions.
    Run {
        id: u64,
        phone: bool,
    },
    /// By 30 minutes.
    Postpone {
        pending: u64,
    },
    Cancel {
        pending: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", content = "data", rename_all = "snake_case")]
pub enum Reply {
    State(Box<State>),
    Done,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Keep {
    Minutes {
        minutes: u32,
    },
    /// Until the next `HH:MM` on the clock of the PC.
    Time {
        time: String,
    },
    Chats,
    Forever,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AwakeOption {
    /// While a Claude chat runs.
    Auto,
    Screen,
    Lid,
    /// Stop below 20% on battery.
    LowBattery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    PowerOff,
    Restart,
    Suspend,
    Lock,
}

/// What a schedule does while something is going on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    Wait,
    Skip,
    Ignore,
}

/// Dates are `YYYY-MM-DD`, times `HH:MM`, both on the clock of the PC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum When {
    Once {
        date: String,
        time: String,
    },
    Daily {
        time: String,
    },
    Days {
        /// 0 is Monday.
        days: Vec<u8>,
        time: String,
    },
    /// Counted from switching the schedule on. Runs once.
    After {
        minutes: u32,
    },
    /// When the last running chat has finished. Runs once.
    Chats,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Schedule {
    pub id: u64,
    pub on: bool,
    pub action: Action,
    pub when: When,
    pub chat: Rule,
    pub user: Rule,
    pub cpu: Rule,
    pub wait_minutes: u32,
    pub warn_minutes: u32,
}

/// Pushed whole on every change while someone watches this PC. Keep it small.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// IANA name such as `Europe/Berlin`. All times of schedules are in it.
    pub zone: Option<String>,
    pub runs_hub: bool,
    pub awake: Box<Awake>,
    /// Other programs that keep the PC from sleeping.
    pub others: Vec<Blocker>,
    pub can: Permissions,
    pub schedules: Vec<Planned>,
    /// Soonest first.
    pub pending: Vec<Pending>,
    /// Newest first.
    pub history: Vec<Entry>,
    /// `None` when it cannot be turned on and off from here.
    #[serde(default)]
    pub display: Option<Display>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Display {
    pub off: bool,
    pub locked: bool,
    /// Turning it off also locks it, as the desktop of this PC is set.
    pub locks: bool,
    /// Seconds without use. 0: never.
    pub blank_after: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Awake {
    /// What the person chose. `None` when off.
    pub keep: Option<Keep>,
    /// End of a timed choice.
    pub until: Option<Millis>,
    pub auto: bool,
    pub screen: bool,
    pub lid: bool,
    pub low_battery: bool,
    /// The PC is really kept from sleeping now.
    pub held: bool,
    /// Something wanted is not in force, in plain words.
    pub problem: Option<String>,
    /// Why it stopped by itself last time.
    pub stopped: Option<Stopped>,
    /// `None` on a PC without one.
    pub battery: Option<Battery>,
    /// The desktop ignores the system's lock for the screen.
    pub screen_unsupported: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stopped {
    pub at: Millis,
    pub why: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Battery {
    pub percent: u8,
    pub in_use: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Blocker {
    pub name: String,
    pub why: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    Yes,
    /// The system wants an administrator password, which a background program cannot give.
    Password,
    No,
    /// The PC cannot do this.
    Missing,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Permissions {
    pub power_off: Permission,
    pub restart: Permission,
    pub suspend: Permission,
    /// Command for a terminal that allows what is refused now.
    pub fix: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Planned {
    pub schedule: Schedule,
    /// `None` when it is off or has no fixed time.
    pub next: Option<Millis>,
}

/// A schedule that is about to run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    pub id: u64,
    pub schedule: u64,
    pub action: Action,
    pub by: String,
    /// `None` while it waits.
    pub at: Option<Millis>,
    /// Waiting ends here and the run is skipped.
    pub gives_up: Option<Millis>,
    pub waits_for: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Done,
    Skipped,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub at: Millis,
    pub action: Action,
    pub by: String,
    pub outcome: Outcome,
    pub detail: String,
}
