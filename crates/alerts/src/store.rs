//! The database file: settings, tokens, the state of the rules, messages to send and the history.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use deskroost_proto::Millis;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};

use crate::model::{Channel, DAY, Kind};
use crate::text::Message;

const SCHEMA: i64 = 1;
const KEEP_EVENTS: i64 = 1000;
const KEEP_FOR: Millis = 90 * DAY;
/// Messages that wait for one channel.
const MAX_WAITING: i64 = 200;

pub(crate) struct Store(Connection);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    Waiting,
    /// Until quiet hours end.
    Held,
    Muted,
    /// The other hub sends it.
    Other,
}
impl Delivery {
    fn id(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Held => "held",
            Self::Muted => "muted",
            Self::Other => "other",
        }
    }
}

pub(crate) struct Waiting {
    pub id: i64,
    pub message: Message,
    pub tries: u32,
    pub next_at: Millis,
    pub created: Millis,
}

pub(crate) struct Held {
    pub event: i64,
    pub message: Message,
    pub ended_at: Option<Millis>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Event {
    pub id: i64,
    pub at: Millis,
    pub rule: Option<String>,
    pub pc: Option<String>,
    pub title: String,
    pub text: String,
    /// `active`, `ended` or `info`.
    pub state: String,
    pub ended_at: Option<Millis>,
    pub how: Option<String>,
    pub reminders: i64,
    pub sent: Vec<Sent>,
}
#[derive(Debug, Serialize)]
pub(crate) struct Sent {
    pub channel: String,
    /// `waiting`, `held`, `muted`, `sent`, `summary` or `dropped`.
    pub state: String,
    pub note: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct InboxItem {
    pub id: i64,
    pub title: String,
    pub lines: Vec<String>,
    /// What it is about, as in a push message: a click on the notification opens it.
    pub rule: Option<String>,
    pub pc: Option<String>,
    pub pane: Option<String>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("cannot create {}", dir.display()))?;
        }
        // Before the first token: SQLite gives its side files the same mode.
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("cannot open {}", path.display()))?;
        if file.metadata()?.permissions().mode() & 0o077 != 0 {
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        // A removed token must not stay readable in free pages.
        db.pragma_update(None, "secure_delete", "ON")?;
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        ensure!(
            version == 0 || version == SCHEMA,
            "{} was written by another version of the program",
            path.display()
        );
        db.execute_batch(&format!(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS kept(name TEXT PRIMARY KEY, data TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS event(
                id INTEGER PRIMARY KEY AUTOINCREMENT, at INTEGER NOT NULL, rule TEXT, pc TEXT,
                title TEXT NOT NULL, text TEXT NOT NULL, state TEXT NOT NULL,
                ended_at INTEGER, how TEXT, reminders INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE IF NOT EXISTS delivery(
                id INTEGER PRIMARY KEY AUTOINCREMENT, event INTEGER, channel TEXT NOT NULL,
                message TEXT NOT NULL, state TEXT NOT NULL, tries INTEGER NOT NULL DEFAULT 0,
                next_at INTEGER NOT NULL, created INTEGER NOT NULL, note TEXT);
             CREATE INDEX IF NOT EXISTS delivery_state ON delivery(channel, state, id);
             CREATE INDEX IF NOT EXISTS delivery_event ON delivery(event);
             PRAGMA user_version = {SCHEMA};
             COMMIT;"
        ))?;
        Ok(Self(db))
    }

    /// All or nothing.
    pub fn all<T>(&mut self, work: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        self.0.execute_batch("BEGIN IMMEDIATE")?;
        match work(self) {
            Ok(v) => {
                self.0.execute_batch("COMMIT")?;
                Ok(v)
            }
            Err(e) => {
                let _ = self.0.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    pub fn text(&self, name: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row("SELECT data FROM kept WHERE name = ?1", [name], |r| {
                r.get(0)
            })
            .optional()?)
    }
    pub fn put_text(&self, name: &str, data: &str) -> Result<()> {
        self.0.execute(
            "INSERT INTO kept VALUES (?1, ?2) ON CONFLICT(name) DO UPDATE SET data = excluded.data",
            [name, data],
        )?;
        Ok(())
    }
    pub fn get<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        self.text(name)?
            // The error could quote a token, so only the place is told.
            .map(|t| {
                serde_json::from_str(&t).map_err(|_| anyhow::anyhow!("cannot read saved {name}"))
            })
            .transpose()
    }
    pub fn put(&self, name: &str, value: &impl Serialize) -> Result<()> {
        self.put_text(name, &serde_json::to_string(value)?)
    }

    pub fn channels(&self) -> Result<BTreeMap<Kind, Channel>> {
        let mut found = BTreeMap::new();
        for kind in Kind::ALL {
            if let Some(c) = self.get::<Channel>(&format!("channel {}", kind.id()))? {
                found.insert(kind, c);
            }
        }
        Ok(found)
    }
    pub fn put_channel(&self, channel: &Channel) -> Result<()> {
        self.put(&format!("channel {}", channel.setup.kind().id()), channel)
    }
    pub fn remove_channel(&self, kind: Kind) -> Result<()> {
        let name = format!("channel {}", kind.id());
        self.0.execute("DELETE FROM kept WHERE name = ?1", [name])?;
        self.0.execute(
            "UPDATE delivery SET state = 'dropped', note = 'The channel was removed.'
             WHERE channel = ?1 AND state IN ('waiting', 'held')",
            [kind.id()],
        )?;
        Ok(())
    }
    /// Moves the log into the main file, so that an old token is really gone.
    pub fn settle(&self) -> Result<()> {
        self.0
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    }

    // -------------------------------------------------------- history

    pub fn add_event(&self, m: &Message, state: &str) -> Result<i64> {
        self.0.execute(
            "INSERT INTO event(at, rule, pc, title, text, state) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![m.at, m.rule, m.pc, m.title, m.lines.join("\n"), state],
        )?;
        Ok(self.0.last_insert_rowid())
    }
    pub fn remind_event(&self, id: i64, text: &str) -> Result<()> {
        self.0.execute(
            "UPDATE event SET reminders = reminders + 1, text = ?2 WHERE id = ?1",
            params![id, text],
        )?;
        Ok(())
    }
    pub fn end_event(&self, id: i64, at: Millis, how: &str) -> Result<()> {
        self.0.execute(
            "UPDATE event SET state = 'ended', ended_at = ?2, how = ?3 WHERE id = ?1",
            params![id, at, how],
        )?;
        Ok(())
    }
    pub fn active(&self) -> Result<i64> {
        Ok(self.0.query_row(
            "SELECT count(*) FROM event WHERE state = 'active'",
            [],
            |r| r.get(0),
        )?)
    }
    /// Newest first, older than `before`.
    pub fn events(&self, before: i64, count: i64) -> Result<Vec<Event>> {
        let mut query = self.0.prepare_cached(
            "SELECT id, at, rule, pc, title, text, state, ended_at, how, reminders
             FROM event WHERE id < ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let mut events = query
            .query_map([before, count], |r| {
                Ok(Event {
                    id: r.get(0)?,
                    at: r.get(1)?,
                    rule: r.get(2)?,
                    pc: r.get(3)?,
                    title: r.get(4)?,
                    text: r.get(5)?,
                    state: r.get(6)?,
                    ended_at: r.get(7)?,
                    how: r.get(8)?,
                    reminders: r.get(9)?,
                    sent: Vec::new(),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // The last message counts, but one that was dropped must stay visible.
        let mut query = self.0.prepare_cached(
            "SELECT channel, state, note FROM delivery WHERE event = ?1
             ORDER BY channel, state = 'dropped' DESC, id DESC",
        )?;
        for e in &mut events {
            let rows = query.query_map([e.id], |r| {
                Ok(Sent {
                    channel: r.get(0)?,
                    state: r.get(1)?,
                    note: r.get(2)?,
                })
            })?;
            for row in rows {
                let row = row?;
                if e.sent.last().is_none_or(|s| s.channel != row.channel) {
                    e.sent.push(row);
                }
            }
        }
        Ok(events)
    }
    pub fn prune(&self, now: Millis) -> Result<()> {
        self.0.execute(
            "DELETE FROM event WHERE state != 'active' AND
             (at < ?1 OR id <= (SELECT max(id) FROM event) - ?2)",
            [now - KEEP_FOR, KEEP_EVENTS],
        )?;
        self.0.execute(
            "DELETE FROM delivery WHERE state NOT IN ('waiting', 'held') AND
             CASE WHEN event IS NULL THEN created < ?1
                  ELSE event NOT IN (SELECT id FROM event) END",
            [now - DAY],
        )?;
        Ok(())
    }

    // -------------------------------------------------------- messages

    pub fn add_delivery(
        &self,
        event: Option<i64>,
        channel: Kind,
        m: &Message,
        state: Delivery,
    ) -> Result<()> {
        self.0.execute(
            "INSERT INTO delivery(event, channel, message, state, next_at, created)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![
                event,
                channel.id(),
                serde_json::to_string(m)?,
                state.id(),
                m.at
            ],
        )?;
        self.0.execute(
            "UPDATE delivery SET state = 'dropped', note = 'Too many messages were waiting.'
             WHERE channel = ?1 AND state = ?2 AND id <= (
                SELECT id FROM delivery WHERE channel = ?1 AND state = ?2
                ORDER BY id DESC LIMIT 1 OFFSET ?3)",
            params![channel.id(), state.id(), MAX_WAITING],
        )?;
        Ok(())
    }
    /// The other hub is gone. What it may have missed is sent from here.
    pub fn take_over(&self, since: Millis, now: Millis) -> Result<()> {
        self.0.execute(
            "UPDATE delivery SET state = 'waiting', next_at = ?2
             WHERE state = 'other' AND created >= ?1",
            [since, now],
        )?;
        Ok(())
    }
    /// The oldest. The others wait behind it, so that messages stay in order.
    pub fn next_waiting(&self, channel: Kind) -> Result<Option<Waiting>> {
        let row = self
            .0
            .query_row(
                "SELECT id, message, tries, next_at, created FROM delivery
                 WHERE channel = ?1 AND state = 'waiting' ORDER BY id LIMIT 1",
                [channel.id()],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get::<_, String>(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                    ))
                },
            )
            .optional()?;
        row.map(|(id, message, tries, next_at, created)| {
            Ok(Waiting {
                id,
                message: serde_json::from_str(&message)?,
                tries,
                next_at,
                created,
            })
        })
        .transpose()
    }
    pub fn retry(&self, id: i64, tries: u32, next_at: Millis, note: &str) -> Result<()> {
        self.0.execute(
            "UPDATE delivery SET tries = ?2, next_at = ?3, note = ?4 WHERE id = ?1",
            params![id, tries, next_at, note],
        )?;
        Ok(())
    }
    /// `state` is `sent`, `muted` or `dropped`.
    pub fn finish(&self, id: i64, state: &str, note: Option<&str>) -> Result<()> {
        self.0.execute(
            "UPDATE delivery SET state = ?2, note = ?3 WHERE id = ?1",
            params![id, state, note],
        )?;
        Ok(())
    }
    /// After a new setup nothing needs to wait for the next try.
    pub fn hurry(&self, channel: Kind, now: Millis) -> Result<()> {
        self.0.execute(
            "UPDATE delivery SET next_at = ?2, tries = 0 WHERE channel = ?1 AND state = 'waiting'",
            params![channel.id(), now],
        )?;
        Ok(())
    }
    pub fn held(&self, channel: Kind) -> Result<Vec<Held>> {
        let mut query = self.0.prepare_cached(
            "SELECT d.event, d.message, e.ended_at FROM delivery d JOIN event e ON e.id = d.event
             WHERE d.channel = ?1 AND d.state = 'held' ORDER BY d.id",
        )?;
        let rows = query.query_map([channel.id()], |r| {
            Ok((r.get(0)?, r.get::<_, String>(1)?, r.get(2)?))
        })?;
        rows.map(|row| {
            let (event, message, ended_at) = row?;
            Ok(Held {
                event,
                message: serde_json::from_str(&message)?,
                ended_at,
            })
        })
        .collect()
    }
    pub fn release_held(&self, channel: Kind) -> Result<()> {
        self.0.execute(
            "UPDATE delivery SET state = 'summary' WHERE channel = ?1 AND state = 'held'",
            [channel.id()],
        )?;
        Ok(())
    }

    // -------------------------------------------------------- browser

    pub fn last_delivery(&self) -> Result<i64> {
        Ok(self.0.query_row(
            "SELECT coalesce(max(seq), 0) FROM sqlite_sequence WHERE name = 'delivery'",
            [],
            |r| r.get(0),
        )?)
    }
    /// Messages for a browser that has seen everything up to `after`.
    pub fn inbox(&self, after: i64, since: Millis) -> Result<Vec<InboxItem>> {
        let mut query = self.0.prepare_cached(
            "SELECT id, message FROM delivery WHERE channel = 'browser' AND id > ?1
             AND created >= ?2 AND state IN ('waiting', 'sent') ORDER BY id LIMIT 20",
        )?;
        let rows = query.query_map([after, since], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?;
        let items = rows
            .map(|row| {
                let (id, message) = row?;
                let m: Message = serde_json::from_str(&message)?;
                Ok(InboxItem {
                    id,
                    title: m.title,
                    lines: m.lines,
                    rule: m.rule,
                    pc: m.pc,
                    pane: m.pane,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        for item in &items {
            self.arrived(item.id)?;
        }
        Ok(items)
    }
    /// The next message for a browser with push that has got everything up to `after`.
    pub fn next_push(&self, after: i64, since: Millis) -> Result<Option<(i64, Message)>> {
        let row = self
            .0
            .query_row(
                "SELECT id, message FROM delivery WHERE channel = 'browser' AND id > ?1
                 AND created >= ?2 AND state IN ('waiting', 'sent') ORDER BY id LIMIT 1",
                [after, since],
                |r| Ok((r.get(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        row.map(|(id, m)| Ok((id, serde_json::from_str(&m)?)))
            .transpose()
    }
    pub fn arrived(&self, id: i64) -> Result<()> {
        self.0.execute(
            "UPDATE delivery SET state = 'sent' WHERE id = ?1 AND state = 'waiting'",
            [id],
        )?;
        Ok(())
    }
    pub fn expire_browser(&self, before: Millis) -> Result<()> {
        self.0.execute(
            "UPDATE delivery SET state = 'dropped', note = 'DeskRoost was not open in a browser with notifications.'
             WHERE channel = 'browser' AND state = 'waiting' AND created < ?1",
            [before],
        )?;
        Ok(())
    }
}
