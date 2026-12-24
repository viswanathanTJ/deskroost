//! The exact list of a dry run, and removing exactly that list.
//!
//! The list is a file, because a few `node_modules` folders hold a million names. Every name is
//! written with what identifies it, in the order in which it can be removed.

use std::collections::HashMap;
use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use deskroost_proto::space::Kept;

use crate::reason;
use crate::sys::{Dir, Kind, Meta, Named, name};

/// Every level holds an open folder.
const DEEPEST: usize = 256;
pub const KEPT_NAMES: usize = 30;

/// Something that can be removed as a whole. Paths are relative to the home folder.
#[derive(Debug, Clone, Default)]
pub struct Item {
    pub group: &'static str,
    pub parent: PathBuf,
    pub name: OsString,
    /// Removed last, and only when everything else is gone.
    pub note: Option<(PathBuf, OsString)>,
    /// Left alone while a program uses anything in here.
    pub quiet: PathBuf,
    /// The project file that must still be next to it.
    pub marker: Option<&'static CStr>,
    /// Left alone when anything inside was used after this moment.
    pub unused_since: Option<i64>,
    pub last_used: Option<i64>,
}

impl Item {
    pub fn path(&self) -> PathBuf {
        self.parent.join(&self.name)
    }
}

pub struct Piece {
    parent: PathBuf,
    /// The folder that held it at the time of the dry run.
    above: Meta,
    start: u64,
}

pub struct Planned {
    pub item: Item,
    pub files: u64,
    pub bytes: u64,
    pub pieces: Vec<Piece>,
}

pub enum Stay {
    /// Used too recently to be offered.
    Fresh,
    Why(String),
    Stopped,
    /// The list itself cannot be written.
    Broken(io::Error),
}

impl Stay {
    fn why(text: &str) -> Self {
        Self::Why(text.into())
    }
}

/// Reports progress: files and bytes so far.
pub type Tell<'a> = &'a mut dyn FnMut(u64, u64);

pub struct Recorder<'a> {
    home: &'a Dir,
    out: Option<BufWriter<File>>,
    at: u64,
    stop: &'a AtomicBool,
    tell: Tell<'a>,
    /// How many names of a file with several names are in the list.
    names: HashMap<(u64, u64), u64>,
    pub shared: u64,
    files: u64,
    bytes: u64,
}

#[derive(Default)]
struct Sum {
    files: u64,
    bytes: u64,
    newest: i64,
    linked: Vec<(u64, u64)>,
}

impl<'a> Recorder<'a> {
    /// Without a file it only measures.
    pub fn new(home: &'a Dir, out: Option<File>, stop: &'a AtomicBool, tell: Tell<'a>) -> Self {
        Self {
            home,
            out: out.map(BufWriter::new),
            at: 0,
            stop,
            tell,
            names: HashMap::new(),
            shared: 0,
            files: 0,
            bytes: 0,
        }
    }

    pub fn finish(self) -> io::Result<()> {
        match self.out {
            Some(mut out) => out.flush(),
            None => Ok(()),
        }
    }

    pub fn add(&mut self, item: &Item) -> Result<Planned, Stay> {
        let (start, shared) = (self.at, self.shared);
        let mut sum = Sum::default();
        match self.record(item, &mut sum) {
            Ok(pieces) => {
                let mut item = item.clone();
                if item.unused_since.is_some() {
                    item.last_used = Some(sum.newest);
                }
                Ok(Planned {
                    item,
                    files: sum.files,
                    bytes: sum.bytes,
                    pieces,
                })
            }
            Err(stay) => {
                self.shared = shared;
                for file in sum.linked {
                    if let Some(n) = self.names.get_mut(&file) {
                        *n -= 1;
                    }
                }
                self.back_to(start).map_err(Stay::Broken)?;
                Err(stay)
            }
        }
    }

    fn back_to(&mut self, start: u64) -> io::Result<()> {
        self.at = start;
        if let Some(out) = &mut self.out {
            out.flush()?;
            out.get_ref().set_len(start)?;
            out.seek(SeekFrom::Start(start))?;
        }
        Ok(())
    }

    fn record(&mut self, item: &Item, sum: &mut Sum) -> Result<Vec<Piece>, Stay> {
        let mut pieces = vec![self.piece(&item.parent, &item.name, item.unused_since, sum)?];
        if let Some((parent, name)) = &item.note {
            pieces.push(self.piece(parent, name, None, sum)?);
        }
        Ok(pieces)
    }

    fn piece(
        &mut self,
        parent: &Path,
        file: &OsStr,
        unused_since: Option<i64>,
        sum: &mut Sum,
    ) -> Result<Piece, Stay> {
        let start = self.at;
        let refused = |e: io::Error| Stay::Why(reason(&e));
        let dir = self.home.descend(parent).map_err(refused)?;
        let above = dir.meta().map_err(refused)?;
        let file = name(file).map_err(refused)?;
        let meta = dir.meta_of(&file).map_err(refused)?;
        if meta.dev != above.dev {
            return Err(Stay::why("another drive starts here"));
        }
        self.tree(&dir, &file, &meta, unused_since, 0, sum)?;
        Ok(Piece {
            parent: parent.into(),
            above,
            start,
        })
    }

    fn tree(
        &mut self,
        dir: &Dir,
        file: &CStr,
        meta: &Meta,
        unused_since: Option<i64>,
        depth: usize,
        sum: &mut Sum,
    ) -> Result<(), Stay> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(Stay::Stopped);
        }
        let used = match meta.kind {
            // Looking into a folder counts as access, and this program looks.
            Kind::Folder => meta.modified_ns,
            _ => meta.modified_ns.max(meta.accessed_ns),
        };
        if unused_since.is_some_and(|limit| used > limit) {
            return Err(Stay::Fresh);
        }
        sum.newest = sum.newest.max(used);
        self.write(file, meta).map_err(Stay::Broken)?;
        if meta.kind != Kind::Folder {
            self.count_file(meta, sum);
            return Ok(());
        }
        if depth == DEEPEST {
            return Err(Stay::why("its folders are nested too deep"));
        }
        sum.bytes += meta.bytes;
        let refused = |_| Stay::why("no permission to look inside");
        let inside = dir.child(file).map_err(refused)?;
        let names = inside.names().map_err(refused)?;
        if holds_git(&inside, &names) {
            return Err(Stay::why("it contains a git folder"));
        }
        for Named { name, .. } in &names {
            let next = match inside.meta_of(name) {
                Ok(m) => m,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(refused(e)),
            };
            if next.dev != meta.dev {
                return Err(Stay::why("another drive starts inside"));
            }
            self.tree(&inside, name, &next, unused_since, depth + 1, sum)?;
        }
        self.put(&[LEAVE]).map_err(Stay::Broken)
    }

    fn count_file(&mut self, meta: &Meta, sum: &mut Sum) {
        sum.files += 1;
        self.files += 1;
        if meta.links > 1 {
            let file = (meta.dev, meta.ino);
            let seen = self.names.entry(file).or_default();
            *seen += 1;
            sum.linked.push(file);
            if *seen == 1 {
                self.shared += meta.bytes;
            }
            if *seen == meta.links {
                self.shared -= meta.bytes;
                sum.bytes += meta.bytes;
                self.bytes += meta.bytes;
            }
        } else {
            sum.bytes += meta.bytes;
            self.bytes += meta.bytes;
        }
        if self.files.is_multiple_of(256) {
            (self.tell)(self.files, self.bytes);
        }
    }

    fn write(&mut self, file: &CStr, meta: &Meta) -> io::Result<()> {
        if self.out.is_none() {
            return Ok(());
        }
        let file = file.to_bytes();
        let kind = match meta.kind {
            Kind::Folder => FOLDER,
            Kind::File => FILE,
            Kind::Link => LINK,
            Kind::Other => OTHER,
        };
        let len = u16::try_from(file.len()).map_err(io::Error::other)?;
        self.put(&[kind])?;
        self.put(&len.to_le_bytes())?;
        self.put(file)?;
        for n in [meta.ino, meta.len, meta.modified_ns as u64] {
            self.put(&n.to_le_bytes())?;
        }
        Ok(())
    }

    fn put(&mut self, bytes: &[u8]) -> io::Result<()> {
        if let Some(out) = &mut self.out {
            out.write_all(bytes)?;
            self.at += bytes.len() as u64;
        }
        Ok(())
    }
}

/// An empty `.git` file is only a marker that some caches use.
fn holds_git(dir: &Dir, names: &[Named]) -> bool {
    let has = |n: &CStr| names.iter().any(|x| x.name.as_c_str() == n);
    if has(c"HEAD") && has(c"objects") && has(c"refs") {
        return true;
    }
    has(c".git")
        && dir
            .meta_of(c".git")
            .map_or(true, |m| m.kind != Kind::File || m.len > 0)
}

const LEAVE: u8 = 0;
const FOLDER: u8 = 1;
const FILE: u8 = 2;
const LINK: u8 = 3;
const OTHER: u8 = 4;

enum Step {
    Enter(Line),
    File(Line),
    Leave,
}

struct Line {
    kind: Kind,
    name: CString,
    ino: u64,
    len: u64,
    modified_ns: i64,
}

fn step(list: &mut impl Read) -> io::Result<Step> {
    let mut kind = [0];
    list.read_exact(&mut kind)?;
    let kind = match kind[0] {
        LEAVE => return Ok(Step::Leave),
        FOLDER => Kind::Folder,
        FILE => Kind::File,
        LINK => Kind::Link,
        OTHER => Kind::Other,
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    let mut len = [0; 2];
    list.read_exact(&mut len)?;
    let mut file = vec![0; usize::from(u16::from_le_bytes(len))];
    list.read_exact(&mut file)?;
    let mut number = || {
        let mut n = [0; 8];
        list.read_exact(&mut n).map(|()| u64::from_le_bytes(n))
    };
    let line = Line {
        kind,
        name: CString::new(file)?,
        ino: number()?,
        len: number()?,
        modified_ns: number()? as i64,
    };
    Ok(if kind == Kind::Folder {
        Step::Enter(line)
    } else {
        Step::File(line)
    })
}

pub struct Remover<'a> {
    pub home: &'a Dir,
    pub list: BufReader<File>,
    pub stop: &'a AtomicBool,
    pub tell: Tell<'a>,
    pub files: u64,
    pub freed: u64,
    pub kept: Vec<Kept>,
    pub kept_total: u64,
}

struct Open {
    dir: Dir,
    line: Line,
    /// Nothing inside had to stay.
    whole: bool,
}

pub enum End {
    Gone,
    Stayed,
    Stopped,
}

const CHANGED: &str = "it changed since the dry run";

impl Remover<'_> {
    pub fn keep(&mut self, path: &Path, why: impl Into<String>) {
        self.kept_total += 1;
        if self.kept.len() < KEPT_NAMES {
            self.kept.push(Kept {
                path: shown(path),
                why: why.into(),
            });
        }
    }

    pub fn remove(&mut self, planned: &Planned) -> io::Result<End> {
        let item = &planned.item;
        for piece in &planned.pieces {
            let end = self.piece(item, piece)?;
            if !matches!(end, End::Gone) {
                return Ok(end);
            }
        }
        Ok(End::Gone)
    }

    fn piece(&mut self, item: &Item, piece: &Piece) -> io::Result<End> {
        let base = self.home.descend(&piece.parent);
        let base = base.and_then(|dir| Ok((dir.meta()?, dir)));
        let base = match base {
            Ok((now, dir)) if now.is_same(&piece.above) => dir,
            _ => {
                self.keep(&item.path(), "its folder was moved or replaced");
                return Ok(End::Stayed);
            }
        };
        if item.marker.is_some_and(|m| !base.has(m)) {
            self.keep(&item.path(), "the project file next to it is gone");
            return Ok(End::Stayed);
        }
        self.list.seek(SeekFrom::Start(piece.start))?;
        let mut open: Vec<Open> = Vec::new();
        // Folders entered inside one that stays.
        let mut passing = 0_usize;
        let mut whole = true;
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return Ok(End::Stopped);
            }
            let step = step(&mut self.list)?;
            let above = open.last().map_or(&base, |o| &o.dir);
            let stayed = match step {
                Step::Enter(_) if passing > 0 => {
                    passing += 1;
                    false
                }
                Step::File(_) if passing > 0 => false,
                Step::Leave if passing > 0 => {
                    passing -= 1;
                    false
                }
                Step::Enter(line) => match enter(above, &line, piece.above.dev) {
                    Ok(dir) => {
                        let whole = true;
                        open.push(Open { dir, line, whole });
                        false
                    }
                    Err(why) => {
                        passing = 1;
                        let path = below(&piece.parent, &open, &line.name);
                        self.report(&path, why)
                    }
                },
                Step::File(line) => match unlink(above, &line, piece.above.dev) {
                    Ok(freed) => {
                        self.files += 1;
                        self.freed += freed;
                        (self.tell)(self.files, self.freed);
                        false
                    }
                    Err(why) => {
                        let path = below(&piece.parent, &open, &line.name);
                        self.report(&path, why)
                    }
                },
                Step::Leave => {
                    let Some(done) = open.pop() else {
                        return Err(io::ErrorKind::InvalidData.into());
                    };
                    let above = open.last().map_or(&base, |o| &o.dir);
                    if !done.whole {
                        true
                    } else {
                        match leave(above, &done) {
                            Ok(freed) => {
                                self.freed += freed;
                                false
                            }
                            Err(why) => {
                                let path = below(&piece.parent, &open, &done.line.name);
                                self.report(&path, why)
                            }
                        }
                    }
                }
            };
            if stayed {
                match open.last_mut() {
                    Some(o) => o.whole = false,
                    None => whole = false,
                }
            }
            if open.is_empty() && passing == 0 {
                return Ok(if whole { End::Gone } else { End::Stayed });
            }
        }
    }

    /// True when something is still there.
    fn report(&mut self, path: &Path, why: Option<String>) -> bool {
        match why {
            Some(why) => {
                self.keep(path, why);
                true
            }
            None => false,
        }
    }
}

fn below(parent: &Path, open: &[Open], last: &CStr) -> PathBuf {
    let inside = open.iter().map(|o| o.line.name.as_c_str());
    let mut path = parent.to_path_buf();
    path.extend(
        inside
            .chain([last])
            .map(|n| OsStr::from_bytes(n.to_bytes())),
    );
    path
}

/// Why it stays, or `None` when somebody else removed it.
type Why = Option<String>;

fn why(e: &io::Error) -> Why {
    (e.kind() != io::ErrorKind::NotFound).then(|| match e.raw_os_error() {
        Some(libc::ELOOP | libc::ENOTDIR) => CHANGED.into(),
        _ => reason(e),
    })
}

fn enter(above: &Dir, line: &Line, dev: u64) -> Result<Dir, Why> {
    let dir = above.child(&line.name).map_err(|e| why(&e))?;
    let now = dir.meta().map_err(|e| why(&e))?;
    if (now.kind, now.dev, now.ino) == (line.kind, dev, line.ino) {
        Ok(dir)
    } else {
        Err(Some(CHANGED.into()))
    }
}

/// Returns the space it gave back.
fn unlink(above: &Dir, line: &Line, dev: u64) -> Result<u64, Why> {
    let now = above.meta_of(&line.name).map_err(|e| why(&e))?;
    let same = (now.kind, now.dev, now.ino) == (line.kind, dev, line.ino)
        && (now.len, now.modified_ns) == (line.len, line.modified_ns);
    if !same {
        return Err(Some(CHANGED.into()));
    }
    above.unlink(&line.name).map_err(|e| why(&e))?;
    Ok(if now.links == 1 { now.bytes } else { 0 })
}

fn leave(above: &Dir, done: &Open) -> Result<u64, Why> {
    let now = above.meta_of(&done.line.name).map_err(|e| why(&e))?;
    let held = done.dir.meta().map_err(|e| why(&e))?;
    if !now.is_same(&held) {
        return Err(Some(CHANGED.into()));
    }
    match above.remove_empty(&done.line.name) {
        Ok(()) => Ok(now.bytes),
        Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => {
            Err(Some("it holds new files since the dry run".into()))
        }
        Err(e) => Err(why(&e)),
    }
}

pub fn shown(path: &Path) -> String {
    format!("~/{}", path.display())
}
