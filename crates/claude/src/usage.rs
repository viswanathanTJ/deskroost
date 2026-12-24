//! Reads token counts from chat files, continuing where the last pass stopped.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, File, Metadata};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufRead, BufReader, Seek, SeekFrom};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::Result;
use rusqlite::{Connection, Transaction, params};
use serde::Deserialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::store::{self, HOUR};

/// Longer rows hold pasted files or images, never only a reply. They are skipped unread.
const MAX_ROW: usize = 16 << 20;
/// Bytes read between two commits, so stopping is quick.
const COMMIT_EVERY: u64 = 32 << 20;
const TAIL: u64 = 256;

#[derive(Deserialize)]
struct Row {
    timestamp: Option<String>,
    cwd: Option<String>,
    #[serde(rename = "sessionId")]
    session: Option<String>,
    message: Option<Message>,
}
#[derive(Deserialize)]
struct Message {
    id: Option<String>,
    model: Option<String>,
    usage: Option<Usage>,
}
#[derive(Deserialize)]
struct Usage {
    input_tokens: Option<u32>,
    output_tokens: Option<u32>,
    cache_read_input_tokens: Option<u32>,
    cache_creation_input_tokens: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Position {
    inode: u64,
    /// Zero while the file is only partly read.
    size: u64,
    mtime: i64,
    offset: u64,
    tail_hash: i64,
    project: Option<String>,
}

struct ChatFile {
    path: PathBuf,
    profile: i64,
    /// Folder name under `projects`.
    folder: String,
    /// The chat a subagent file belongs to is named by its folder.
    chat: String,
    meta: Metadata,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Pass {
    pub files: u64,
    pub bytes: u64,
    pub skipped: u64,
    pub changed: bool,
}

pub struct Scanner {
    db: Connection,
    known: HashMap<PathBuf, Position>,
    sources: HashMap<(i64, String, String, String), i64>,
    /// Files already reported as unreadable.
    failed: HashSet<PathBuf>,
}

impl Scanner {
    pub fn new(db: Connection) -> Result<Self> {
        let known = db
            .prepare("SELECT path, inode, size, mtime, offset, tail_hash, project FROM file")?
            .query_map([], |r| {
                let path: Vec<u8> = r.get(0)?;
                Ok((
                    PathBuf::from(OsStr::from_bytes(&path)),
                    Position {
                        inode: r.get::<_, i64>(1)? as u64,
                        size: r.get::<_, i64>(2)? as u64,
                        mtime: r.get(3)?,
                        offset: r.get::<_, i64>(4)? as u64,
                        tail_hash: r.get(5)?,
                        project: r.get(6)?,
                    },
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self {
            db,
            known,
            sources: HashMap::new(),
            failed: HashSet::new(),
        })
    }

    /// Reads whatever is new in all profiles.
    pub fn pass(&mut self, stop: &dyn Fn() -> bool) -> Result<Pass> {
        let mut found = Vec::new();
        for (profile, dir) in store::profiles(&self.db)? {
            find_files(&dir.join("projects"), profile, &mut found);
        }
        // Oldest first, so a reply copied by a fork stays with the chat it was made in.
        found.sort_by_cached_key(|f| {
            (
                f.meta.created().unwrap_or(SystemTime::UNIX_EPOCH),
                f.path.clone(),
            )
        });
        let mut pass = Pass::default();
        for f in &found {
            if stop() {
                return Ok(pass);
            }
            pass.files += 1;
            match self.read(f, stop, &mut pass) {
                Ok(()) => {
                    self.failed.remove(&f.path);
                }
                Err(e) => {
                    self.sources.clear();
                    match e.downcast::<io::Error>() {
                        Ok(e) if e.kind() == io::ErrorKind::NotFound => {}
                        Ok(e) => {
                            if self.failed.insert(f.path.clone()) {
                                tracing::warn!("a chat file could not be read: {e}");
                            }
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
        }
        self.forget_deleted()?;
        Ok(pass)
    }

    fn forget_deleted(&mut self) -> Result<()> {
        let gone: Vec<PathBuf> = self
            .known
            .keys()
            .filter(|p| matches!(p.try_exists(), Ok(false)))
            .cloned()
            .collect();
        for path in gone {
            self.db
                .prepare_cached("DELETE FROM file WHERE path = ?1")?
                .execute([path.as_os_str().as_bytes()])?;
            self.failed.remove(&path);
            self.known.remove(&path);
        }
        Ok(())
    }

    fn read(&mut self, f: &ChatFile, stop: &dyn Fn() -> bool, pass: &mut Pass) -> Result<()> {
        let old = self.known.get(&f.path);
        if old.is_some_and(|p| {
            (p.inode, p.size, p.mtime) == (f.meta.ino(), f.meta.len(), mtime(&f.meta))
        }) {
            return Ok(());
        }
        let file = File::open(&f.path)?;
        let meta = file.metadata()?;
        let mut pos = match old {
            Some(p)
                if p.inode == meta.ino()
                    && meta.len() >= p.offset
                    && tail_hash(&file, p.offset)? == p.tail_hash =>
            {
                p.clone()
            }
            _ => Position {
                inode: meta.ino(),
                ..Position::default()
            },
        };
        let mut reader = BufReader::with_capacity(256 << 10, &file);
        reader.seek(SeekFrom::Start(pos.offset))?;
        let mut row = Vec::new();
        let mut ended = false;
        while !ended && !stop() {
            let from = pos.offset;
            let tx = self.db.transaction()?;
            while pos.offset - from < COMMIT_EVERY {
                let line = read_row(&mut reader, &mut row)?;
                ended = !line.complete;
                if line.oversized {
                    pass.skipped += 1;
                } else if !row.is_empty() {
                    match serde_json::from_slice::<Row>(&row) {
                        Ok(r) => {
                            let new = store_reply(&tx, &mut self.sources, f, &mut pos.project, r)?;
                            pass.changed |= new;
                        }
                        // A row still being written is read again next time.
                        Err(_) if ended => {}
                        Err(_) => pass.skipped += 1,
                    }
                }
                // Nothing larger than the limit is worth waiting for.
                if line.complete || line.oversized {
                    pos.offset += line.len;
                }
                if ended {
                    break;
                }
            }
            pass.bytes += pos.offset - from;
            pos.tail_hash = tail_hash(&file, pos.offset)?;
            (pos.size, pos.mtime) = if ended {
                (meta.len(), mtime(&meta))
            } else {
                (0, 0)
            };
            tx.prepare_cached("INSERT OR REPLACE INTO file VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?
                .execute(params![
                    f.path.as_os_str().as_bytes(),
                    pos.inode as i64,
                    pos.size as i64,
                    pos.mtime,
                    pos.offset as i64,
                    pos.tail_hash,
                    pos.project
                ])?;
            tx.commit()?;
            self.known.insert(f.path.clone(), pos.clone());
        }
        Ok(())
    }
}

fn mtime(m: &Metadata) -> i64 {
    m.mtime()
        .saturating_mul(1_000_000_000)
        .saturating_add(m.mtime_nsec())
}

/// Shows whether the part already read is still the same.
fn tail_hash(file: &File, offset: u64) -> io::Result<i64> {
    let len = offset.min(TAIL);
    let mut buf = vec![0; len as usize];
    file.read_exact_at(&mut buf, offset - len)?;
    let mut h = DefaultHasher::new();
    buf.hash(&mut h);
    Ok(h.finish() as i64)
}

struct Line {
    len: u64,
    complete: bool,
    oversized: bool,
}

fn read_row(r: &mut impl BufRead, row: &mut Vec<u8>) -> io::Result<Line> {
    row.clear();
    row.shrink_to(1 << 20);
    let mut line = Line {
        len: 0,
        complete: false,
        oversized: false,
    };
    while !line.complete {
        let buf = r.fill_buf()?;
        if buf.is_empty() {
            break;
        }
        let end = buf.iter().position(|b| *b == b'\n');
        let used = end.map_or(buf.len(), |i| i + 1);
        if row.len() + used > MAX_ROW {
            line.oversized = true;
            row.clear();
        }
        if !line.oversized {
            row.extend_from_slice(&buf[..end.unwrap_or(used)]);
        }
        line.complete = end.is_some();
        line.len += used as u64;
        r.consume(used);
    }
    Ok(line)
}

fn store_reply(
    tx: &Transaction,
    sources: &mut HashMap<(i64, String, String, String), i64>,
    f: &ChatFile,
    project: &mut Option<String>,
    row: Row,
) -> rusqlite::Result<bool> {
    if let (None, Some(cwd)) = (&project, &row.cwd) {
        *project = Some(project_of(cwd, &f.folder));
    }
    let Some(Message {
        id: Some(id),
        model: Some(model),
        usage: Some(usage),
    }) = row.message
    else {
        return Ok(false);
    };
    let at = row
        .timestamp
        .and_then(|t| OffsetDateTime::parse(&t, &Rfc3339).ok())
        .and_then(|t| i64::try_from(t.unix_timestamp_nanos() / 1_000_000).ok());
    let Some(at) = at.filter(|_| model != "<synthetic>") else {
        return Ok(false);
    };
    let source = (
        f.profile,
        model,
        project.clone().unwrap_or_else(|| f.folder.clone()),
        row.session.unwrap_or_else(|| f.chat.clone()),
    );
    let source = match sources.get(&source) {
        Some(id) => *id,
        None => {
            let (profile, model, project, chat) = &source;
            tx.prepare_cached("INSERT OR IGNORE INTO source (profile, model, project, chat) VALUES (?1, ?2, ?3, ?4)")?
                .execute(params![profile, model, project, chat])?;
            let id = tx
                .prepare_cached("SELECT id FROM source WHERE profile = ?1 AND model = ?2 AND project = ?3 AND chat = ?4")?
                .query_row(params![profile, model, project, chat], |r| r.get(0))?;
            if sources.len() > 4096 {
                sources.clear();
            }
            sources.insert(source, id);
            id
        }
    };
    // One reply spans several rows, and forks copy them to other files. The latest row is final.
    let changed = tx
        .prepare_cached(
            "INSERT INTO reply VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (id) DO UPDATE SET at = excluded.at, input = excluded.input,
                 output = excluded.output, cache_read = excluded.cache_read,
                 cache_write = excluded.cache_write
             WHERE excluded.at >= reply.at",
        )?
        .execute(params![
            id,
            at,
            at.div_euclid(HOUR) * HOUR,
            source,
            usage.input_tokens.unwrap_or(0),
            usage.output_tokens.unwrap_or(0),
            usage.cache_read_input_tokens.unwrap_or(0),
            usage.cache_creation_input_tokens.unwrap_or(0),
        ])?;
    Ok(changed > 0)
}

/// Chats move around with `cd`, but the folder name encodes where they started.
fn project_of(cwd: &str, folder: &str) -> String {
    let encoded = |p: &Path| {
        p.to_string_lossy()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>()
    };
    Path::new(cwd)
        .ancestors()
        .find(|p| encoded(p) == folder)
        .map_or_else(|| cwd.to_owned(), |p| p.to_string_lossy().into_owned())
}

fn find_files(projects: &Path, profile: i64, out: &mut Vec<ChatFile>) {
    for project in dirs_and_files(projects) {
        let folder = project.file_name().to_string_lossy().into_owned();
        for entry in dirs_and_files(&project.path()) {
            let name = entry.file_name().to_string_lossy().into_owned();
            let chat = name.strip_suffix(".jsonl").unwrap_or(&name).to_owned();
            let mut todo = vec![entry];
            while let Some(e) = todo.pop() {
                let path = e.path();
                // Links are not followed, so this cannot loop.
                let Ok(kind) = e.file_type() else { continue };
                if kind.is_dir() && e.file_name() != "tool-results" {
                    todo.extend(dirs_and_files(&path));
                } else if kind.is_file()
                    && path.extension() == Some(OsStr::new("jsonl"))
                    && let Ok(meta) = e.metadata()
                {
                    out.push(ChatFile {
                        path,
                        profile,
                        folder: folder.clone(),
                        chat: chat.clone(),
                        meta,
                    });
                }
            }
        }
    }
}

/// Folders come and go while Claude works, so a missing one is empty.
fn dirs_and_files(dir: &Path) -> Vec<fs::DirEntry> {
    match fs::read_dir(dir) {
        Ok(entries) => entries.flatten().collect(),
        Err(e) => {
            if !matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) {
                tracing::debug!("a chat folder could not be read: {e}");
            }
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use deskroost_proto::{Tokens, UsageRow};
    use std::io::Write;

    struct Lab {
        dir: tempfile::TempDir,
        scanner: Scanner,
    }

    impl Lab {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let scanner = Self::open(dir.path());
            Self { dir, scanner }
        }
        fn open(dir: &Path) -> Scanner {
            let mut db = store::open(&dir.join("c.db")).unwrap();
            for p in [".claude", ".claude-work"] {
                store::profile(&mut db, &dir.join(p), dir).unwrap();
            }
            Scanner::new(db).unwrap()
        }
        fn restart(&mut self) {
            self.scanner = Self::open(self.dir.path());
        }
        fn file(&self, name: &str) -> PathBuf {
            let p = self
                .dir
                .path()
                .join(".claude/projects/-work-shop")
                .join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            p
        }
        fn append(&self, name: &str, text: &str) {
            let mut f = File::options()
                .create(true)
                .append(true)
                .open(self.file(name))
                .unwrap();
            f.write_all(text.as_bytes()).unwrap();
        }
        fn pass(&mut self) -> Pass {
            self.scanner.pass(&|| false).unwrap()
        }
        fn rows(&self) -> Vec<UsageRow> {
            store::usage(&self.scanner.db, 0, i64::MAX).unwrap()
        }
        fn total(&self) -> Tokens {
            self.rows().iter().fold(Tokens::default(), |t, r| Tokens {
                input: t.input + r.tokens.input,
                output: t.output + r.tokens.output,
                cache_read: t.cache_read + r.tokens.cache_read,
                cache_write: t.cache_write + r.tokens.cache_write,
                replies: t.replies + r.tokens.replies,
            })
        }
    }

    fn row(id: &str, second: u32, output: u32) -> String {
        row_in(id, second, output, "chat-a", "m-one", "/work/shop")
    }
    fn row_in(id: &str, second: u32, output: u32, chat: &str, model: &str, cwd: &str) -> String {
        format!(
            r#"{{"type":"assistant","timestamp":"2026-03-01T10:{:02}:{:02}.000Z","cwd":"{cwd}","sessionId":"{chat}","message":{{"id":"{id}","model":"{model}","content":[{{"type":"text","text":"invented"}}],"usage":{{"input_tokens":1,"output_tokens":{output},"cache_read_input_tokens":100,"cache_creation_input_tokens":10,"other":null}}}}}}"#,
            second / 60,
            second % 60
        ) + "\n"
    }

    #[test]
    fn the_final_row_of_a_reply_counts_once() {
        let mut lab = Lab::new();
        lab.append(
            "chat-a.jsonl",
            &(row("r1", 1, 3) + &row("r1", 2, 3) + &row("r1", 3, 40)),
        );
        lab.append("chat-a.jsonl", &row("r2", 4, 5));
        lab.pass();
        assert_eq!(
            lab.total(),
            Tokens {
                input: 2,
                output: 45,
                cache_read: 200,
                cache_write: 20,
                replies: 2
            }
        );
        let r = &lab.rows()[0];
        assert_eq!((r.hour % HOUR, r.model.as_str()), (0, "m-one"));
        assert_eq!(
            (r.project.as_str(), r.chat.0.as_str()),
            ("/work/shop", "chat-a")
        );
    }

    #[test]
    fn a_reply_may_continue_after_a_restart() {
        let mut lab = Lab::new();
        lab.append("chat-a.jsonl", &row("r1", 1, 3));
        lab.pass();
        lab.restart();
        assert_eq!(lab.pass().bytes, 0);
        lab.append("chat-a.jsonl", &row("r1", 2, 9));
        let p = lab.pass();
        assert_eq!(
            p.bytes,
            row("r1", 2, 9).len() as u64,
            "only the new row is read"
        );
        assert_eq!((lab.total().output, lab.total().replies), (9, 1));
    }

    #[test]
    fn copies_in_other_files_and_profiles_count_once() {
        let mut lab = Lab::new();
        lab.append("chat-a.jsonl", &(row("r1", 1, 3) + &row("r1", 2, 40)));
        lab.pass();
        // The copy stops before the final row.
        let copy = row_in("r1", 1, 3, "chat-b", "m-one", "/work/shop");
        lab.append("chat-b.jsonl", &copy);
        let other = lab.dir.path().join(".claude-work/projects/-work-shop");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("chat-c.jsonl"), &copy).unwrap();
        lab.pass();
        let rows = lab.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].tokens.output, rows[0].chat.0.as_str()),
            (40, "chat-a")
        );
        assert_eq!(rows[0].profile.0, "default");
    }

    #[test]
    fn bad_rows_are_skipped() {
        let mut lab = Lab::new();
        let good = row("r1", 1, 3);
        lab.append("chat-a.jsonl", &good[..80]);
        lab.append(
            "chat-a.jsonl",
            "\n[1]\n\n{\"message\":\"text\"}\n{\"type\":\"new\"}\n",
        );
        lab.append(
            "chat-a.jsonl",
            &row_in("r9", 1, 9, "chat-a", "<synthetic>", "/work/shop"),
        );
        lab.append("chat-a.jsonl", &good.replace("2026-03-01T", "soon "));
        lab.append(
            "chat-a.jsonl",
            &good.replace("\"output_tokens\":3", "\"output_tokens\":-3"),
        );
        let mut f = File::options()
            .append(true)
            .open(lab.file("chat-a.jsonl"))
            .unwrap();
        f.write_all(b"\xff\xfe\n{\"big\":\"").unwrap();
        for _ in 0..18 {
            f.write_all(&vec![b'x'; 1 << 20]).unwrap();
        }
        f.write_all(b"\"}\n").unwrap();
        lab.append("chat-a.jsonl", &row("r2", 2, 5));
        assert!(lab.pass().skipped >= 4);
        assert_eq!((lab.total().output, lab.total().replies), (5, 1));
    }

    #[test]
    fn a_row_being_written_is_read_when_complete() {
        let mut lab = Lab::new();
        let r = row("r1", 1, 3);
        lab.append("chat-a.jsonl", &r[..r.len() / 2]);
        assert_eq!(lab.pass().skipped, 0);
        assert_eq!(lab.total().replies, 0);
        lab.append("chat-a.jsonl", r[r.len() / 2..].trim_end());
        lab.pass();
        assert_eq!(lab.total().replies, 1, "a last row may lack its line end");
        lab.append("chat-a.jsonl", &format!("\n{}", row("r2", 2, 4)));
        lab.pass();
        assert_eq!((lab.total().replies, lab.total().output), (2, 7));
    }

    #[test]
    fn truncated_replaced_and_deleted_files() {
        let mut lab = Lab::new();
        lab.append("chat-a.jsonl", &(row("r1", 1, 1) + &row("r2", 2, 2)));
        lab.pass();
        let path = lab.file("chat-a.jsonl");
        // Shorter, same inode.
        fs::write(&path, row("r3", 3, 4)).unwrap();
        lab.pass();
        assert_eq!(lab.total().output, 7);
        // Longer, same inode, other content.
        fs::write(&path, row("r4", 4, 8) + &row("r5", 5, 16)).unwrap();
        lab.pass();
        assert_eq!(lab.total().output, 31);
        // Another file under the same name.
        let new = lab.file("new");
        fs::write(
            &new,
            row("r4", 4, 8) + &row("r5", 5, 16) + &row("r6", 6, 32),
        )
        .unwrap();
        fs::rename(&new, &path).unwrap();
        lab.pass();
        assert_eq!(lab.total().output, 63);
        fs::remove_file(&path).unwrap();
        lab.pass();
        lab.restart();
        lab.pass();
        assert_eq!((lab.total().output, lab.total().replies), (63, 6));
        // Restored from a backup.
        fs::write(&path, row("r6", 6, 32)).unwrap();
        lab.pass();
        assert_eq!(lab.total().output, 63);
    }

    #[test]
    fn subagents_count_for_their_chat_and_cd_keeps_the_project() {
        let mut lab = Lab::new();
        lab.append(
            "chat-a.jsonl",
            &row_in("r1", 1, 1, "chat-a", "m-one", "/work/shop/api"),
        );
        lab.append(
            "chat-a.jsonl",
            &row_in("r2", 2, 2, "chat-a", "m-one", "/tmp"),
        );
        let sub = row_in("r3", 3, 4, "x", "m-one", "/work/shop").replace(r#""sessionId":"x","#, "");
        lab.append("chat-a/subagents/deep/agent-1.jsonl", &sub);
        lab.append("chat-a/tool-results/x.jsonl", &row("r7", 7, 7));
        lab.pass();
        let rows = lab.rows();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(
            (rows[0].tokens.output, rows[0].project.as_str()),
            (7, "/work/shop")
        );
    }

    #[test]
    fn stopping_loses_nothing() {
        let mut lab = Lab::new();
        lab.append("chat-a.jsonl", &row("r1", 1, 1));
        lab.append("chat-b.jsonl", &row("r2", 1, 1));
        let calls = std::cell::Cell::new(0);
        lab.scanner
            .pass(&|| calls.replace(calls.get() + 1) >= 2)
            .unwrap();
        assert_eq!(lab.total().replies, 1);
        lab.pass();
        assert_eq!(lab.total().replies, 2);
    }
}
