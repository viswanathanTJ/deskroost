//! What Claude Code itself notes about each running chat, in `sessions/<pid>.json` of its settings
//! folder. That format is not documented, so anything unexpected only means "not known".

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::SystemTime;

use deskroost_proto::{ChatState, Millis};
use serde::Deserialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::proc::Stat;
use crate::report::{self, SeenWindow, StatusReport};

/// Enough of the end of a chat file to hold a few replies.
const TAIL: u64 = 256 << 10;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub session_id: String,
    pub cwd: String,
    proc_start: String,
    name: Option<String>,
    name_source: Option<String>,
    status: Option<String>,
    status_updated_at: Option<Millis>,
    pub started_at: Option<Millis>,
    /// Only since this program began. What the user wrote, not a background command that reports back.
    pub prompted_at: Option<Millis>,
    /// When this program went on with another chat than the one it was started with.
    session_since: Option<Millis>,
    kind: Option<String>,
    job_id: Option<String>,
    /// Its chat goes on in the background as this job. The program itself shows the list of those since.
    #[serde(rename = "parkedJobId")]
    pub parked: Option<String>,
}

/// What Claude Code notes about a chat in the background, in `jobs/<id>/state.json`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    #[serde(skip)]
    pub id: String,
    /// Copied from this chat with `/fork`.
    #[serde(rename = "forkParentSessionId")]
    pub fork_of: Option<String>,
}

impl Session {
    pub fn read(profile: &Path, process: &Stat) -> Option<Self> {
        let path = profile.join(format!("sessions/{}.json", process.pid));
        let s: Self = report::read(&path)?;
        // The file of an ended process stays behind, and its pid may come back.
        (s.proc_start == process.start.to_string()).then_some(s)
    }

    /// The program runs for the service of Claude Code, not in a terminal of the user.
    pub fn in_service(&self) -> bool {
        self.kind.as_deref() == Some("bg")
    }

    /// `None` also for one that was only started ahead of time.
    pub fn job(&self, profile: &Path) -> Option<Job> {
        let id = self.job_id.clone().filter(|_| self.in_service())?;
        let job: Job = report::read(&profile.join(format!("jobs/{id}/state.json")))?;
        Some(Job { id, ..job })
    }

    /// Whether this program began the chat in `file` itself, and not with its first one.
    pub fn began(&self, file: &Path) -> bool {
        let born = fs::metadata(file).and_then(|m| m.created()).ok();
        let born = born.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok());
        self.session_since
            .zip(born)
            .is_some_and(|(since, born)| (since - born.as_millis() as Millis).abs() < 60_000)
    }

    pub fn state(&self) -> ChatState {
        match self.status.as_deref() {
            Some("busy") => ChatState::Running,
            Some("waiting") => ChatState::Waiting,
            Some("idle" | "shell") => ChatState::Idle,
            _ => ChatState::Unknown,
        }
    }

    /// The answer is finished, and commands it started go on in the background.
    pub fn in_background(&self) -> bool {
        self.status.as_deref() == Some("shell")
    }

    pub fn since(&self) -> Option<Millis> {
        self.status_updated_at
    }

    /// A made-up name is only the folder with a number, which says less than the folder.
    pub fn name(&self) -> Option<String> {
        let made_up = self.name_source.as_deref() == Some("derived");
        self.name.clone().filter(|n| !made_up && !n.is_empty())
    }

    /// Model of the last reply in the chat itself, not of its helpers.
    pub fn model(&self, profile: &Path) -> Option<String> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Line {
            #[serde(default)]
            is_sidechain: bool,
            message: Message,
        }
        #[derive(Deserialize)]
        struct Message {
            model: String,
        }
        let plain = |c: char| if c.is_ascii_alphanumeric() { c } else { '-' };
        let folder: String = self.cwd.chars().map(plain).collect();
        let path = profile.join("projects").join(folder);
        let mut file = File::open(path.join(format!("{}.jsonl", self.session_id))).ok()?;
        let len = file.metadata().ok()?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(TAIL))).ok()?;
        let mut tail = Vec::new();
        file.take(TAIL).read_to_end(&mut tail).ok()?;
        tail.split(|b| *b == b'\n')
            .rev()
            .filter_map(|l| serde_json::from_slice::<Line>(l).ok())
            .find(|l| !l.is_sidechain && !l.message.model.starts_with('<'))
            .map(|l| l.message.model)
    }
}

/// The limits Claude Code last asked for and keeps in `.claude.json`, for example after `/usage`.
/// They may be hours old, which their time tells.
pub fn kept_limits(file: &Path) -> Option<StatusReport> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct File {
        cached_usage_utilization: Kept,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Kept {
        fetched_at_ms: Millis,
        utilization: Windows,
    }
    #[derive(Deserialize)]
    struct Windows {
        five_hour: Option<Window>,
        seven_day: Option<Window>,
    }
    #[derive(Deserialize)]
    struct Window {
        utilization: Option<f64>,
        resets_at: Option<String>,
    }
    let Kept {
        fetched_at_ms: at,
        utilization,
    } = report::read::<File>(file)?.cached_usage_utilization;
    let seen = |w: Option<Window>| {
        let w = w?;
        let resets = OffsetDateTime::parse(&w.resets_at?, &Rfc3339).ok()?;
        Some(SeenWindow {
            used: w.utilization.filter(|u| (0.0..=100.0).contains(u))?,
            resets_at: resets.unix_timestamp() * 1000,
            at,
        })
    };
    Some(StatusReport {
        five_hour: seen(utilization.five_hour),
        seven_day: seen(utilization.seven_day),
        ..StatusReport::default()
    })
}

/// When Claude Code last noted something, to look again soon after.
pub fn changed(profile: &Path) -> Option<SystemTime> {
    fs::read_dir(profile.join("sessions"))
        .ok()?
        .flatten()
        .filter_map(|e| e.metadata().ok()?.modified().ok())
        .max()
}

/// Whether a terminal with this title shows the list of all chats in the background.
pub fn is_list(title: &str) -> bool {
    title.trim_end().ends_with("claude agents")
}

/// The title a chat gives its terminal: a mark that shows whether it works, then its name.
pub fn name_in_title(title: &str) -> Option<String> {
    let (mark, name) = title.split_once(' ')?;
    let mut mark = mark.chars();
    let known = matches!(mark.next(), Some('✳' | '\u{2800}'..='\u{28ff}')) && mark.next().is_none();
    let name = name.trim();
    (known && !name.is_empty() && name != "Claude Code").then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn limits_kept_by_claude_code() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(".claude.json");
        std::fs::write(
            &file,
            r#"{"other":1,"cachedUsageUtilization":{"fetchedAtMs":5,"utilization":{
            "five_hour":{"utilization":27,"resets_at":"2026-12-23T15:40:00+00:00"},
            "seven_day":{"utilization":null,"resets_at":null},"seven_day_opus":null}}}"#,
        )
        .unwrap();
        let kept = kept_limits(&file).unwrap();
        let five = kept.five_hour.unwrap();
        assert_eq!(
            (five.used, five.resets_at, five.at),
            (27.0, 1_798_040_400_000, 5)
        );
        assert_eq!(kept.seven_day, None);
        std::fs::write(&file, "{}").unwrap();
        assert!(kept_limits(&file).is_none());
    }

    #[test]
    fn titles() {
        assert_eq!(name_in_title("✳ works").as_deref(), Some("works"));
        assert_eq!(
            name_in_title("⠐ fix the login").as_deref(),
            Some("fix the login")
        );
        for other in ["✳ Claude Code", "~/src app", "✳", "vim notes"] {
            assert_eq!(name_in_title(other), None, "{other}");
        }
        assert!(is_list("4 awaiting input · claude agents") && !is_list("✳ agents"));
    }
}
