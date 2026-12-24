//! History in SQLite. Every time comes from the caller, so tests choose the clock.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use deskroost_proto::{HistoryPage, Millis, Process, Resolution, Sample};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};
use serde::de::DeserializeOwned;

use crate::average::{Average, round};

/// How long each resolution is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retention {
    pub raw: Duration,
    /// Also applies to the stored processes.
    pub minute: Duration,
    pub quarter: Duration,
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            raw: Duration::from_secs(3600),
            minute: Duration::from_secs(7 * 86_400),
            quarter: Duration::from_secs(90 * 86_400),
        }
    }
}

pub const MINUTE: Millis = 60_000;
const QUARTER: Millis = 15 * MINUTE;
const MAX_ROWS: i64 = 2000;
/// Most samples in one answer. Plenty for a chart, and small enough not to hold up a link.
const MAX_SAMPLES: i64 = 600;
/// Kept, and searched, beyond the configured age, so that a request for "the last hour" that
/// arrives a moment late still finds the finest data.
const GRACE: Millis = 2 * MINUTE;
/// Held in memory if the database cannot be written. The oldest go first.
const MAX_PENDING: usize = 2000;
const SCHEMA: i64 = 1;

pub struct Store {
    path: PathBuf,
    retention: Retention,
    raw_step: Millis,
    pending: Mutex<VecDeque<Sample>>,
    writer: Mutex<Connection>,
}

fn millis(d: Duration) -> Millis {
    Millis::try_from(d.as_millis()).unwrap_or(Millis::MAX)
}

fn bucket(at: Millis, step: Millis) -> Millis {
    at.div_euclid(step).saturating_mul(step)
}

fn table(r: Resolution) -> &'static str {
    match r {
        Resolution::Raw => "raw",
        Resolution::Minute => "minute",
        Resolution::Quarter => "quarter",
    }
}

fn tune(db: &Connection) -> rusqlite::Result<()> {
    db.busy_timeout(Duration::from_secs(5))?;
    db.pragma_update(None, "cache_size", -512)
}

impl Store {
    /// `raw_step` is the shortest time between two samples.
    pub fn open(path: &Path, retention: Retention, raw_step: Duration) -> Result<Self> {
        // A bucket is computed from the finer rows, so those must outlive it.
        ensure!(
            millis(retention.raw) >= 2 * MINUTE,
            "raw history must be kept for at least 2 minutes"
        );
        ensure!(
            millis(retention.minute) >= 2 * QUARTER,
            "minute history must be kept for at least 30 minutes"
        );
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("cannot create {}", dir.display()))?;
        }
        // Process and user names are private. SQLite gives its side files the same mode.
        OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("cannot open {}", path.display()))?;
        let db = Connection::open(path)?;
        tune(&db)?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.pragma_update(None, "journal_size_limit", 4 << 20)?;
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        ensure!(
            version == 0 || version == SCHEMA,
            "{} was written by another version of the program",
            path.display()
        );
        db.execute_batch(&format!(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS raw(at INTEGER PRIMARY KEY, data TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS minute(at INTEGER PRIMARY KEY, data TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS quarter(at INTEGER PRIMARY KEY, data TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS processes(at INTEGER PRIMARY KEY, data TEXT NOT NULL);
             PRAGMA user_version = {SCHEMA};
             COMMIT;"
        ))?;
        Ok(Self {
            path: path.to_owned(),
            retention,
            raw_step: millis(raw_step).max(1),
            pending: Mutex::default(),
            writer: Mutex::new(db),
        })
    }

    pub fn push(&self, sample: Sample) {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        if pending.len() >= MAX_PENDING {
            pending.pop_front();
        }
        pending.push_back(sample);
    }

    /// Writes everything pushed so far, plus the processes of one minute.
    ///
    /// Averages are recomputed from the stored finer rows, never adjusted, so a minute that was
    /// interrupted by a restart comes out once and complete.
    pub fn flush(&self, processes: Option<(Millis, &[Process])>) -> Result<()> {
        let batch: Vec<Sample> = self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .cloned()
            .collect();
        let mut db = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        let tx = db.transaction()?;
        for s in &batch {
            put(&tx, Resolution::Raw, s)?;
        }
        roll_up(&tx, &batch, Resolution::Raw, Resolution::Minute, MINUTE)?;
        roll_up(
            &tx,
            &batch,
            Resolution::Minute,
            Resolution::Quarter,
            QUARTER,
        )?;
        if let Some((at, list)) = processes {
            tx.prepare_cached("REPLACE INTO processes(at, data) VALUES (?1, ?2)")?
                .execute(params![bucket(at, MINUTE), serde_json::to_string(list)?])?;
        }
        // A clock that jumps far ahead would make all history look old, so nothing is deleted until
        // about an hour has been recorded under the present clock.
        if let Some(newest) = batch.last()
            && recorded_an_hour_before(&tx, newest.at)?
        {
            for (name, keep) in [
                ("raw", self.retention.raw),
                ("minute", self.retention.minute),
                ("processes", self.retention.minute),
                ("quarter", self.retention.quarter),
            ] {
                let oldest = newest.at.saturating_sub(millis(keep)).saturating_sub(GRACE);
                tx.prepare_cached(&format!("DELETE FROM {name} WHERE at < ?1"))?
                    .execute([oldest])?;
            }
        }
        tx.commit()?;
        drop(db);
        let written: BTreeSet<Millis> = batch.iter().map(|s| s.at).collect();
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|s| !written.contains(&s.at));
        Ok(())
    }

    fn reader(&self) -> Result<Connection> {
        let db = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        tune(&db)?;
        Ok(db)
    }

    fn resolution(&self, from: Millis, to: Millis, now: Millis) -> Resolution {
        let width = to.min(now).saturating_sub(from);
        [
            (Resolution::Raw, self.retention.raw, self.raw_step),
            (Resolution::Minute, self.retention.minute, MINUTE),
        ]
        .into_iter()
        .find(|(_, keep, step)| {
            from >= now.saturating_sub(millis(*keep)).saturating_sub(GRACE)
                && width / step <= MAX_ROWS
        })
        .map_or(Resolution::Quarter, |r| r.0)
    }

    pub fn history(&self, from: Millis, to: Millis, now: Millis) -> Result<HistoryPage> {
        let resolution = self.resolution(from, to, now);
        let step = match resolution {
            Resolution::Raw => 1,
            Resolution::Minute => MINUTE,
            Resolution::Quarter => QUARTER,
        };
        let from = bucket(from, step);
        // Taken before the database is read: a sample is always in one of the two.
        let mut unwritten = BTreeMap::new();
        if resolution == Resolution::Raw {
            let pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            let wanted = pending.iter().filter(|s| (from..=to).contains(&s.at));
            unwritten.extend(wanted.map(|s| (s.at, s.clone())));
        }

        let db = self.reader()?;
        let name = table(resolution);
        let (count, first, last): (i64, Option<Millis>, Option<Millis>) = db.query_row(
            &format!("SELECT count(*), min(at), max(at) FROM {name} WHERE at BETWEEN ?1 AND ?2"),
            [from, to],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let first = first.or(unwritten.keys().next().copied()).unwrap_or(from);
        let last = last
            .max(unwritten.keys().next_back().copied())
            .unwrap_or(first);
        // Neighbours are merged when even this resolution has too many rows for one answer.
        let merge = if count + unwritten.len() as i64 > MAX_SAMPLES {
            let steps = (last - first) / step / MAX_SAMPLES + 1;
            step * steps
        } else {
            step
        };

        let mut samples = Vec::new();
        let mut open: Option<(Millis, Average)> = None;
        let mut add = |s: Sample| {
            if merge == step {
                samples.push(s);
                return;
            }
            let start = bucket(s.at, merge);
            match &mut open {
                Some((at, average)) if bucket(*at, merge) == start => average.add(s),
                _ => {
                    let mut average = Average::default();
                    let at = s.at;
                    average.add(s);
                    let done = open.replace((at, average));
                    samples.extend(done.and_then(|(at, a)| a.finish(at)));
                }
            }
        };
        let mut query = db.prepare(&format!(
            "SELECT at, data FROM {name} WHERE at BETWEEN ?1 AND ?2 ORDER BY at"
        ))?;
        let mut rows = query.query([from, to])?;
        while let Some(row) = rows.next()? {
            let at: Millis = row.get(0)?;
            while let Some(e) = unwritten.first_entry().filter(|e| *e.key() <= at) {
                let s = e.remove();
                if s.at < at {
                    add(s);
                }
            }
            if let Some(s) = decode(at, row.get_ref(1)?.as_str()?) {
                add(s);
            }
        }
        unwritten.into_values().for_each(&mut add);
        samples.extend(open.and_then(|(at, a)| a.finish(at)));
        Ok(HistoryPage {
            resolution,
            samples,
        })
    }

    /// The stored minute that holds `at`, else the nearest one.
    pub fn processes_at(&self, at: Millis) -> Result<(Option<Millis>, Vec<Process>)> {
        let minute = bucket(at, MINUTE);
        let db = self.reader()?;
        let row: Option<(Millis, String)> = db
            .query_row(
                "SELECT at, data FROM (
                   SELECT * FROM (SELECT at, data FROM processes WHERE at <= ?1 ORDER BY at DESC LIMIT 1)
                   UNION ALL
                   SELECT * FROM (SELECT at, data FROM processes WHERE at > ?1 ORDER BY at LIMIT 1))
                 ORDER BY abs(at - ?1) LIMIT 1",
                [minute],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(match row {
            Some((at, data)) => match decode(at, &data) {
                Some(list) => (Some(at), list),
                None => (None, Vec::new()),
            },
            None => (None, Vec::new()),
        })
    }
}

/// One damaged row must not hide the rest of the history.
fn decode<T: DeserializeOwned>(at: Millis, data: &str) -> Option<T> {
    serde_json::from_str(data)
        .inspect_err(|e| tracing::warn!(at, "unreadable history row skipped: {e}"))
        .ok()
}

fn recorded_an_hour_before(db: &Connection, at: Millis) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM minute WHERE at BETWEEN ?1 AND ?2)")?
        .query_row([at - 90 * MINUTE, at - 60 * MINUTE], |r| r.get(0))?)
}

fn put(tx: &Transaction<'_>, to: Resolution, s: &Sample) -> Result<()> {
    let mut s = s.clone();
    for v in s
        .cores_percent
        .iter_mut()
        .chain(&mut s.cpu_percent)
        .chain(&mut s.cpu_temp_c)
        .chain(&mut s.gpu_percent)
        .chain(s.temps.iter_mut().chain(&mut s.fans).map(|t| &mut t.value))
    {
        *v = round(*v);
    }
    tx.prepare_cached(&format!(
        "REPLACE INTO {}(at, data) VALUES (?1, ?2)",
        table(to)
    ))?
    .execute(params![s.at, serde_json::to_string(&s)?])?;
    Ok(())
}

fn roll_up(
    tx: &Transaction<'_>,
    changed: &[Sample],
    from: Resolution,
    to: Resolution,
    step: Millis,
) -> Result<()> {
    let buckets: BTreeSet<Millis> = changed.iter().map(|s| bucket(s.at, step)).collect();
    let mut query = tx.prepare_cached(&format!(
        "SELECT at, data FROM {} WHERE at >= ?1 AND at < ?2 ORDER BY at",
        table(from)
    ))?;
    for start in buckets {
        let mut average = Average::default();
        let mut rows = query.query([start, start.saturating_add(step)])?;
        while let Some(row) = rows.next()? {
            if let Some(s) = decode(row.get(0)?, row.get_ref(1)?.as_str()?) {
                average.add(s);
            }
        }
        if let Some(s) = average.finish(start) {
            put(tx, to, &s)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use deskroost_proto::{DriveSample, NetKind, NetSample};

    const T0: Millis = 1_800_000_000_000;

    fn sample(at: Millis, cpu: Option<f32>) -> Sample {
        Sample {
            at,
            cpu_percent: cpu,
            mem_total: 1000,
            mem_available: 500,
            ..Sample::default()
        }
    }

    fn process(name: &str) -> Process {
        Process {
            pid: 1,
            ppid: 0,
            start_ticks: 1,
            name: name.into(),
            app: name.into(),
            user: "someone".into(),
            cpu_percent: 1.0,
            rss_bytes: 1,
            read_bps: None,
            write_bps: None,
        }
    }

    struct Fixture {
        dir: tempfile::TempDir,
        retention: Retention,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                dir: tempfile::tempdir().unwrap(),
                retention: Retention::default(),
            }
        }
        fn open(&self) -> Store {
            Store::open(
                &self.dir.path().join("state/m.db"),
                self.retention,
                Duration::from_secs(2),
            )
            .unwrap()
        }
        fn bytes(&self) -> u64 {
            std::fs::metadata(self.dir.path().join("state/m.db"))
                .unwrap()
                .len()
        }
    }

    /// A range two hours old is past the raw retention, so it is answered in minutes.
    fn minutes(s: &Store, from: Millis, to: Millis) -> Vec<(Millis, Option<f32>)> {
        let page = s.history(from, to, T0 + 2 * 3_600_000).unwrap();
        assert_eq!(page.resolution, Resolution::Minute);
        page.samples.iter().map(|s| (s.at, s.cpu_percent)).collect()
    }

    #[test]
    fn averages_ignore_missing_values_and_keep_gaps() {
        let f = Fixture::new();
        let s = f.open();
        for (offset, cpu) in [
            (0, None),
            (10_000, Some(10.0)),
            (20_000, Some(30.0)),
            // Nothing for minutes 1 and 2.
            (180_000, None),
            (240_000, Some(5.0)),
        ] {
            s.push(sample(T0 + offset, cpu));
        }
        s.flush(None).unwrap();
        assert_eq!(
            minutes(&s, T0, T0 + 300_000),
            [
                (T0, Some(20.0)),
                (T0 + 180_000, None),
                (T0 + 240_000, Some(5.0))
            ]
        );
        let quarter = s.history(0, T0 + 300_000, T0 + 300_000).unwrap();
        assert_eq!(quarter.resolution, Resolution::Quarter);
        assert_eq!(quarter.samples.len(), 1);
        assert_eq!(quarter.samples[0].cpu_percent, Some(12.5));
    }

    #[test]
    fn drives_and_networks_average_by_identity() {
        let f = Fixture::new();
        let s = f.open();
        let drive = |mount: &str, available, read| DriveSample {
            mount: mount.into(),
            device: format!("/dev{mount}"),
            fs: "ext4".into(),
            total: 100,
            available,
            read_bps: read,
            write_bps: None,
        };
        let net = |rx, total| NetSample {
            name: "eth7".into(),
            kind: NetKind::Ethernet,
            up: total > 1,
            rx_bps: rx,
            tx_bps: None,
            rx_total: total,
            tx_total: 0,
        };
        let mut a = sample(T0, None);
        a.drives = vec![drive("/a", 10, None), drive("/b", 50, Some(8))];
        a.nets = vec![net(None, 1)];
        let mut b = sample(T0 + 2000, None);
        b.drives = vec![drive("/b", 40, Some(4))];
        b.nets = vec![net(Some(6), 9)];
        s.push(a);
        s.push(b);
        s.flush(None).unwrap();
        let page = s.history(T0, T0 + 1, T0 + 2 * 3_600_000).unwrap();
        let got = &page.samples[0];
        assert_eq!(
            got.drives,
            [drive("/a", 10, None), drive("/b", 45, Some(6))]
        );
        assert_eq!(got.nets, [net(Some(6), 9)]);
    }

    #[test]
    fn a_minute_split_by_a_restart_is_counted_once() {
        let f = Fixture::new();
        let s = f.open();
        s.push(sample(T0, Some(10.0)));
        s.push(sample(T0 + 10_000, Some(20.0)));
        s.flush(None).unwrap();
        drop(s);
        let s = f.open();
        s.push(sample(T0 + 40_000, Some(60.0)));
        s.flush(None).unwrap();
        s.flush(None).unwrap();
        assert_eq!(minutes(&s, T0, T0 + 60_000), [(T0, Some(30.0))]);
        assert_eq!(
            s.history(T0, T0 + 60_000, T0 + 60_000)
                .unwrap()
                .samples
                .len(),
            3
        );
    }

    #[test]
    fn unwritten_samples_are_visible_once_and_in_order() {
        let f = Fixture::new();
        let s = f.open();
        s.push(sample(T0 + 4000, Some(2.0)));
        s.flush(None).unwrap();
        s.push(sample(T0 + 6000, Some(3.0)));
        // The clock was set back.
        s.push(sample(T0 + 2000, Some(1.0)));
        let page = s.history(T0, T0 + 10_000, T0 + 10_000).unwrap();
        assert_eq!(page.resolution, Resolution::Raw);
        let cpu: Vec<_> = page
            .samples
            .iter()
            .map(|s| s.cpu_percent.unwrap())
            .collect();
        assert_eq!(cpu, [1.0, 2.0, 3.0]);
    }

    #[test]
    fn resolution_follows_age_and_width() {
        let f = Fixture::new();
        let s = f.open();
        let now = T0;
        let (hour, day) = (3_600_000, 86_400_000);
        for (from, to, want) in [
            (now - hour, now, Resolution::Raw),
            (now - hour, Millis::MAX, Resolution::Raw),
            (now - 2 * hour, now - hour, Resolution::Minute),
            (now - day, now, Resolution::Minute),
            (now - 7 * day, now - 7 * day + hour, Resolution::Minute),
            (now - 7 * day, now, Resolution::Quarter),
            (now - 8 * day, now - 8 * day + hour, Resolution::Quarter),
            (Millis::MIN, Millis::MAX, Resolution::Quarter),
            (now, now - hour, Resolution::Raw),
        ] {
            let page = s.history(from, to, now).unwrap();
            assert_eq!(page.resolution, want, "{from} {to}");
            assert!(page.samples.is_empty());
        }
    }

    #[test]
    fn processes_come_from_the_minute_asked_or_the_nearest() {
        let f = Fixture::new();
        let s = f.open();
        assert_eq!(s.processes_at(T0).unwrap(), (None, vec![]));
        s.flush(Some((T0 + 5000, &[process("one")]))).unwrap();
        s.flush(Some((T0 + 60_000, &[process("two")]))).unwrap();
        s.flush(Some((T0 + 600_000, &[process("late")]))).unwrap();
        for (at, minute, name) in [
            (T0 + 59_000, T0, "one"),
            (T0 + 61_000, T0 + 60_000, "two"),
            (T0 + 400_000, T0 + 600_000, "late"),
            (0, T0, "one"),
            (Millis::MAX, T0 + 600_000, "late"),
        ] {
            let (found, list) = s.processes_at(at).unwrap();
            assert_eq!((found, list[0].name.as_str()), (Some(minute), name));
        }
    }

    #[test]
    fn old_rows_go_and_the_file_stops_growing() {
        let mut f = Fixture::new();
        f.retention = Retention {
            raw: Duration::from_secs(300),
            minute: Duration::from_secs(3600),
            quarter: Duration::from_secs(4 * 3600),
        };
        let s = f.open();
        let mut sizes = Vec::new();
        let hours = 24;
        for m in 0..hours * 60 {
            let at = T0 + m * MINUTE;
            for i in 0..6 {
                s.push(sample(at + i * 10_000, Some(i as f32)));
            }
            s.flush(Some((at, &[process("x")]))).unwrap();
            if m % 360 == 359 {
                s.writer
                    .lock()
                    .unwrap()
                    .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
                    .unwrap();
                sizes.push(f.bytes());
            }
        }
        assert_eq!(sizes[1], sizes[3], "{sizes:?}");
        let db = s.reader().unwrap();
        let count = |t: &str| -> i64 {
            db.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))
                .unwrap()
        };
        assert!((30..=43).contains(&count("raw")), "{}", count("raw"));
        assert!((60..=63).contains(&count("minute")));
        assert!((60..=63).contains(&count("processes")));
        assert!((16..=18).contains(&count("quarter")));
    }

    #[test]
    fn a_clock_that_jumps_ahead_deletes_nothing() {
        let f = Fixture::new();
        let s = f.open();
        s.push(sample(T0, Some(10.0)));
        s.flush(None).unwrap();
        let year = 365 * 86_400_000;
        for minute in 0..30 {
            s.push(sample(T0 + year + minute * MINUTE, Some(1.0)));
            s.flush(None).unwrap();
        }
        assert_eq!(minutes(&s, T0, T0 + 60_000), [(T0, Some(10.0))]);
    }

    #[test]
    fn long_ranges_are_merged_without_filling_gaps() {
        let f = Fixture::new();
        let s = f.open();
        let quarters = 90 * 96;
        for q in 0..quarters {
            // Ten days with the PC switched off.
            if !(960..1920).contains(&q) {
                s.push(sample(T0 + q * QUARTER, Some((q % 2) as f32 * 10.0)));
            }
            if q % 500 == 0 {
                s.flush(None).unwrap();
            }
        }
        s.flush(None).unwrap();
        let end = T0 + quarters * QUARTER;
        let page = s.history(T0, end, end).unwrap();
        assert_eq!(page.resolution, Resolution::Quarter);
        let n = page.samples.len();
        assert!((300..=600).contains(&n), "{n}");
        assert!(page.samples.windows(2).all(|w| w[0].at < w[1].at));
        let (gap_start, gap_end) = (T0 + 960 * QUARTER, T0 + 1920 * QUARTER);
        assert!(
            !page
                .samples
                .iter()
                .any(|s| s.at >= gap_start && s.at < gap_end)
        );
        let mean = page
            .samples
            .iter()
            .map(|s| s.cpu_percent.unwrap())
            .sum::<f32>()
            / n as f32;
        assert!((4.0..6.0).contains(&mean), "{mean}");
    }

    #[test]
    fn a_damaged_row_is_skipped() {
        let f = Fixture::new();
        let s = f.open();
        s.push(sample(T0, Some(1.0)));
        s.push(sample(T0 + 2000, Some(2.0)));
        s.flush(None).unwrap();
        s.writer
            .lock()
            .unwrap()
            .execute("UPDATE raw SET data = '{' WHERE at = ?1", [T0])
            .unwrap();
        let page = s.history(T0, T0 + 5000, T0 + 5000).unwrap();
        assert_eq!(page.samples.len(), 1);
    }

    #[test]
    fn samples_survive_a_failed_write_and_memory_is_bounded() {
        let f = Fixture::new();
        let s = f.open();
        s.writer
            .lock()
            .unwrap()
            .execute_batch("ALTER TABLE raw RENAME TO away")
            .unwrap();
        for i in 0..MAX_PENDING as i64 + 10 {
            s.push(sample(T0 + i * 1000, Some(1.0)));
        }
        assert!(s.flush(None).is_err());
        s.writer
            .lock()
            .unwrap()
            .execute_batch("ALTER TABLE away RENAME TO raw")
            .unwrap();
        s.flush(None).unwrap();
        assert!(s.pending.lock().unwrap().is_empty());
        let kept: (Millis, usize) = s
            .reader()
            .unwrap()
            .query_row("SELECT min(at), count(*) FROM raw", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(kept, (T0 + 10_000, MAX_PENDING));
    }

    #[test]
    fn the_file_is_private_and_foreign_versions_are_refused() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new();
        let s = f.open();
        let path = f.dir.path().join("state/m.db");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        s.writer
            .lock()
            .unwrap()
            .pragma_update(None, "user_version", 99)
            .unwrap();
        drop(s);
        assert!(Store::open(&path, f.retention, Duration::from_secs(2)).is_err());
    }

    /// Size at full retention, with this PC's own readings as a model. Prints a number; run with
    /// `--ignored --nocapture`, in release.
    #[test]
    #[ignore = "slow measurement"]
    fn size_at_full_retention() {
        let f = Fixture::new();
        let live =
            crate::Metrics::start(crate::MetricsConfig::new(f.dir.path().join("live.db"))).unwrap();
        live.set_watched(true);
        std::thread::sleep(Duration::from_millis(2500));
        let model = live.latest();
        let top = crate::procs::top(live.processes().unwrap(), 10);
        drop(live);
        // Same number of digits as real values, but never the same ones.
        let vary = |n: i64, i: i64| (n ^ (i * 2_654_435_761)).rem_euclid(1000);
        let make = |at: Millis, i: i64| {
            let mut s = model.clone();
            s.at = at;
            s.cpu_percent = Some(vary(1, i) as f32 / 9.7);
            s.mem_available -= vary(2, i) as u64 * 4096;
            for (k, c) in s.cores_percent.iter_mut().enumerate() {
                *c = vary(k as i64 + 3, i) as f32 / 9.7;
            }
            for d in &mut s.drives {
                d.read_bps = Some(vary(20, i) as u64 * 977);
                d.write_bps = Some(vary(21, i) as u64 * 977);
            }
            for n in &mut s.nets {
                n.rx_bps = Some(vary(30, i) as u64 * 977);
                n.tx_bps = Some(vary(31, i) as u64 * 977);
            }
            s
        };
        let s = f.open();
        let (day, hour) = (86_400_000, 3_600_000);
        let end = T0 + 90 * day;
        let mut at = T0;
        let mut i = 0;
        while at < end {
            s.push(make(at, i));
            s.flush((at >= end - 7 * day).then_some((at, &top[..])))
                .unwrap();
            i += 1;
            at += match end - at {
                left if left > 7 * day => QUARTER,
                left if left > hour => MINUTE,
                _ => 2000,
            };
        }
        s.writer
            .lock()
            .unwrap()
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        let db = s.reader().unwrap();
        for t in ["raw", "minute", "quarter", "processes"] {
            let (rows, bytes): (i64, i64) = db
                .query_row(
                    &format!("SELECT count(*), sum(length(data)) FROM {t}"),
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            println!("{t}: {rows} rows, {} bytes each", bytes / rows);
        }
        println!("file: {:.1} MB", f.bytes() as f64 / 1e6);
        for (label, from) in [
            ("1 h", hour),
            ("24 h", day),
            ("7 d", 7 * day),
            ("90 d", 90 * day),
        ] {
            let start = std::time::Instant::now();
            let page = s.history(end - from, end, end).unwrap();
            let took = start.elapsed();
            let status = std::fs::read_to_string("/proc/self/status").unwrap();
            let rss = status.lines().find(|l| l.starts_with("VmRSS")).unwrap();
            println!(
                "history {label}: {:?}, {} samples, {} KB, {took:?}, {rss}",
                page.resolution,
                page.samples.len(),
                serde_json::to_string(&page).unwrap().len() / 1000,
            );
        }
    }
}
