//! What a message says. Only numbers, PC names, account names and process names go in here: never a
//! path, a command, a window title or chat text.

use deskroost_proto::{DriveSample, Limits, Millis, NetKind, PcInfo, Process, Sample};
use serde::{Deserialize, Serialize};

use crate::clock::Clock;
use crate::engine::{Change, End, What};
use crate::model::{HOUR, MINUTE, Rule, RuleId};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Message {
    pub title: String,
    pub lines: Vec<String>,
    /// Good news, shown in green.
    pub good: bool,
    pub at: Millis,
    /// For the webhook.
    pub pc: Option<String>,
    pub rule: Option<String>,
    pub state: State,
    /// The chat it is about. Only the user's own browsers get it, to open the chat.
    #[serde(default)]
    pub pane: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum State {
    Active,
    Ended,
    Info,
    Test,
}

/// Last answers of one PC.
#[derive(Debug, Clone, Default)]
pub(crate) struct PcNow {
    pub at: Millis,
    pub sample: Option<Sample>,
    /// The largest first.
    pub top: Vec<Process>,
    pub chats: usize,
    pub unknown_chats: usize,
}

pub(crate) fn bytes(n: u64) -> String {
    let mut v = n as f64;
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB"] {
        if v < 1024.0 {
            break;
        }
        v /= 1024.0;
        unit = next;
    }
    if v >= 100.0 || unit == "B" || unit == "KB" {
        format!("{v:.0} {unit}")
    } else {
        format!("{v:.1} {unit}")
    }
}
pub(crate) fn duration(ms: Millis) -> String {
    let minutes = ms.max(0) / MINUTE;
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, 0) => "less than 1 min".into(),
        (0, 0, m) => format!("{m} min"),
        (0, h, 0) => format!("{h} h"),
        (0, h, m) => format!("{h} h {m} min"),
        (d, 0, _) => format!("{d} d"),
        (d, h, _) => format!("{d} d {h} h"),
    }
}
/// Text from a PC, made safe to stand in one line: no control or invisible direction characters.
pub(crate) fn clean(name: &str) -> String {
    let name = if name.starts_with('/') {
        name.rsplit('/').next().unwrap_or_default()
    } else {
        name
    };
    let text: String = name
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
        .take(40)
        .collect();
    let text = text.trim();
    if text.is_empty() {
        "unnamed".into()
    } else {
        text.into()
    }
}
/// A mount is a file path, so other drives go by their device name.
pub(crate) fn drive_name(d: &DriveSample) -> String {
    match d.mount.as_str() {
        "/" => "system drive".into(),
        "/home" => "home drive".into(),
        _ => format!(
            "drive {}",
            clean(d.device.rsplit('/').next().unwrap_or_default())
        ),
    }
}
pub(crate) fn part(used: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        used as f64 * 100.0 / total as f64
    }
}
pub(crate) fn mem_used(s: &Sample) -> u64 {
    s.mem_total.saturating_sub(s.mem_available)
}
pub(crate) fn drive_used(d: &DriveSample) -> u64 {
    d.total.saturating_sub(d.available)
}
/// Mbit/s over the real links. Tailscale traffic runs over one of them and would count twice.
pub(crate) fn upload(s: &Sample) -> Option<f64> {
    link_speed(s, |n| n.tx_bps)
}
fn link_speed(
    s: &Sample,
    pick: impl Fn(&deskroost_proto::NetSample) -> Option<u64>,
) -> Option<f64> {
    s.nets
        .iter()
        .filter(|n| matches!(n.kind, NetKind::Wifi | NetKind::Ethernet))
        .filter_map(pick)
        .reduce(|a, b| a + b)
        .map(|bps| bps as f64 * 8.0 / 1e6)
}
fn shown(name: &str, place: usize, hide: bool) -> String {
    if hide {
        format!("process {}", place + 1)
    } else {
        clean(name)
    }
}
fn top_lines(now: Option<&PcNow>, count: usize, hide: bool) -> Vec<String> {
    let top = now.map_or(&[][..], |n| &n.top);
    top.iter()
        .take(count)
        .enumerate()
        .map(|(i, p)| {
            format!(
                "{}. {}: {}",
                i + 1,
                shown(&p.name, i, hide),
                bytes(p.rss_bytes)
            )
        })
        .collect()
}
fn ram_line(now: Option<&PcNow>) -> Option<String> {
    let s = now?.sample.as_ref()?;
    let used = mem_used(s);
    Some(format!(
        "RAM now {:.0}% ({} of {})",
        part(used, s.mem_total),
        bytes(used),
        bytes(s.mem_total)
    ))
}

pub(crate) struct Context<'a> {
    pub clock: &'a Clock,
    pub rule: &'a Rule,
    /// Name of the PC, `None` for account rules.
    pub pc: Option<&'a str>,
    pub now: Option<&'a PcNow>,
    pub hide: bool,
    /// Goes to DeskRoost or to the user's own browsers, so it may name the chat.
    pub own: bool,
}

pub(crate) fn message(change: &Change, c: &Context) -> Message {
    let at = c.clock.now();
    let id = change.key.rule;
    let r = &change.reading;
    let pc = c.pc.map(clean);
    let who = match &pc {
        Some(pc) => pc.clone(),
        // The only account of most people, and its name says nothing.
        None if r.name == "default" => "Claude".into(),
        None => format!("Claude account {}", clean(&r.name)),
    };
    let base = |title: String, lines, good, state| Message {
        title: format!("{who}: {title}"),
        lines,
        good,
        at,
        pc: pc.clone(),
        rule: Some(id.id().into()),
        state,
        pane: r.pane.clone().filter(|_| c.own),
    };
    let chat = r.chat.as_deref().filter(|_| c.own && !c.hide).map(clean);
    let lasted = duration(at - change.began);
    let name = if c.hide {
        "process 1".into()
    } else {
        clean(&r.name)
    };
    let above = c.rule.above;
    match &change.what {
        What::WasReset { window } => {
            let line = format!("The {window} limit you used up has been reset. You can continue.");
            return base("limit was reset".into(), vec![line], true, State::Info);
        }
        What::Finished => {
            let worked = duration(r.since.unwrap_or(at) - change.began);
            let title = match &chat {
                Some(chat) => format!("{chat} is finished"),
                None => "a Claude chat is finished".into(),
            };
            let lines = vec![format!("It worked for {worked}.")];
            return base(title, lines, true, State::Info);
        }
        What::Ended(end) => {
            let line = match (id, end) {
                (RuleId::Ram, _) => format!("RAM is under {above:.0}% again after {lasted}."),
                (RuleId::Process, End::Gone) => format!("{name} has ended after {lasted}."),
                (RuleId::Process, _) => {
                    format!("{name} is under {above} GB again after {lasted}.")
                }
                (RuleId::Cpu, _) => format!("CPU is under {above:.0}% again after {lasted}."),
                (RuleId::Drive, _) => {
                    let drive = clean(&r.name);
                    format!("The {drive} is under {above:.0}% again after {lasted}.")
                }
                (RuleId::Swap, _) => format!("Swap is under {above:.0}% again after {lasted}."),
                (RuleId::Heat, _) => format!("CPU is under {above:.0} °C again after {lasted}."),
                (RuleId::Upload, _) => {
                    format!("Upload is under {above} Mbit/s again after {lasted}.")
                }
                (RuleId::Offline, _) => format!("Online again after {lasted}."),
                (RuleId::Waiting, End::Gone) => format!("The chat has ended after {lasted}."),
                (RuleId::Waiting, _) => {
                    format!("The chat got its answer after {lasted}.")
                }
                _ => format!("Over after {lasted}."),
            };
            return base("back to normal".into(), vec![line], true, State::Ended);
        }
        What::Started | What::Repeated => {}
    }
    let mut lines = Vec::new();
    let mut title = String::new();
    let mut say = |t: &str, line: String| {
        title = t.into();
        lines.push(line);
    };
    let reset = |until: Option<Millis>| {
        until.map_or_else(String::new, |u| {
            format!("Resets {} (in {}).", c.clock.moment(u), duration(u - at))
        })
    };
    match id {
        RuleId::Ram => {
            say(
                "RAM is nearly full",
                format!(
                    "RAM at {:.0}% for {lasted} ({} of {})",
                    r.value,
                    bytes(r.used),
                    bytes(r.total)
                ),
            );
            let top = top_lines(c.now, 3, c.hide);
            if !top.is_empty() {
                lines.push("Most memory:".into());
                lines.extend(top);
            }
        }
        RuleId::Process => {
            say(
                "one process uses a lot of RAM",
                format!(
                    "{name} uses {}, above {above} GB for {lasted}",
                    bytes(r.used)
                ),
            );
            lines.extend(ram_line(c.now));
        }
        RuleId::Cpu => say(
            "CPU is busy",
            format!("CPU at {:.0}%, above {above:.0}% for {lasted}", r.value),
        ),
        RuleId::Drive => say(
            if r.level > 1 {
                "a drive is almost full"
            } else {
                "a drive is nearly full"
            },
            format!(
                "The {} is {:.0}% full, {} free",
                clean(&r.name),
                r.value,
                bytes(r.total.saturating_sub(r.used))
            ),
        ),
        RuleId::Swap => say(
            "swap is filling up",
            format!(
                "Swap at {:.0}% for {lasted} ({} of {})",
                r.value,
                bytes(r.used),
                bytes(r.total)
            ),
        ),
        RuleId::Heat => say(
            "CPU is hot",
            format!("CPU at {:.0} °C, above {above:.0} °C for {lasted}", r.value),
        ),
        RuleId::Upload => say(
            "upload is unusually high",
            format!(
                "Upload at {:.0} Mbit/s, above {above} Mbit/s for {lasted}",
                r.value
            ),
        ),
        RuleId::Offline => say("PC is offline", format!("Not reachable for {lasted}.")),
        RuleId::Waiting => {
            say(
                &match &chat {
                    Some(chat) => format!("{chat} needs your input"),
                    None => "a Claude chat needs your input".into(),
                },
                format!("Waiting for an answer for {lasted}."),
            );
        }
        RuleId::FiveHour | RuleId::Weekly => {
            let window = if id == RuleId::Weekly {
                "weekly"
            } else {
                "5-hour"
            };
            say(
                &format!("{window} limit nearly used"),
                format!("{:.0}% of the {window} limit is used.", r.value),
            );
            lines.push(reset(r.until));
            if id == RuleId::Weekly && r.level < 2 {
                lines.push("The next warning comes at 95%.".into());
            }
        }
        RuleId::Forecast => {
            say(
                "limit runs out early",
                format!(
                    "At the average pace so far, the weekly limit runs out {} before it resets.",
                    duration((r.value * HOUR as f64) as Millis)
                ),
            );
            lines.push(reset(r.until));
            lines.push("This is an estimate.".into());
        }
        RuleId::Done | RuleId::Reset => {}
    }
    if change.what == What::Repeated {
        lines.push(format!(
            "Reminder: this started at {}.",
            c.clock.moment(change.began)
        ));
    }
    base(title, lines, false, State::Active)
}

pub(crate) fn test(at: Millis) -> Message {
    Message {
        title: "test".into(),
        lines: vec!["This channel works. Alerts from DeskRoost will arrive here.".into()],
        good: true,
        at,
        pc: None,
        rule: None,
        state: State::Test,
        pane: None,
    }
}

// ------------------------------------------------------------ answers of the bot

pub(crate) struct PcReport<'a> {
    pub info: &'a PcInfo,
    pub now: Option<&'a PcNow>,
}
/// After this long without an answer the numbers are not shown as current.
const STALE: Millis = 2 * MINUTE;

pub(crate) fn command(
    text: &str,
    pcs: &[PcReport],
    limits: &[Limits],
    clock: &Clock,
    hide: bool,
) -> String {
    // In groups Telegram adds the name of the bot.
    let word = text.split_whitespace().next().unwrap_or_default();
    let word = word.split('@').next().unwrap_or_default();
    match word {
        "/status" => per_pc(pcs, clock, status),
        "/top" => per_pc(pcs, clock, |n| {
            if n.top.is_empty() {
                vec!["no process list yet".into()]
            } else {
                top_lines(Some(n), 5, hide)
            }
        }),
        "/disk" => per_pc(pcs, clock, |n| {
            let drives = n.sample.iter().flat_map(|s| &s.drives);
            drives
                .take(12)
                .map(|d| {
                    let used = part(drive_used(d), d.total);
                    format!(
                        "{}: {used:.0}% full, {} free of {}",
                        drive_name(d),
                        bytes(d.available),
                        bytes(d.total)
                    )
                })
                .collect()
        }),
        "/usage" => usage(limits, clock),
        _ => "Commands: /status, /top, /disk, /usage. They only read.".into(),
    }
}
fn per_pc(pcs: &[PcReport], clock: &Clock, lines: impl Fn(&PcNow) -> Vec<String>) -> String {
    let now = clock.now();
    let parts: Vec<String> = pcs
        .iter()
        .take(10)
        .map(|pc| {
            let name = clean(&pc.info.name);
            let fresh = pc.now.filter(|n| now - n.at < STALE);
            match (pc.info.online, fresh) {
                (false, _) => match pc.info.last_seen {
                    Some(seen) => format!("{name}: offline since {}", clock.moment(seen)),
                    None => format!("{name}: offline"),
                },
                (true, None) => format!("{name}: no answer yet"),
                (true, Some(n)) => format!("{name}\n{}", lines(n).join("\n")),
            }
        })
        .collect();
    if parts.is_empty() {
        "DeskRoost has no PCs yet.".into()
    } else {
        parts.join("\n\n")
    }
}
fn status(n: &PcNow) -> Vec<String> {
    let Some(s) = &n.sample else {
        return vec!["no readings yet".into()];
    };
    let mut out = Vec::new();
    let heat = s
        .cpu_temp_c
        .map_or_else(String::new, |t| format!(", {t:.0} °C"));
    if let Some(cpu) = s.cpu_percent {
        out.push(format!("CPU {cpu:.0}%{heat}"));
    }
    let used = mem_used(s);
    out.push(format!(
        "RAM {:.0}% ({} of {})",
        part(used, s.mem_total),
        bytes(used),
        bytes(s.mem_total)
    ));
    let fullest = s
        .drives
        .iter()
        .max_by(|a, b| part(drive_used(a), a.total).total_cmp(&part(drive_used(b), b.total)));
    if let Some(d) = fullest {
        out.push(format!(
            "Fullest: {} at {:.0}%",
            drive_name(d),
            part(drive_used(d), d.total)
        ));
    }
    if let (Some(down), Some(up)) = (link_speed(s, |n| n.rx_bps), upload(s)) {
        out.push(format!("Network {down:.1} down, {up:.1} up (Mbit/s)"));
    }
    out
}
fn usage(limits: &[Limits], clock: &Clock) -> String {
    let now = clock.now();
    let window = |name: &str, w: Option<deskroost_proto::LimitWindow>| match w {
        Some(w) if w.resets_at > now => format!(
            "{name} {:.0}%, resets {}",
            w.used_percent,
            clock.moment(w.resets_at)
        ),
        _ => format!("{name}: no reading"),
    };
    let parts: Vec<String> = limits
        .iter()
        .take(20)
        .map(|l| {
            format!(
                "{}\n{}\n{}",
                clean(&l.profile.0),
                window("5-hour", l.five_hour),
                window("Weekly", l.seven_day)
            )
        })
        .collect();
    if parts.is_empty() {
        "No limit readings yet.".into()
    } else {
        parts.join("\n\n")
    }
}
