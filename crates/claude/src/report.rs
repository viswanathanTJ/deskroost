//! What Claude Code tells us through its hooks and its status line.
//!
//! Both functions run inside Claude Code's own turn, so they never fail or print, and write one small
//! file for the process that called them. Files are named after the process and not the chat id,
//! because two processes may hold the same chat. No chat text is kept.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use deskroost_proto::talk::Status;
use deskroost_proto::{ChatState, Millis};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::proc;

/// Events to install the hook for. Without `Interrupt` and `StopFailure` a chat would look busy
/// forever after Esc or an API error.
pub const HOOK_EVENTS: &[&str] = &[
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PermissionRequest",
    "PermissionDenied",
    "PostToolUse",
    "PostToolUseFailure",
    "PostToolBatch",
    "Notification",
    "SubagentStop",
    "Stop",
    "StopFailure",
    "Interrupt",
    "SessionEnd",
];

pub(crate) const HOOKS: &str = "hooks";
pub(crate) const STATUS: &str = "status";
const MAX_WAITS: usize = 32;

#[derive(Deserialize)]
struct HookInput {
    session_id: String,
    hook_event_name: String,
    /// Set only inside a subagent. `agent_type` is also set for the main chat under `--agent`.
    agent_id: Option<String>,
    cwd: Option<String>,
    model: Option<String>,
    source: Option<String>,
    notification_type: Option<String>,
    tool_name: Option<String>,
    tool_input: Option<serde_json::Value>,
}

/// A question the user has not answered yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Wait {
    agent: Option<String>,
    /// `None` when Claude did not say which tool asks.
    tool: Option<String>,
    input_hash: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct HookReport {
    pub config_dir: Option<PathBuf>,
    pub session: Option<String>,
    /// The chat this process left, so late events do not bring it back.
    ended: Option<String>,
    pub pane: Option<String>,
    pub cwd: Option<String>,
    pub model: Option<String>,
    pub model_at: Millis,
    /// The main chat's own turn, `None` until an event proves it.
    turn: Option<ChatState>,
    waits: Vec<Wait>,
    pub since: Millis,
}

impl HookReport {
    pub fn state(&self) -> ChatState {
        if self.waits.is_empty() {
            self.turn.unwrap_or(ChatState::Unknown)
        } else {
            ChatState::Waiting
        }
    }

    fn apply(&mut self, ev: &HookInput, now: Millis) {
        let before = self.state();
        self.change(ev, now);
        if self.state() != before {
            self.since = now;
        }
    }

    fn change(&mut self, ev: &HookInput, now: Millis) {
        let name = ev.hook_event_name.as_str();
        let main = ev.agent_id.is_none();
        let opens_chat = main && matches!(name, "SessionStart" | "UserPromptSubmit");
        let id = Some(&ev.session_id);
        if opens_chat || (self.session.is_none() && self.ended.as_ref() != id) {
            self.session = id.cloned();
        } else if self.session.as_ref() != id {
            return;
        }
        if main {
            self.cwd = ev.cwd.clone().or(self.cwd.take());
            if ev.model.is_some() && ev.model != self.model {
                self.model = ev.model.clone();
                self.model_at = now;
            }
        }
        match name {
            "SessionStart" if ev.source.as_deref() == Some("compact") => {}
            "SessionStart" if main => self.rest(),
            "SessionEnd" if main => {
                self.ended = self.session.take();
                self.rest();
            }
            // Also sent when a background subagent reports back, while another may still be asking.
            "UserPromptSubmit" if main => {
                self.waits.retain(|w| w.agent.is_some());
                self.turn = Some(ChatState::Running);
            }
            "Interrupt" if main => self.rest(),
            "Stop" | "StopFailure" if main => {
                self.waits.retain(|w| w.agent.is_some());
                self.turn = Some(ChatState::Idle);
            }
            "PermissionRequest" => self.wait(ev.tool_name.clone(), ev),
            "PreToolUse" => {
                self.working(main);
                if ev.tool_name.as_deref() == Some("AskUserQuestion") {
                    self.wait(ev.tool_name.clone(), ev);
                }
            }
            "PostToolUse" | "PostToolUseFailure" | "PermissionDenied" => {
                self.working(main);
                let hash = input_hash(ev);
                self.waits.retain(|w| match &w.tool {
                    None => w.agent != ev.agent_id,
                    Some(tool) => {
                        // The answer is added to the input of these two, so it cannot be compared.
                        let same_input = w.input_hash == hash
                            || matches!(tool.as_str(), "AskUserQuestion" | "ExitPlanMode");
                        !(w.agent == ev.agent_id && w.tool == ev.tool_name && same_input)
                    }
                });
            }
            "PostToolBatch" => {
                self.working(main);
                self.waits.retain(|w| w.agent != ev.agent_id);
            }
            "SubagentStop" => self
                .waits
                .retain(|w| w.agent.is_none() || w.agent != ev.agent_id),
            "Notification" => match ev.notification_type.as_deref() {
                Some("permission_prompt" | "elicitation_dialog" | "elicitation_url_dialog")
                    if self.waits.is_empty() =>
                {
                    self.wait(None, ev);
                }
                Some("elicitation_complete" | "elicitation_response") => {
                    self.waits.retain(|w| w.tool.is_some());
                }
                Some("idle_prompt") if main => {
                    self.waits.retain(|w| w.agent.is_some());
                    self.turn = Some(ChatState::Idle);
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn rest(&mut self) {
        self.waits.clear();
        self.turn = Some(ChatState::Idle);
    }

    fn working(&mut self, main: bool) {
        if main {
            self.turn = Some(ChatState::Running);
        }
    }

    fn wait(&mut self, tool: Option<String>, ev: &HookInput) {
        let wait = Wait {
            agent: ev.agent_id.clone(),
            tool,
            input_hash: input_hash(ev),
        };
        if !self.waits.contains(&wait) && self.waits.len() < MAX_WAITS {
            self.waits.push(wait);
        }
    }
}

/// Tells parallel calls of one tool apart without keeping what they were asked to do.
fn input_hash(ev: &HookInput) -> u64 {
    let mut h = DefaultHasher::new();
    ev.tool_input.as_ref().map(ToString::to_string).hash(&mut h);
    h.finish()
}

#[derive(Deserialize)]
struct StatusInput {
    session_id: Option<String>,
    model: Option<ModelInput>,
    rate_limits: Option<RateLimits>,
    cwd: Option<String>,
    // Only for show, so nothing is refused when their shape changes.
    #[serde(default)]
    context_window: Value,
    #[serde(default)]
    cost: Value,
    #[serde(default)]
    effort: Value,
    #[serde(default)]
    fast_mode: Value,
}
#[derive(Deserialize)]
struct ModelInput {
    id: Option<String>,
}
#[derive(Deserialize)]
struct RateLimits {
    five_hour: Option<WindowInput>,
    seven_day: Option<WindowInput>,
}
#[derive(Deserialize)]
struct WindowInput {
    used_percentage: Option<f64>,
    resets_at: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct SeenWindow {
    pub used: f64,
    pub resets_at: Millis,
    /// When these numbers first appeared. An idle chat repeats old ones on every redraw.
    pub at: Millis,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct StatusReport {
    pub config_dir: Option<PathBuf>,
    pub session: Option<String>,
    pub model: Option<String>,
    pub model_at: Millis,
    pub five_hour: Option<SeenWindow>,
    pub seven_day: Option<SeenWindow>,
    #[serde(default)]
    pub cwd: Option<PathBuf>,
    #[serde(default)]
    pub shown: Status,
}

impl StatusReport {
    fn apply(&mut self, input: StatusInput, now: Millis) {
        self.session = input.session_id.or(self.session.take());
        let model = input.model.and_then(|m| m.id);
        if model.is_some() && model != self.model {
            self.model = model;
            self.model_at = now;
        }
        if let Some(r) = input.rate_limits {
            see(&mut self.five_hour, r.five_hour, now);
            see(&mut self.seven_day, r.seven_day, now);
        }
        self.cwd = input.cwd.map(PathBuf::from);
        let count = |v: &Value, key: &str| v.get(key).and_then(Value::as_u64);
        let context = &input.context_window;
        self.shown = Status {
            context_used: context.get("used_percentage").and_then(Value::as_f64),
            context_tokens: count(context, "total_input_tokens"),
            context_size: count(context, "context_window_size"),
            effort: input
                .effort
                .get("level")
                .and_then(Value::as_str)
                .map(str::to_owned),
            fast: input.fast_mode == Value::Bool(true),
            added: count(&input.cost, "total_lines_added").unwrap_or(0),
            removed: count(&input.cost, "total_lines_removed").unwrap_or(0),
            branch: None,
        };
    }
}

fn see(slot: &mut Option<SeenWindow>, input: Option<WindowInput>, now: Millis) {
    let Some(WindowInput {
        used_percentage: Some(used),
        resets_at: Some(resets),
    }) = input
    else {
        return;
    };
    if !(0.0..=100.0).contains(&used) || !(0.0..1e11).contains(&resets) {
        return;
    }
    let resets_at = (resets * 1000.0) as Millis;
    if slot.is_none_or(|s| s.used != used || s.resets_at != resets_at) {
        *slot = Some(SeenWindow {
            used,
            resets_at,
            at: now,
        });
    }
}

/// The report of a running process.
pub(crate) fn status_of(state_dir: &Path, pid: u32) -> Option<Status> {
    // BOOT-PID-START.json
    let mine = format!("-{pid}-");
    let (_, path) = fs::read_dir(state_dir.join(STATUS))
        .ok()?
        .flatten()
        .filter(|e| !e.file_name().as_encoded_bytes().starts_with(b"."))
        .filter(|e| e.file_name().to_string_lossy().contains(&mine))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max()?;
    let report: StatusReport = read(&path)?;
    Some(Status {
        branch: report.cwd.as_deref().and_then(branch),
        ..report.shown
    })
}

/// Reads git's own files: starting git every second would cost far more.
fn branch(folder: &Path) -> Option<String> {
    let git = folder
        .ancestors()
        .map(|d| d.join(".git"))
        .find(|g| g.exists())?;
    let dir = if git.is_dir() {
        git
    } else {
        // A worktree or submodule.
        let text = fs::read_to_string(&git).ok()?;
        git.parent()?.join(text.strip_prefix("gitdir:")?.trim())
    };
    let head = fs::read_to_string(dir.join("HEAD")).ok()?;
    let head = head.trim();
    let name = head.strip_prefix("ref: refs/heads/");
    Some(name.map_or_else(|| head.chars().take(7).collect(), str::to_owned))
}

/// Call from a Claude Code hook with its standard input and `$TMUX_PANE`.
pub fn hook(stdin_json: &[u8], tmux_pane: Option<&str>, state_dir: &Path) {
    let done = parse::<HookInput>(stdin_json).and_then(|ev| {
        update(state_dir, HOOKS, |r: &mut HookReport, config_dir| {
            r.config_dir = config_dir;
            r.pane = tmux_pane.map(str::to_owned).or(r.pane.take());
            r.apply(&ev, now());
        })
    });
    if let Err(e) = done {
        tracing::warn!("hook report not stored: {e}");
    }
}

/// Call from the status-line wrapper with its standard input.
pub fn statusline(stdin_json: &[u8], state_dir: &Path) {
    let done = parse::<StatusInput>(stdin_json).and_then(|input| {
        update(state_dir, STATUS, |r: &mut StatusReport, config_dir| {
            r.config_dir = config_dir;
            r.apply(input, now());
        })
    });
    if let Err(e) = done {
        tracing::warn!("status-line report not stored: {e}");
    }
}

fn parse<T: DeserializeOwned>(raw: &[u8]) -> io::Result<T> {
    // The parser's own message can quote the input.
    serde_json::from_slice(raw)
        .map_err(|e| io::Error::other(format!("unexpected input at column {}", e.column())))
}

fn update<T: Default + Serialize + DeserializeOwned>(
    state_dir: &Path,
    kind: &str,
    change: impl FnOnce(&mut T, Option<PathBuf>),
) -> io::Result<()> {
    let claude = proc::claude_ancestor()
        .ok_or_else(|| io::Error::other("not started by a Claude Code process"))?;
    let dir = state_dir.join(kind);
    private_dir(&dir)?;
    // Hooks of parallel tools run at the same time. Released when dropped.
    let _lock = lock(&dir)?;
    let path = dir.join(format!("{}.json", claude.key()));
    let mut report: T = read(&path).unwrap_or_default();
    let config_dir = claude
        .config_dir
        .or_else(|| claude.home.map(|h| h.join(".claude")));
    change(&mut report, config_dir);
    let tmp = dir.join(format!(".{}.tmp", std::process::id()));
    let mut f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(&serde_json::to_vec(&report)?)?;
    fs::rename(&tmp, &path)
}

pub(crate) fn private_dir(dir: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

/// Waits briefly. Going on without the lock may lose one update, but blocking would hold up Claude.
fn lock(dir: &Path) -> io::Result<File> {
    let f = File::open(dir)?;
    for _ in 0..40 {
        if f.try_lock().is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(f)
}

pub(crate) fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

pub(crate) fn now() -> Millis {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as Millis)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use ChatState::{Idle, Running, Unknown, Waiting};
    use serde_json::json;

    #[derive(Default)]
    struct Play {
        report: HookReport,
        clock: Millis,
    }
    impl Play {
        fn on(&mut self, event: &str, extra: serde_json::Value) -> ChatState {
            let mut v = json!({"session_id": "a", "hook_event_name": event});
            v.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            self.clock += 1;
            self.report
                .apply(&parse(v.to_string().as_bytes()).unwrap(), self.clock);
            self.report.state()
        }
    }

    #[test]
    fn what_the_status_line_is_told() {
        let mut r = StatusReport::default();
        let input = json!({"session_id": "a", "cwd": "/w", "effort": {"level": "high"}, "fast_mode": false,
            "cost": {"total_lines_added": 7, "total_lines_removed": 2, "total_cost_usd": 0.1},
            "context_window": {"used_percentage": 14, "total_input_tokens": 54984, "context_window_size": 1_000_000}});
        r.apply(parse(input.to_string().as_bytes()).unwrap(), 1);
        assert_eq!(r.shown.context_used, Some(14.0));
        assert_eq!(r.shown.effort.as_deref(), Some("high"));
        assert_eq!((r.shown.added, r.shown.removed), (7, 2));
        // Nothing yet, or another shape.
        let input = json!({"context_window": {"used_percentage": null}, "effort": 3});
        r.apply(parse(input.to_string().as_bytes()).unwrap(), 2);
        assert_eq!(r.shown, Status::default());
    }

    #[test]
    fn the_branch_of_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, tree) = (dir.path().join("repo"), dir.path().join("tree"));
        fs::create_dir_all(repo.join(".git/worktrees/t")).unwrap();
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::create_dir_all(&tree).unwrap();
        fs::write(repo.join(".git/HEAD"), "ref: refs/heads/fix/cart\n").unwrap();
        fs::write(repo.join(".git/worktrees/t/HEAD"), "0123456789abcdef\n").unwrap();
        fs::write(tree.join(".git"), "gitdir: ../repo/.git/worktrees/t\n").unwrap();
        assert_eq!(branch(&repo.join("src")).as_deref(), Some("fix/cart"));
        assert_eq!(branch(&tree).as_deref(), Some("0123456"));
    }

    #[test]
    fn a_plain_turn() {
        let mut p = Play::default();
        assert_eq!(p.report.state(), Unknown);
        assert_eq!(p.on("SessionStart", json!({"source": "startup"})), Idle);
        assert_eq!(p.on("UserPromptSubmit", json!({"prompt": "x"})), Running);
        assert_eq!(p.on("PreToolUse", json!({"tool_name": "Bash"})), Running);
        assert_eq!(p.report.since, 2);
        assert_eq!(p.on("Stop", json!({})), Idle);
        assert_eq!(p.report.since, 4);
    }

    #[test]
    fn esc_and_api_errors_end_the_turn() {
        for end in ["Interrupt", "StopFailure"] {
            let mut p = Play::default();
            p.on("UserPromptSubmit", json!({}));
            p.on("PermissionRequest", json!({"tool_name": "Bash"}));
            assert_eq!(p.on(end, json!({})), Idle, "{end}");
        }
    }

    #[test]
    fn a_parallel_call_does_not_answer_the_question() {
        let mut p = Play::default();
        let (a, b) = (
            json!({"tool_name": "Bash", "tool_input": {"command": "a"}}),
            json!({"tool_name": "Bash", "tool_input": {"command": "b"}}),
        );
        p.on("PreToolUse", a.clone());
        p.on("PreToolUse", b.clone());
        assert_eq!(p.on("PermissionRequest", b.clone()), Waiting);
        assert_eq!(p.on("PostToolUse", a), Waiting);
        assert_eq!(p.on("PostToolUse", b), Running);
    }

    #[test]
    fn a_question_ends_when_answered() {
        let mut p = Play::default();
        let ask = json!({"tool_name": "AskUserQuestion", "tool_input": {"q": 1}});
        assert_eq!(p.on("PreToolUse", ask.clone()), Waiting);
        assert_eq!(p.on("PermissionRequest", ask), Waiting);
        let done = json!({"tool_name": "AskUserQuestion", "tool_input": {"q": 1, "answers": 2}});
        assert_eq!(p.on("PostToolUse", done), Running);
    }

    #[test]
    fn subagents_only_add_and_remove_their_own_questions() {
        let mut p = Play::default();
        p.on("UserPromptSubmit", json!({}));
        assert_eq!(p.on("Stop", json!({})), Idle);
        let sub = json!({"agent_id": "s1", "tool_name": "Edit", "tool_input": {"f": 1}});
        assert_eq!(p.on("PreToolUse", sub.clone()), Idle);
        assert_eq!(p.on("PermissionRequest", sub.clone()), Waiting);
        assert_eq!(p.on("SubagentStop", json!({"agent_id": "s2"})), Waiting);
        assert_eq!(p.on("PostToolUse", sub.clone()), Idle);
        p.on("PermissionRequest", sub);
        assert_eq!(p.on("SubagentStop", json!({"agent_id": "s1"})), Idle);
        assert_eq!(p.on("Stop", json!({"agent_id": "s1"})), Idle);
    }

    #[test]
    fn questions_outlast_events_of_others() {
        let mut p = Play::default();
        p.on(
            "PermissionRequest",
            json!({"agent_id": "s1", "tool_name": "Edit"}),
        );
        assert_eq!(p.on("UserPromptSubmit", json!({})), Waiting);
        assert_eq!(p.on("SubagentStop", json!({"agent_id": "s1"})), Running);

        let form = json!({"notification_type": "elicitation_dialog"});
        assert_eq!(p.on("Notification", form), Waiting);
        let other = json!({"agent_id": "s2", "tool_name": "Bash"});
        assert_eq!(p.on("PostToolUse", other), Waiting);
        assert_eq!(p.on("PostToolUse", json!({"tool_name": "Bash"})), Running);
    }

    #[test]
    fn compaction_keeps_the_turn() {
        let mut p = Play::default();
        p.on("UserPromptSubmit", json!({}));
        assert_eq!(p.on("SessionStart", json!({"source": "compact"})), Running);
    }

    #[test]
    fn notifications() {
        let mut p = Play::default();
        p.on("UserPromptSubmit", json!({}));
        let note = |t: &str| json!({"notification_type": t});
        assert_eq!(p.on("Notification", note("agent_completed")), Running);
        assert_eq!(p.on("Notification", note("permission_prompt")), Waiting);
        assert_eq!(p.on("PostToolUse", json!({"tool_name": "Bash"})), Running);
        assert_eq!(p.on("Notification", note("idle_prompt")), Idle);
    }

    #[test]
    fn the_id_follows_clear_in_either_order() {
        for end_first in [true, false] {
            let mut p = Play::default();
            p.on("UserPromptSubmit", json!({}));
            let start = json!({"session_id": "b", "source": "clear"});
            if end_first {
                p.on("SessionEnd", json!({"reason": "clear"}));
                p.on("PostToolUse", json!({"agent_id": "late"}));
                assert_eq!(p.report.session, None);
                p.on("SessionStart", start);
            } else {
                p.on("SessionStart", start);
                p.on("SessionEnd", json!({"reason": "clear"}));
            }
            assert_eq!(
                p.on("PreToolUse", json!({})),
                Idle,
                "late event of the old chat"
            );
            assert_eq!(p.report.session.as_deref(), Some("b"));
        }
    }

    #[test]
    fn repeated_limits_keep_their_first_time() {
        let mut r = StatusReport::default();
        let line = |used: f64| {
            parse::<StatusInput>(
                json!({"rate_limits": {"five_hour": {"used_percentage": used, "resets_at": 1000}}})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap()
        };
        r.apply(line(10.0), 1);
        r.apply(line(10.0), 5);
        assert_eq!(r.five_hour.unwrap().at, 1);
        r.apply(parse(b"{}").unwrap(), 6);
        assert_eq!(r.five_hour.unwrap().used, 10.0);
        r.apply(line(11.0), 7);
        assert_eq!(r.five_hour.unwrap().at, 7);
        assert_eq!(r.five_hour.unwrap().resets_at, 1_000_000);
        r.apply(line(-1.0), 8);
        assert_eq!(r.five_hour.unwrap().used, 11.0);
    }
}
