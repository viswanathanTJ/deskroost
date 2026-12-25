//! Measures what is below a folder.
//!
//! A folder is written out as soon as everything below it is counted, so memory holds only the path
//! to where the scan is now. The file is read back one folder at a time. Small folders are most of a
//! home folder and none of its size, so only their totals are kept; they are read again when opened.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};
use std::ffi::CString;
use std::fs::File;
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use deskroost_proto::space::{Entry, EntryKind, Folder, Rest, Scanned};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::sys::{Dir, Kind, Named};

const MAGIC: &[u8] = b"deskroost space 1\n";
const SMALL: u64 = 64 << 10;
/// How long opening a folder that was small at the time of the scan may take.
const REREAD: Duration = Duration::from_secs(5);
/// Places in the file that no folder can have.
const AT_DENIED: u64 = 0;
const AT_SMALL: u64 = 1;
/// Files kept by name in each folder. The others are one sum.
const LARGEST: usize = 20;
/// Every level holds an open folder.
const DEEPEST: usize = 256;
const DENIED_NAMES: usize = 50;
const ENTRIES: usize = 400;
/// Folders whose insides are drawn, and how many parts of each.
const DRAWN: usize = 16;
const PARTS: usize = 12;
pub const TELL_EVERY: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, Default)]
pub struct Count {
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
}

/// One folder in the file, with short names because there can be a million.
#[derive(Serialize, Deserialize)]
struct Stored {
    #[serde(rename = "b")]
    bytes: u64,
    #[serde(rename = "f")]
    files: u64,
    #[serde(rename = "d")]
    folders: u64,
    /// Name, bytes, files and place in the file.
    #[serde(rename = "s")]
    sub: Vec<(String, u64, u64, u64)>,
    #[serde(rename = "t")]
    top: Vec<(String, u64)>,
    #[serde(rename = "r")]
    rest: (u64, u64),
    #[serde(rename = "x")]
    drives: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Summary {
    scanned: Scanned,
    denied: Vec<String>,
    at: u64,
}

struct Level {
    dir: Dir,
    name: String,
    /// Subfolders still to do, and the space each takes itself.
    todo: Vec<(CString, u64)>,
    top: Largest,
    out: Stored,
}

impl Level {
    fn new(dir: Dir, name: String, own: u64) -> Self {
        let out = Stored {
            bytes: own,
            files: 0,
            folders: 0,
            sub: Vec::new(),
            top: Vec::new(),
            rest: (0, 0),
            drives: Vec::new(),
        };
        Self {
            dir,
            name,
            todo: Vec::new(),
            top: BinaryHeap::new(),
            out,
        }
    }

    fn add_folder(&mut self, name: String, whole: &Count, at: u64) {
        self.out.bytes += whole.bytes;
        self.out.files += whole.files;
        self.out.folders += whole.folders + 1;
        self.out.sub.push((name, whole.bytes, whole.files, at));
    }

    fn finish(mut self) -> (String, Stored) {
        self.out.sub.sort_unstable_by_key(|s| Reverse(s.1));
        let top = self.top.into_sorted_vec();
        self.out.top = top.into_iter().map(|Reverse((b, n))| (n, b)).collect();
        (self.name, self.out)
    }
}

type Largest = BinaryHeap<Reverse<(u64, String)>>;

fn add_file(top: &mut Largest, out: &mut Stored, name: &CString, bytes: u64) {
    out.files += 1;
    out.bytes += bytes;
    if top.len() == LARGEST {
        let smallest = top.peek().map_or(0, |Reverse((b, _))| *b);
        out.rest.0 += 1;
        out.rest.1 += bytes.min(smallest);
        if bytes <= smallest {
            return;
        }
        top.pop();
    }
    top.push(Reverse((bytes, name.to_string_lossy().into_owned())));
}

struct Writer<W> {
    file: W,
    at: u64,
}

impl<W: Write> Writer<W> {
    fn put(&mut self, value: &impl Serialize) -> io::Result<u64> {
        let text = serde_json::to_vec(value)?;
        let at = self.at;
        let len = u32::try_from(text.len()).map_err(io::Error::other)?;
        self.file.write_all(&len.to_le_bytes())?;
        self.file.write_all(&text)?;
        self.at += 4 + text.len() as u64;
        Ok(at)
    }
}

/// `None` when it was stopped.
pub fn scan(
    root: &Path,
    file: impl Write,
    now: i64,
    stop: &AtomicBool,
    mut tell: impl FnMut(Count),
) -> io::Result<Option<Scanned>> {
    let began = Instant::now();
    let dir = Dir::open(root)?;
    let own = dir.meta()?;
    let mut out = Writer {
        file,
        at: MAGIC.len() as u64,
    };
    out.file.write_all(MAGIC)?;
    let mut walk = Walk {
        dev: own.dev,
        linked: HashSet::new(),
        count: Count {
            bytes: own.bytes,
            ..Count::default()
        },
        told: Instant::now(),
        tell: &mut tell,
        stop,
    };
    let mut denied = 0;
    let mut denied_names = Vec::new();
    let mut first = Level::new(dir, String::new(), own.bytes);
    walk.read(&mut first)?;
    let mut levels = vec![first];
    let (at, whole) = loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let depth = levels.len();
        let Some(level) = levels.last_mut() else {
            return Err(io::Error::other("the scan lost its place"));
        };
        let Some((name, own)) = level.todo.pop() else {
            let Some(done) = levels.pop() else { continue };
            let (name, stored) = done.finish();
            let at = if stored.bytes < SMALL && !levels.is_empty() {
                AT_SMALL
            } else {
                out.put(&stored)?
            };
            let whole = Count {
                files: stored.files,
                folders: stored.folders,
                bytes: stored.bytes,
            };
            match levels.last_mut() {
                Some(parent) => parent.add_folder(name, &whole, at),
                None => break (at, whole),
            }
            continue;
        };
        let shown = name.to_string_lossy().into_owned();
        let opened = if depth < DEEPEST {
            level.dir.child(&name).and_then(|dir| {
                let mut next = Level::new(dir, shown.clone(), own);
                // Another drive may have been mounted here since the name was read.
                if next.dir.meta()?.dev == walk.dev {
                    walk.read(&mut next)?;
                }
                Ok(next)
            })
        } else {
            Err(io::Error::other("too deep"))
        };
        match opened {
            Ok(next) => levels.push(next),
            // Removed while we were looking.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => {
                denied += 1;
                if denied_names.len() < DENIED_NAMES {
                    let above = levels.iter().skip(1).map(|l| l.name.as_str());
                    let path: PathBuf = above.chain([shown.as_str()]).collect();
                    denied_names.push(root.join(path).to_string_lossy().into_owned());
                }
                if let Some(level) = levels.last_mut() {
                    let only = Count {
                        bytes: own,
                        ..Count::default()
                    };
                    level.add_folder(shown, &only, AT_DENIED);
                }
            }
        }
    };
    let scanned = Scanned {
        root: root.to_string_lossy().into_owned(),
        at: now,
        took_ms: began.elapsed().as_millis() as u64,
        bytes: whole.bytes,
        files: whole.files,
        folders: whole.folders,
        denied,
    };
    let end = out.put(&Summary {
        scanned: scanned.clone(),
        denied: denied_names,
        at,
    })?;
    out.file.write_all(&end.to_le_bytes())?;
    out.file.flush()?;
    Ok(Some(scanned))
}

struct Walk<'a> {
    dev: u64,
    /// Files with more than one name that were counted already.
    linked: HashSet<u64>,
    count: Count,
    told: Instant,
    tell: &'a mut dyn FnMut(Count),
    stop: &'a AtomicBool,
}

impl Walk<'_> {
    fn read(&mut self, level: &mut Level) -> io::Result<()> {
        let Level {
            dir,
            todo,
            top,
            out,
            ..
        } = level;
        let mut refused = None;
        dir.list(|names| {
            for Named { name, .. } in names {
                let meta = match dir.meta_of(&name) {
                    Ok(m) => m,
                    Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                        refused = Some(e);
                        return false;
                    }
                    Err(_) => continue,
                };
                if meta.dev != self.dev {
                    let name = name.to_string_lossy().into_owned();
                    out.drives.push(name);
                    continue;
                }
                if meta.kind == Kind::Folder {
                    self.count.folders += 1;
                    self.count.bytes += meta.bytes;
                    todo.push((name, meta.bytes));
                    continue;
                }
                let first = meta.links < 2 || self.linked.insert(meta.ino);
                let bytes = if first { meta.bytes } else { 0 };
                self.count.files += 1;
                self.count.bytes += bytes;
                add_file(top, out, &name, bytes);
            }
            if self.told.elapsed() >= TELL_EVERY {
                self.told = Instant::now();
                (self.tell)(self.count);
            }
            !self.stop.load(Ordering::Relaxed)
        })?;
        refused.map_or(Ok(()), Err)
    }
}

/// A finished scan on disk.
pub struct Saved<F = File> {
    file: F,
    summary: Summary,
}

fn get<T: DeserializeOwned>(file: &mut (impl Read + Seek), at: u64) -> io::Result<T> {
    file.seek(SeekFrom::Start(at))?;
    let mut len = [0; 4];
    file.read_exact(&mut len)?;
    let len = u64::from(u32::from_le_bytes(len));
    let mut text = Vec::new();
    if file.take(len).read_to_end(&mut text)? as u64 != len {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(serde_json::from_slice(&text)?)
}

impl Saved {
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::read(File::open(path)?)
    }
}

impl<F: Read + Seek> Saved<F> {
    fn read(mut file: F) -> io::Result<Self> {
        file.seek(SeekFrom::Start(0))?;
        let mut magic = vec![0; MAGIC.len()];
        file.read_exact(&mut magic)?;
        if magic != MAGIC {
            return Err(io::Error::other("not a scan of this version"));
        }
        file.seek(SeekFrom::End(-8))?;
        let mut end = [0; 8];
        file.read_exact(&mut end)?;
        let summary = get(&mut file, u64::from_le_bytes(end))?;
        Ok(Self { file, summary })
    }

    pub fn scanned(&self) -> &Scanned {
        &self.summary.scanned
    }

    /// `None` when this scan does not hold the folder.
    pub fn folder(mut self, path: &Path) -> io::Result<Option<Folder>> {
        let Ok(below) = path.strip_prefix(&self.summary.scanned.root) else {
            return Ok(None);
        };
        let mut stored: Stored = get(&mut self.file, self.summary.at)?;
        for part in below.components() {
            let Component::Normal(part) = part else {
                return Ok(None);
            };
            let part = part.to_string_lossy();
            let at = stored.sub.iter().find(|s| s.0 == part).map_or(0, |s| s.3);
            match at {
                AT_DENIED => return Ok(None),
                AT_SMALL => return self.read_again(path),
                _ => {}
            }
            stored = get(&mut self.file, at)?;
        }
        self.answer(path, stored).map(Some)
    }

    /// A folder of which only the size was kept.
    fn read_again(self, path: &Path) -> io::Result<Option<Folder>> {
        let mut now = Cursor::new(Vec::new());
        let (began, stop) = (Instant::now(), AtomicBool::new(false));
        let done = scan(path, &mut now, self.summary.scanned.at, &stop, |_| {
            stop.store(began.elapsed() > REREAD, Ordering::Relaxed);
        });
        match done {
            Ok(Some(_)) => {}
            Ok(None) => return Ok(None),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        }
        let mut now = Saved::read(now)?;
        let stored = get(&mut now.file, now.summary.at)?;
        let folder = now.answer(path, stored)?;
        Ok(Some(Folder {
            scan: self.summary.scanned,
            denied: self.summary.denied,
            ..folder
        }))
    }

    /// Leaves out what was deleted since the scan, so that nobody deletes it twice.
    fn prune(&mut self, path: &Path, stored: &mut Stored) {
        // Without the folder itself nothing can be said about what was in it.
        if !path.is_dir() {
            return;
        }
        let gone = |name: &str| {
            // A name that is not text was changed when it was saved.
            let known = !name.contains(char::REPLACEMENT_CHARACTER);
            let now = known.then(|| path.join(name).symlink_metadata());
            matches!(now, Some(Err(e)) if e.kind() == io::ErrorKind::NotFound)
        };
        let (mut bytes, mut files, mut folders) = (0, 0, 0);
        let mut n = 0;
        stored.sub.retain(|s| {
            n += 1;
            if n > ENTRIES || !gone(&s.0) {
                return true;
            }
            let below = (s.3 > AT_SMALL).then(|| get::<Stored>(&mut self.file, s.3));
            folders += 1 + below.and_then(Result::ok).map_or(0, |b| b.folders);
            files += s.2;
            bytes += s.1;
            false
        });
        stored.top.retain(|t| {
            let there = !gone(&t.0);
            if !there {
                files += 1;
                bytes += t.1;
            }
            there
        });
        stored.bytes = stored.bytes.saturating_sub(bytes);
        stored.files = stored.files.saturating_sub(files);
        stored.folders = stored.folders.saturating_sub(folders);
    }

    fn answer(mut self, path: &Path, mut stored: Stored) -> io::Result<Folder> {
        self.prune(path, &mut stored);
        let (mut less, mut fewer) = (0, 0);
        let mut entries = Vec::new();
        for (i, (name, mut bytes, mut files, at)) in stored.sub.into_iter().enumerate() {
            let inside = if i < DRAWN && at > AT_SMALL {
                let mut below: Stored = get(&mut self.file, at)?;
                self.prune(&path.join(&name), &mut below);
                less += bytes.saturating_sub(below.bytes);
                fewer += files.saturating_sub(below.files);
                (bytes, files) = (below.bytes, below.files);
                parts(&below)
            } else {
                Vec::new()
            };
            entries.push(Entry {
                name,
                kind: if at == AT_DENIED {
                    EntryKind::Denied
                } else {
                    EntryKind::Folder
                },
                bytes,
                files,
                inside,
            });
        }
        let plain = |name, kind, bytes| Entry {
            name,
            kind,
            bytes,
            files: 0,
            inside: Vec::new(),
        };
        let files = stored.top.into_iter();
        entries.extend(files.map(|(name, bytes)| plain(name, EntryKind::File, bytes)));
        entries.sort_by_key(|e| Reverse(e.bytes));
        let mut other_folders = Rest::default();
        let mut other_files = Rest {
            count: stored.rest.0,
            bytes: stored.rest.1,
        };
        for e in entries.drain(ENTRIES.min(entries.len())..) {
            let rest = match e.kind {
                EntryKind::File => &mut other_files,
                _ => &mut other_folders,
            };
            rest.count += 1;
            rest.bytes += e.bytes;
        }
        let drives = stored.drives.into_iter().take(ENTRIES);
        entries.extend(drives.map(|name| plain(name, EntryKind::Drive, 0)));
        Ok(Folder {
            path: path.to_string_lossy().into_owned(),
            scan: self.summary.scanned,
            bytes: stored.bytes.saturating_sub(less),
            files: stored.files.saturating_sub(fewer),
            folders: stored.folders,
            entries,
            other_folders,
            other_files,
            denied: self.summary.denied,
        })
    }
}

fn parts(inside: &Stored) -> Vec<u64> {
    let subs = inside.sub.iter().map(|s| s.1);
    let mut all: Vec<u64> = subs.chain(inside.top.iter().map(|f| f.1)).collect();
    all.sort_unstable_by_key(|b| Reverse(*b));
    all.truncate(PARTS);
    let rest = inside.bytes.saturating_sub(all.iter().sum());
    all.push(rest);
    all.retain(|b| *b > 0);
    all
}
