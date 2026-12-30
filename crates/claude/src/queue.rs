//! Messages that wait until Claude has time for them. Claude Code writes down whatever happens to them.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use deskroost_proto::Millis;
use serde::Deserialize;

use crate::talk::{millis, waiting_text, whole};

/// How far back it is read at first. What waits is among the newest entries.
const FIRST: u64 = 16 << 20;
/// The clock of `/proc` and the one of the chat may differ a little.
const SLACK: Millis = 5_000;
const KIND: &[u8] = br#""type":"queue-operation""#;

/// What the file of a chat says about it so far.
#[derive(Default)]
pub struct Queue {
    read: u64,
    all: Vec<Entry>,
    taken: Vec<String>,
}

struct Entry {
    content: String,
    /// What the user wrote. `None` for news of a background task and the like.
    text: Option<String>,
}

#[derive(Deserialize)]
struct Operation {
    operation: String,
    #[serde(default)]
    content: String,
    timestamp: Option<String>,
}

impl Queue {
    /// Reads on. A Claude Code that ended took its queue with it, so only what is newer than `since` counts.
    pub fn read(&mut self, chat: &Path, since: Millis) -> io::Result<()> {
        let mut file = File::open(chat)?;
        let end = whole(&mut file)?;
        if end < self.read {
            *self = Self::default();
        }
        if end == self.read {
            return Ok(());
        }
        let from = self.read.max(end.saturating_sub(FIRST));
        file.seek(SeekFrom::Start(from))?;
        let mut lines = BufReader::new(file.take(end - from));
        let mut line = Vec::new();
        // The first one may have lost its start, and then it is no JSON.
        while lines.read_until(b'\n', &mut line)? > 0 {
            // Reading every line as JSON would take much longer.
            if line.windows(KIND.len()).take(64).any(|w| w == KIND)
                && let Ok(op) = serde_json::from_slice::<Operation>(&line)
                && op.timestamp.as_deref().and_then(millis) >= Some(since - SLACK)
            {
                self.follow(op);
            }
            line.clear();
        }
        self.read = end;
        Ok(())
    }

    fn follow(&mut self, op: Operation) {
        let same = |e: &Entry| e.content == op.content;
        match op.operation.as_str() {
            "enqueue" => self.all.push(Entry {
                text: waiting_text(&op.content),
                content: op.content,
            }),
            // It does not say which one. What the user wrote goes before all else.
            "dequeue" => {
                let first = self.all.iter().position(|e| e.text.is_some()).unwrap_or(0);
                if !self.all.is_empty() {
                    self.all.remove(first);
                }
            }
            "remove" | "popAll" => {
                let back = op.operation == "popAll";
                if let Some(at) = self.all.iter().position(same) {
                    self.all.remove(at);
                }
                self.taken
                    .extend(waiting_text(&op.content).filter(|_| back));
            }
            _ => {}
        }
    }

    /// What the user wrote and Claude has not read, the oldest first.
    pub fn waits(&self) -> Vec<String> {
        self.all.iter().filter_map(|e| e.text.clone()).collect()
    }

    /// All that went back into the input line so far.
    pub fn taken(&self) -> &[String] {
        &self.taken
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::io::Write;

    use super::*;

    fn put(f: &mut impl Write, second: u32, operation: &str, content: Option<&str>) {
        let mut v = serde_json::json!({"type": "queue-operation", "operation": operation, "timestamp": format!("2026-12-30T12:00:{second:02}.000Z"), "sessionId": "s"});
        if let Some(c) = content {
            v["content"] = c.into();
        }
        // As Claude Code writes it, with the kind first.
        let rest = v.as_object_mut().unwrap();
        rest.remove("type");
        let rest = serde_json::to_string(rest).unwrap();
        writeln!(f, r#"{{"type":"queue-operation",{}"#, &rest[1..]).unwrap();
    }

    #[test]
    fn what_waits_and_what_was_taken_back() {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        let path = f.path().to_owned();
        let mut q = Queue::default();
        put(&mut f, 1, "enqueue", Some("from before"));
        put(
            &mut f,
            20,
            "enqueue",
            Some("<task-notification>\n<summary>x</summary></task-notification>"),
        );
        put(&mut f, 21, "enqueue", Some("one"));
        put(
            &mut f,
            22,
            "enqueue",
            Some("<pasted_content id=\"1a\">\ntwo\nlines\n</pasted_content id=\"1a\">"),
        );
        put(
            &mut f,
            22,
            "enqueue",
            Some("<agent-message from=\"x\">hi</agent-message>"),
        );
        writeln!(
            f,
            r#"{{"type":"user","message":{{"content":"\"type\":\"queue-operation\""}}}}"#
        )
        .unwrap();
        let since = millis("2026-12-30T12:00:15.000Z").unwrap();
        q.read(&path, since).unwrap();
        assert_eq!(q.waits(), ["one", "two\nlines"]);

        // The news waits longer than what the user wrote.
        put(&mut f, 30, "dequeue", None);
        q.read(&path, since).unwrap();
        assert_eq!(q.waits(), ["two\nlines"]);
        assert!(q.taken().is_empty());

        put(&mut f, 31, "enqueue", Some("three"));
        put(&mut f, 32, "remove", Some("three"));
        put(
            &mut f,
            33,
            "popAll",
            Some("<pasted_content id=\"1a\">\ntwo\nlines\n</pasted_content id=\"1a\">"),
        );
        q.read(&path, since).unwrap();
        assert!(q.waits().is_empty());
        assert_eq!(q.taken(), ["two\nlines"]);

        // A line that is only half there is read later.
        write!(f, r#"{{"type":"queue-operation","operation":"enqueue","#).unwrap();
        q.read(&path, since).unwrap();
        writeln!(
            f,
            r#""timestamp":"2026-12-30T12:00:40.000Z","content":"four"}}"#
        )
        .unwrap();
        q.read(&path, since).unwrap();
        assert_eq!(q.waits(), ["four"]);
    }
}
