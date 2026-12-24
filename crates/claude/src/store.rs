//! Our own SQLite file: known profiles, replies, read positions and limits.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use deskroost_proto::{ChatId, LimitWindow, Limits, Millis, ProfileId, Tokens, UsageRow};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::report::{SeenWindow, StatusReport};

/// One row per reply rather than running totals, so reading a file twice changes nothing.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS profile (
    id INTEGER PRIMARY KEY, path BLOB NOT NULL UNIQUE, name TEXT NOT NULL UNIQUE);
CREATE TABLE IF NOT EXISTS file (
    path BLOB PRIMARY KEY, inode INTEGER NOT NULL, size INTEGER NOT NULL, mtime INTEGER NOT NULL,
    offset INTEGER NOT NULL, tail_hash INTEGER NOT NULL, project TEXT) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS source (
    id INTEGER PRIMARY KEY, profile INTEGER NOT NULL, model TEXT NOT NULL, project TEXT NOT NULL,
    chat TEXT NOT NULL, UNIQUE (profile, model, project, chat));
CREATE TABLE IF NOT EXISTS reply (
    id TEXT PRIMARY KEY, at INTEGER NOT NULL, hour INTEGER NOT NULL, source INTEGER NOT NULL,
    input INTEGER NOT NULL, output INTEGER NOT NULL, cache_read INTEGER NOT NULL,
    cache_write INTEGER NOT NULL) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS reply_hour ON reply (hour);
CREATE TABLE IF NOT EXISTS limits (
    profile INTEGER NOT NULL, window TEXT NOT NULL, used REAL NOT NULL, resets_at INTEGER NOT NULL,
    at INTEGER NOT NULL, PRIMARY KEY (profile, window)) WITHOUT ROWID;
";

pub const HOUR: Millis = 3_600_000;

pub fn open(path: &Path) -> Result<Connection> {
    // Folder and chat names are private.
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
        .context("creating the Claude database")?;
    let db = Connection::open(path).context("opening the Claude database")?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    db.pragma_update(None, "synchronous", "NORMAL")?;
    db.execute_batch(SCHEMA)?;
    Ok(db)
}

fn short_name(dir: &Path, home: &Path) -> String {
    if dir == home.join(".claude") {
        return "default".into();
    }
    let base = dir.file_name().unwrap_or_default().to_string_lossy();
    let base = base.trim_start_matches('.');
    let short = base.strip_prefix("claude-").unwrap_or(base);
    if short.is_empty() { "profile" } else { short }.into()
}

/// The id of a config folder, remembered from the first time it is seen.
pub fn profile(db: &mut Connection, dir: &Path, home: &Path) -> Result<(i64, ProfileId)> {
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_owned());
    let key = dir.as_os_str().as_bytes();
    let find = |db: &Connection| {
        db.prepare_cached("SELECT id, name FROM profile WHERE path = ?1")?
            .query_row([key], |r| Ok((r.get(0)?, ProfileId(r.get(1)?))))
            .optional()
    };
    if let Some(p) = find(db)? {
        return Ok(p);
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(p) = find(&tx)? {
        return Ok(p);
    }
    let taken: HashSet<String> = tx
        .prepare("SELECT name FROM profile")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let short = short_name(&dir, home);
    let mut name = short.clone();
    let mut n = 1;
    while taken.contains(&name) {
        n += 1;
        name = format!("{short}-{n}");
    }
    tx.execute(
        "INSERT INTO profile (path, name) VALUES (?1, ?2)",
        params![key, name],
    )?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    Ok((id, ProfileId(name)))
}

pub fn profiles(db: &Connection) -> rusqlite::Result<Vec<(i64, PathBuf)>> {
    db.prepare("SELECT id, path FROM profile ORDER BY id")?
        .query_map([], |r| {
            let path: Vec<u8> = r.get(1)?;
            Ok((r.get(0)?, PathBuf::from(OsStr::from_bytes(&path))))
        })?
        .collect()
}

pub fn usage(db: &Connection, from: Millis, to: Millis) -> rusqlite::Result<Vec<UsageRow>> {
    db.prepare_cached(
        "SELECT r.hour, p.name, s.model, s.project, s.chat, SUM(r.input), SUM(r.output),
                SUM(r.cache_read), SUM(r.cache_write), COUNT(*)
         FROM reply r JOIN source s ON s.id = r.source JOIN profile p ON p.id = s.profile
         WHERE r.hour >= ?1 AND r.hour < ?2
         GROUP BY r.hour, r.source ORDER BY r.hour, r.source",
    )?
    .query_map([from.div_euclid(HOUR).saturating_mul(HOUR), to], |r| {
        let count = |i: usize| r.get::<_, i64>(i).map(|n| n.max(0) as u64);
        Ok(UsageRow {
            hour: r.get(0)?,
            profile: ProfileId(r.get(1)?),
            model: r.get(2)?,
            project: r.get(3)?,
            chat: ChatId(r.get(4)?),
            tokens: Tokens {
                input: count(5)?,
                output: count(6)?,
                cache_read: count(7)?,
                cache_write: count(8)?,
                replies: count(9)?,
            },
        })
    })?
    .collect()
}

pub fn store_limits(db: &Connection, profile: i64, report: &StatusReport) -> rusqlite::Result<()> {
    let windows = [
        ("five_hour", report.five_hour),
        ("seven_day", report.seven_day),
    ];
    for (name, seen) in windows {
        let Some(SeenWindow {
            used,
            resets_at,
            at,
        }) = seen
        else {
            continue;
        };
        db.prepare_cached(
            "INSERT INTO limits VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (profile, window) DO UPDATE
             SET used = excluded.used, resets_at = excluded.resets_at, at = excluded.at
             WHERE excluded.at > limits.at",
        )?
        .execute(params![profile, name, used, resets_at, at])?;
    }
    Ok(())
}

pub fn limits(db: &Connection, now: Millis) -> rusqlite::Result<Vec<Limits>> {
    let mut stmt = db.prepare_cached(
        "SELECT p.name, l.window, l.used, l.resets_at, l.at
         FROM limits l JOIN profile p ON p.id = l.profile WHERE l.resets_at > ?1 ORDER BY p.id",
    )?;
    let mut rows = stmt.query([now])?;
    let mut out: Vec<Limits> = Vec::new();
    while let Some(r) = rows.next()? {
        let profile = ProfileId(r.get(0)?);
        let at = r.get(4)?;
        if out.last().is_none_or(|l| l.profile != profile) {
            out.push(Limits {
                profile,
                five_hour: None,
                seven_day: None,
                updated_at: at,
            });
        }
        let Some(l) = out.last_mut() else { continue };
        l.updated_at = l.updated_at.max(at);
        let window = Some(LimitWindow {
            used_percent: r.get(2)?,
            resets_at: r.get(3)?,
        });
        if r.get::<_, String>(1)? == "five_hour" {
            l.five_hour = window;
        } else {
            l.seven_day = window;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn seen(used: f64, resets_at: Millis, at: Millis) -> Option<SeenWindow> {
        Some(SeenWindow {
            used,
            resets_at,
            at,
        })
    }

    #[test]
    fn profile_names_are_short_unique_and_stable() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let mut db = open(&dir.path().join("c.db")).unwrap();
        let mut name = |p: &str| profile(&mut db, &home.join(p), &home).unwrap().1.0;
        assert_eq!(name(".claude"), "default");
        assert_eq!(name(".claude-work"), "work");
        assert_eq!(name("other/work"), "work-2");
        assert_eq!(name("other/default"), "default-2");
        assert_eq!(name(".claude-work"), "work");
    }

    #[test]
    fn limits_take_the_latest_change_and_drop_past_windows() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = open(&dir.path().join("c.db")).unwrap();
        let (id, _) = profile(&mut db, Path::new("/h/.claude"), Path::new("/h")).unwrap();
        let busy = StatusReport {
            five_hour: seen(50.0, 900, 20),
            seven_day: seen(7.0, 5000, 10),
            ..Default::default()
        };
        let idle = StatusReport {
            five_hour: seen(10.0, 900, 5),
            ..Default::default()
        };
        store_limits(&db, id, &busy).unwrap();
        store_limits(&db, id, &idle).unwrap();
        let l = limits(&db, 100).unwrap().remove(0);
        assert_eq!(l.five_hour.unwrap().used_percent, 50.0);
        assert_eq!(l.updated_at, 20);
        let l = limits(&db, 900).unwrap().remove(0);
        assert_eq!((l.five_hour, l.updated_at), (None, 10));
        assert!(limits(&db, 5000).unwrap().is_empty());
    }
}
