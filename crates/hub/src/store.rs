//! Everything the hub remembers. Shared by the running hub and by `deskroost` commands in another
//! process, so SQLite is the only place where setup, approval and revocation are decided.

use std::{
    fs::OpenOptions,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use deskroost_proto::{Millis, PcId, PcInfo};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::{
    HubError, Tuning,
    secret::{Digest32, random_code, random_id},
};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS account(id INTEGER PRIMARY KEY CHECK(id = 1), password TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS setup(id INTEGER PRIMARY KEY CHECK(id = 1), code BLOB NOT NULL,
  expires INTEGER NOT NULL, tries_left INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS session(token BLOB PRIMARY KEY, created INTEGER NOT NULL,
  used INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS pc(id TEXT PRIMARY KEY, key BLOB NOT NULL UNIQUE, name TEXT NOT NULL,
  os TEXT NOT NULL, last_seen INTEGER, revoked INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS pending(key BLOB PRIMARY KEY, code TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL, os TEXT NOT NULL, address TEXT NOT NULL, first_seen INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS known_address(address TEXT PRIMARY KEY, used INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS replacement(pc TEXT PRIMARY KEY, at INTEGER NOT NULL,
  old_address TEXT NOT NULL, new_address TEXT NOT NULL);
";

const MAX_SESSIONS: u32 = 64;
const MAX_KNOWN_ADDRESSES: u32 = 32;

#[derive(Clone)]
pub(crate) struct Store(Arc<Mutex<Connection>>);

pub(crate) enum KeyState {
    Approved(PcId),
    Revoked,
    Unknown,
}

pub(crate) enum Enrol {
    Pending(String),
    Full,
    /// Approved or revoked since the connection was accepted.
    Decided,
}

/// A PC that connected with a key nobody has approved yet.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct PendingPc {
    /// The PC shows it too. Left out of JSON, so that whoever approves in the web app must read it
    /// on that PC and cannot approve a stranger with the same name.
    #[serde(skip)]
    pub code: String,
    pub name: String,
    pub os: String,
    pub address: String,
    pub first_seen: Millis,
}

/// A new link of a PC took the place of one that still seemed alive.
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct Replacement {
    pub pc: PcId,
    pub at: Millis,
    pub old_address: String,
    pub new_address: String,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, HubError> {
        // SQLite gives its side files the mode of the database, so set it before SQLite opens it.
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(path)?;
        let mut mode = file.metadata()?.permissions();
        if mode.mode() & 0o077 != 0 {
            mode.set_mode(0o600);
            file.set_permissions(mode)?;
        }
        drop(file);
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.execute_batch(SCHEMA)?;
        Ok(Self(Arc::new(Mutex::new(db))))
    }

    /// For the start, before any async thread could be held up.
    pub fn read_now<T>(
        &self,
        f: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T, HubError> {
        f(&self.0.lock().unwrap_or_else(PoisonError::into_inner)).map_err(HubError::from)
    }

    /// Runs one write transaction off the async threads.
    pub async fn write<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, HubError> {
        self.with(move |db| {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let out = f(&tx)?;
            tx.commit()?;
            Ok(out)
        })
        .await
    }

    pub async fn with<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, HubError> {
        let db = self.0.clone();
        tokio::task::spawn_blocking(move || {
            f(&mut db.lock().unwrap_or_else(PoisonError::into_inner))
        })
        .await
        .map_err(|_| HubError::Internal)?
        .map_err(HubError::from)
    }

    /// Changes only when another process has written.
    pub async fn external_version(&self) -> Result<i64, HubError> {
        self.with(|db| db.pragma_query_value(None, "data_version", |r| r.get(0)))
            .await
    }

    pub async fn password(&self) -> Result<Option<String>, HubError> {
        self.with(|db| password(db)).await
    }
}

pub(crate) fn password(db: &Connection) -> rusqlite::Result<Option<String>> {
    db.query_row("SELECT password FROM account", [], |r| r.get(0))
        .optional()
}

// ---------------------------------------------------------------- setup

/// False when an account already exists.
pub(crate) fn put_setup_code(
    tx: &Transaction<'_>,
    code: Digest32,
    expires: Millis,
    tries: u32,
) -> rusqlite::Result<bool> {
    if password(tx)?.is_some() {
        return Ok(false);
    }
    tx.execute(
        "INSERT OR REPLACE INTO setup VALUES (1, ?1, ?2, ?3)",
        params![code.0, expires, tries],
    )?;
    Ok(true)
}

/// Every wrong code costs one try.
pub(crate) fn check_setup_code(
    tx: &Transaction<'_>,
    code: Option<Digest32>,
    now: Millis,
) -> rusqlite::Result<bool> {
    let row: Option<(Vec<u8>, Millis, u32)> = tx
        .query_row("SELECT code, expires, tries_left FROM setup", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let Some((stored, expires, tries)) = row else {
        return Ok(false);
    };
    if expires <= now || tries == 0 {
        tx.execute("DELETE FROM setup", [])?;
        return Ok(false);
    }
    if code.is_some_and(|c| c.same(&stored)) {
        return Ok(true);
    }
    tx.execute("UPDATE setup SET tries_left = tries_left - 1", [])?;
    Ok(false)
}

pub(crate) fn remove_account(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM session", [])?;
    tx.execute("DELETE FROM account", []).map(drop)
}

/// Uses up the code and creates the account together, so only one of two setups can win.
pub(crate) fn finish_setup(
    tx: &Transaction<'_>,
    code: Option<Digest32>,
    phc: &str,
    session: Digest32,
    now: Millis,
) -> rusqlite::Result<bool> {
    if password(tx)?.is_some() || !check_setup_code(tx, code, now)? {
        return Ok(false);
    }
    tx.execute("DELETE FROM setup", [])?;
    tx.execute("INSERT INTO account VALUES (1, ?1)", [phc])?;
    tx.execute(
        "INSERT INTO session VALUES (?1, ?2, ?2)",
        params![session.0, now],
    )?;
    Ok(true)
}

// ---------------------------------------------------------------- sessions

/// `phc` is the hash the password was checked against. False when it was changed meanwhile.
pub(crate) fn add_session(
    tx: &Transaction<'_>,
    phc: &str,
    session: Digest32,
    now: Millis,
) -> rusqlite::Result<bool> {
    if password(tx)?.as_deref() != Some(phc) {
        return Ok(false);
    }
    tx.execute(
        "INSERT INTO session VALUES (?1, ?2, ?2)",
        params![session.0, now],
    )?;
    tx.execute(
        "DELETE FROM session WHERE token NOT IN
           (SELECT token FROM session ORDER BY used DESC, created DESC LIMIT ?1)",
        [MAX_SESSIONS],
    )?;
    Ok(true)
}

pub(crate) fn change_password(
    tx: &Transaction<'_>,
    old_phc: &str,
    new_phc: &str,
    session: Digest32,
    now: Millis,
) -> rusqlite::Result<bool> {
    if tx.execute(
        "UPDATE account SET password = ?2 WHERE password = ?1",
        [old_phc, new_phc],
    )? == 0
    {
        return Ok(false);
    }
    tx.execute("DELETE FROM session", [])?;
    add_session(tx, new_phc, session, now)
}

/// Valid now. Marks the session as used, at most once a minute to spare the disk.
pub(crate) fn use_session(
    db: &Connection,
    session: Digest32,
    now: Millis,
    t: &Tuning,
) -> rusqlite::Result<bool> {
    let used: Option<Millis> = db
        .query_row(
            "SELECT used FROM session WHERE token = ?1 AND used > ?2 AND created > ?3",
            params![session.0, now - t.session_idle, now - t.session_max],
            |r| r.get(0),
        )
        .optional()?;
    if used.is_some_and(|used| now - used > 60_000) {
        db.execute(
            "UPDATE session SET used = ?2 WHERE token = ?1",
            params![session.0, now],
        )?;
    }
    Ok(used.is_some())
}

pub(crate) fn live_sessions(
    db: &Connection,
    now: Millis,
    t: &Tuning,
) -> rusqlite::Result<Vec<Digest32>> {
    db.execute(
        "DELETE FROM session WHERE used <= ?1 OR created <= ?2",
        [now - t.session_idle, now - t.session_max],
    )?;
    db.prepare("SELECT token FROM session")?
        .query_map([], |r| r.get(0).map(Digest32))?
        .collect()
}

pub(crate) fn known_addresses(db: &Connection) -> rusqlite::Result<Vec<String>> {
    db.prepare("SELECT address FROM known_address")?
        .query_map([], |r| r.get(0))?
        .collect()
}

pub(crate) fn remember_address(
    db: &Connection,
    address: &str,
    now: Millis,
) -> rusqlite::Result<Vec<String>> {
    db.execute(
        "INSERT OR REPLACE INTO known_address VALUES (?1, ?2)",
        params![address, now],
    )?;
    db.execute(
        "DELETE FROM known_address WHERE address NOT IN
           (SELECT address FROM known_address ORDER BY used DESC LIMIT ?1)",
        [MAX_KNOWN_ADDRESSES],
    )?;
    known_addresses(db)
}

// ---------------------------------------------------------------- PCs

pub(crate) fn key_state(db: &Connection, key: Digest32) -> rusqlite::Result<KeyState> {
    let row = db
        .query_row("SELECT id, revoked FROM pc WHERE key = ?1", [key.0], |r| {
            Ok((PcId(r.get(0)?), r.get::<_, bool>(1)?))
        })
        .optional()?;
    Ok(match row {
        None => KeyState::Unknown,
        Some((_, true)) => KeyState::Revoked,
        Some((id, false)) => KeyState::Approved(id),
    })
}

pub(crate) fn pcs(db: &Connection) -> rusqlite::Result<Vec<PcInfo>> {
    db.prepare("SELECT id, name, os, last_seen FROM pc WHERE revoked = 0")?
        .query_map([], |r| {
            Ok(PcInfo {
                id: PcId(r.get(0)?),
                name: r.get(1)?,
                os: r.get(2)?,
                online: false,
                last_seen: r.get(3)?,
            })
        })?
        .collect()
}

pub(crate) fn seen(db: &Connection, id: &PcId, os: &str, now: Millis) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE pc SET os = ?2, last_seen = ?3 WHERE id = ?1",
        params![id.0, os, now],
    )
    .map(drop)
}

pub(crate) fn last_seen(db: &Connection, id: &PcId, now: Millis) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE pc SET last_seen = ?2 WHERE id = ?1",
        params![id.0, now],
    )
    .map(drop)
}

pub(crate) fn enrol(
    tx: &Transaction<'_>,
    key: Digest32,
    new: PendingPc,
    t: &Tuning,
) -> rusqlite::Result<Enrol> {
    if !matches!(key_state(tx, key)?, KeyState::Unknown) {
        return Ok(Enrol::Decided);
    }
    drop_expired(tx, new.first_seen, t)?;
    let code: Option<String> = tx
        .query_row("SELECT code FROM pending WHERE key = ?1", [key.0], |r| {
            r.get(0)
        })
        .optional()?;
    if let Some(code) = code {
        return Ok(Enrol::Pending(code));
    }
    let (all, same_address): (u32, u32) = tx.query_row(
        "SELECT count(*), count(*) FILTER (WHERE address = ?1) FROM pending",
        [&new.address],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if all >= t.max_pending || same_address >= t.max_pending_per_address {
        return Ok(Enrol::Full);
    }
    tx.execute(
        "INSERT INTO pending VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            key.0,
            new.code,
            new.name,
            new.os,
            new.address,
            new.first_seen
        ],
    )?;
    Ok(Enrol::Pending(new.code))
}

fn drop_expired(db: &Connection, now: Millis, t: &Tuning) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM pending WHERE first_seen <= ?1",
        [now - t.pending_life],
    )
    .map(drop)
}

pub(crate) fn new_pending(name: String, os: String, address: String, now: Millis) -> PendingPc {
    PendingPc {
        code: random_code(2),
        name,
        os,
        address,
        first_seen: now,
    }
}

pub(crate) fn pending(
    db: &Connection,
    now: Millis,
    t: &Tuning,
) -> rusqlite::Result<Vec<PendingPc>> {
    drop_expired(db, now, t)?;
    db.prepare("SELECT code, name, os, address, first_seen FROM pending ORDER BY first_seen")?
        .query_map([], |r| {
            Ok(PendingPc {
                code: r.get(0)?,
                name: r.get(1)?,
                os: r.get(2)?,
                address: r.get(3)?,
                first_seen: r.get(4)?,
            })
        })?
        .collect()
}

pub(crate) fn approve(
    tx: &Transaction<'_>,
    code: &str,
    now: Millis,
    t: &Tuning,
) -> rusqlite::Result<Option<PcInfo>> {
    drop_expired(tx, now, t)?;
    let wanted: Option<String> = tx
        .query_row("SELECT name FROM pending WHERE code = ?1", [code], |r| {
            r.get(0)
        })
        .optional()?;
    let Some(wanted) = wanted else {
        return Ok(None);
    };
    let others = pcs(tx)?;
    let mut name = wanted.clone();
    let mut n = 2;
    while others.iter().any(|p| same_name(&p.name, &name)) {
        let short: String = wanted.chars().take(58).collect();
        name = format!("{} {n}", short.trim_end());
        n += 1;
    }
    let id = random_id();
    tx.execute(
        "INSERT INTO pc(id, key, name, os) SELECT ?1, key, ?3, os FROM pending WHERE code = ?2",
        [&id, code, &name],
    )?;
    tx.execute("DELETE FROM pending WHERE code = ?1", [code])?;
    Ok(pcs(tx)?.into_iter().find(|p| p.id.0 == id))
}

/// Compared here because SQLite ignores case only for ASCII.
fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

pub(crate) fn rename(
    tx: &Transaction<'_>,
    id: &PcId,
    name: &str,
) -> rusqlite::Result<Result<(), HubError>> {
    let all = pcs(tx)?;
    if !all.iter().any(|p| p.id == *id) {
        return Ok(Err(HubError::NoSuchPc));
    }
    if all.iter().any(|p| p.id != *id && same_name(&p.name, name)) {
        return Ok(Err(HubError::NameTaken));
    }
    tx.execute("UPDATE pc SET name = ?2 WHERE id = ?1", [&id.0, name])?;
    Ok(Ok(()))
}

pub(crate) fn replaced(db: &Connection, r: &Replacement) -> rusqlite::Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO replacement VALUES (?1, ?2, ?3, ?4)",
        params![r.pc.0, r.at, r.old_address, r.new_address],
    )
    .map(drop)
}

pub(crate) fn replacements(db: &Connection) -> rusqlite::Result<Vec<Replacement>> {
    db.prepare(
        "SELECT pc, at, old_address, new_address FROM replacement
           WHERE pc IN (SELECT id FROM pc WHERE revoked = 0)",
    )?
    .query_map([], |r| {
        Ok(Replacement {
            pc: PcId(r.get(0)?),
            at: r.get(1)?,
            old_address: r.get(2)?,
            new_address: r.get(3)?,
        })
    })?
    .collect()
}

/// The row stays, so the key is refused instead of coming back as a new PC.
pub(crate) fn revoke(db: &Connection, id: &PcId) -> rusqlite::Result<bool> {
    db.execute(
        "UPDATE pc SET revoked = 1 WHERE id = ?1 AND revoked = 0",
        [&id.0],
    )
    .map(|n| n > 0)
}
