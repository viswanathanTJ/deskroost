//! Shell commands that Claude Code runs in the background.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io;
use std::path::Path;

use deskroost_proto::Millis;
use deskroost_proto::talk::Task;
use serde::Deserialize;
use serde_json::Value;

use crate::proc;
use crate::talk::{BACK, Backwards, blocks, millis, text_at, whole};

/// More than this many are never of use at once.
const MOST: usize = 500;
/// The clock of `/proc` and the one of the chat may differ a little.
const SLACK: Millis = 5_000;
const LONGEST: usize = 200;

/// What the chat says about the commands that were seen so far.
#[derive(Default)]
pub struct Seen(HashMap<String, Found>);

enum Found {
    Task(Task),
    /// Nothing up to here. Most commands are waited for and never get into the background.
    NotUpTo(u64),
}

impl Seen {
    /// Those that run now, the oldest first.
    pub fn tasks(&mut self, claude: u32, chat: &Path) -> Vec<Task> {
        let running = running(claude);
        if self.0.len() > MOST {
            self.0.retain(|id, _| running.iter().any(|(r, _)| r == id));
        }
        let mut out: Vec<Task> = running
            .into_iter()
            .filter_map(|(id, pid)| self.task(id, pid, chat))
            .collect();
        out.sort_by(|a, b| (a.since, &a.id).cmp(&(b.since, &b.id)));
        out
    }

    fn task(&mut self, id: String, pid: u32, chat: &Path) -> Option<Task> {
        let from = match self.0.get(&id) {
            Some(Found::Task(t)) => return Some(t.clone()),
            Some(Found::NotUpTo(at)) => *at,
            None => 0,
        };
        let since = if from == 0 { started(pid) } else { None };
        let (end, task) = find(chat, &id, from, since.unwrap_or(0) - SLACK).ok()?;
        let found = task.clone().map_or(Found::NotUpTo(end), Found::Task);
        self.0.insert(id, found);
        task
    }
}

/// Every command writes to a file with its own name: `…/tasks/ID.output`.
fn running(claude: u32) -> Vec<(String, u32)> {
    let threads = fs::read_dir(format!("/proc/{claude}/task"));
    let children = threads.into_iter().flatten().flatten().filter_map(|t| {
        let all = fs::read_to_string(t.path().join("children")).ok()?;
        Some(all.split_whitespace().flat_map(str::parse).collect())
    });
    let children: Vec<Vec<u32>> = children.collect();
    let id = |pid: u32| {
        let out = fs::read_link(format!("/proc/{pid}/fd/1")).ok()?;
        let own = out.extension()? == "output" && out.parent()?.ends_with("tasks");
        own.then(|| Some((out.file_stem()?.to_str()?.to_owned(), pid)))?
    };
    children.into_iter().flatten().filter_map(id).collect()
}

pub fn started(pid: u32) -> Option<Millis> {
    let stat = fs::read_to_string("/proc/stat").ok()?;
    let boot = stat.lines().find_map(|l| l.strip_prefix("btime "))?;
    // Linux tells programs the time in hundredths, whatever it uses itself.
    Some(boot.trim().parse::<Millis>().ok()? * 1000 + proc::stat(pid)?.start as Millis * 10)
}

#[derive(Deserialize)]
struct Stamp {
    timestamp: Option<String>,
    uuid: Option<String>,
}

/// Looks from the end back to `from`, or to what is older than `since`. Also tells where the end was.
fn find(chat: &Path, id: &str, from: u64, since: Millis) -> io::Result<(u64, Option<Task>)> {
    let mut file = File::open(chat)?;
    let end = whole(&mut file)?;
    let mut lines = Backwards::new(file, end);
    let needle = format!("\"backgroundTaskId\":\"{id}\"");
    while let Some((at, raw)) = lines.next()? {
        if at < from || end - at > BACK {
            break;
        }
        let Ok(text) = std::str::from_utf8(&raw) else {
            continue;
        };
        if text.contains(&needle) {
            let v: Value = serde_json::from_str(text).unwrap_or_default();
            let call = v.pointer("/message/content").and_then(|c| {
                let result = blocks(c, "tool_result").next()?;
                text_at(result, "tool_use_id").map(str::to_owned)
            });
            if let Some(call) = call {
                let (name, command) =
                    named(chat, at, &call)?.unwrap_or_else(|| ("A command".into(), String::new()));
                let since = text_at(&v, "timestamp").and_then(millis).unwrap_or(0);
                let id = id.to_owned();
                return Ok((
                    end,
                    Some(Task {
                        id,
                        name,
                        command,
                        since,
                    }),
                ));
            }
        }
        let old = serde_json::from_str::<Stamp>(text).is_ok_and(|s| {
            let at = s.timestamp.as_deref().and_then(millis);
            s.uuid.is_some() && at.is_some_and(|at| at < since)
        });
        if old {
            break;
        }
    }
    Ok((end, None))
}

/// What Claude said the call is for, or the command itself. Then the command.
fn named(chat: &Path, before: u64, call: &str) -> io::Result<Option<(String, String)>> {
    let mut lines = Backwards::new(File::open(chat)?, before);
    while let Some((at, raw)) = lines.next()? {
        if before - at > BACK {
            break;
        }
        let text = String::from_utf8_lossy(&raw);
        if !text.contains(call) {
            continue;
        }
        let v: Value = serde_json::from_str(&text).unwrap_or_default();
        let Some(content) = v.pointer("/message/content") else {
            continue;
        };
        let used = blocks(content, "tool_use").find(|b| text_at(b, "id") == Some(call));
        let Some(input) = used.and_then(|b| b.get("input")) else {
            continue;
        };
        let words = ["description", "command"]
            .iter()
            .filter_map(|k| text_at(input, k))
            .find_map(|t| t.lines().map(str::trim).find(|l| !l.is_empty()));
        let command = text_at(input, "command").unwrap_or_default();
        let command: Vec<&str> = command.split_whitespace().collect();
        let command = command.join(" ");
        let mut short: String = command.chars().take(LONGEST).collect();
        if short.len() < command.len() {
            short.push('…');
        }
        return Ok(words.map(|w| (w.chars().take(LONGEST).collect(), short)));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::io::Write;

    use super::*;

    #[test]
    fn a_background_command_has_the_name_of_its_call() {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        let mut put = |s: &str| writeln!(f, "{s}").unwrap();
        put(
            r#"{"type":"assistant","uuid":"a","timestamp":"2026-12-24T08:00:00Z","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"\n npm test\nls","description":"Run the tests"}},{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"\n npm test\nls"}}]}}"#,
        );
        for (call, id) in [("t1", "b1"), ("t2", "b2")] {
            put(&format!(
                r#"{{"type":"user","uuid":"{id}","timestamp":"2026-12-24T08:00:01Z","message":{{"content":[{{"type":"tool_result","tool_use_id":"{call}","content":"x"}}]}},"toolUseResult":{{"backgroundTaskId":"{id}"}}}}"#
            ));
        }
        // Only talks about one.
        put(
            r#"{"type":"user","uuid":"c","timestamp":"2026-12-24T09:00:00Z","message":{"content":"\"backgroundTaskId\":\"b3\""}}"#,
        );
        let name = |id: &str, from, since| {
            let (_, task) = find(f.path(), id, from, since).unwrap();
            task.map(|t| t.name)
        };
        assert_eq!(name("b1", 0, 0).as_deref(), Some("Run the tests"));
        assert_eq!(name("b2", 0, 0).as_deref(), Some("npm test"));
        assert_eq!(name("b3", 0, 0), None);
        let command = find(f.path(), "b1", 0, 0).unwrap().1.unwrap().command;
        assert_eq!(command, "npm test ls");
        let end = find(f.path(), "b3", 0, 0).unwrap().0;
        assert_eq!(name("b1", end, 0), None, "not read a second time");
        let later = millis("2026-12-24T08:30:00Z").unwrap();
        assert_eq!(name("b1", 0, later), None, "older than the command");
    }
}
