//! Walking folders: size, copy, delete. Links are handled as links and never followed.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File, FileTimes, Metadata, OpenOptions, Permissions};
use std::io::{self, Seek, SeekFrom};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use tokio::sync::Notify;

use crate::names::{show, why};
use crate::sys::{self, Dir};

/// Each level keeps up to two folders open.
const DEEPEST: usize = 200;
/// Bytes between two looks at whether the user cancelled.
const STEP: u64 = 8 << 20;

/// How far a job is, and whether it should go on.
#[derive(Default)]
pub struct Progress {
    pub cancelled: AtomicBool,
    pub done: AtomicU64,
    pub changed: std::sync::Arc<Notify>,
}

impl Progress {
    fn add(&self, n: u64) {
        self.done.fetch_add(n, Ordering::Relaxed);
        self.changed.notify_one();
    }

    pub fn go_on(&self) -> Result<(), Stop> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(Stop::Cancelled);
        }
        Ok(())
    }
}

#[derive(Debug)]
pub enum Stop {
    Cancelled,
    /// What went wrong, and where below the item.
    Failed(PathBuf, String),
    /// A whole sentence.
    Said(String),
}

impl From<io::Error> for Stop {
    fn from(e: io::Error) -> Self {
        Self::Failed(PathBuf::new(), why(&e))
    }
}

impl Stop {
    fn new(why: &str) -> Self {
        Self::Failed(PathBuf::new(), why.into())
    }

    fn within(self, name: &OsStr) -> Self {
        match self {
            Self::Failed(path, why) if path.as_os_str().is_empty() => {
                Self::Failed(name.into(), why)
            }
            Self::Failed(path, why) => Self::Failed(PathBuf::from(name).join(path), why),
            Self::Cancelled | Self::Said(_) => self,
        }
    }

    /// `None` for a cancelled job.
    pub fn text(self) -> Option<String> {
        match self {
            Self::Cancelled => None,
            Self::Failed(path, why) => Some(format!("“{}”: {why}", show(path))),
            Self::Said(text) => Some(text),
        }
    }
}

fn deep(depth: usize) -> Result<(), Stop> {
    if depth > DEEPEST {
        return Err(Stop::new("the folders are nested too deeply"));
    }
    Ok(())
}

#[derive(Default, Clone, Copy)]
pub struct Size {
    pub bytes: u64,
    pub items: u64,
}

/// Skips what it may not read. False when `go_on` ended it early.
pub fn measure(dir: &Dir, name: &OsStr, sum: &mut Size, go_on: &dyn Fn() -> bool) -> bool {
    measure_at(dir, name, sum, go_on, 0)
}

fn measure_at(
    dir: &Dir,
    name: &OsStr,
    sum: &mut Size,
    go_on: &dyn Fn() -> bool,
    depth: usize,
) -> bool {
    if !go_on() {
        return false;
    }
    let Ok(meta) = fs::symlink_metadata(dir.at(name)) else {
        return true;
    };
    sum.items += 1;
    if !meta.is_dir() {
        sum.bytes += meta.len();
        return true;
    }
    let names = dir.enter(name).and_then(|d| Ok((d.names()?, d)));
    let Ok((names, inner)) = names else {
        return true;
    };
    depth < DEEPEST
        && names
            .iter()
            .all(|n| measure_at(&inner, n, sum, go_on, depth + 1))
}

/// The source of a copy, and what is special when it is moved.
pub struct Copy<'a> {
    pub progress: &'a Progress,
    /// Then nothing may be left out, because the source goes away afterwards.
    pub moving: bool,
    /// Pipes, sockets and devices, which have no content to copy.
    pub left_out: AtomicU64,
}

impl Copy<'_> {
    /// `new` must not exist in `to`. After a failure it may be there in part.
    pub fn run(&self, from: &Dir, name: &OsStr, to: &Dir, new: &OsStr) -> Result<(), Stop> {
        self.at(from, name, to, new, 0).map_err(|e| e.within(name))
    }

    fn at(
        &self,
        from: &Dir,
        name: &OsStr,
        to: &Dir,
        new: &OsStr,
        depth: usize,
    ) -> Result<(), Stop> {
        self.progress.go_on()?;
        deep(depth)?;
        let (old, target) = (from.at(name), to.at(new));
        let meta = fs::symlink_metadata(&old)?;
        let kind = meta.file_type();
        if kind.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(&old)?, &target)?;
            self.progress.add(meta.len());
        } else if kind.is_dir() {
            let inner = from.enter(name)?;
            DirBuilder::new().mode(0o700).create(&target)?;
            let made = to.enter(new)?;
            for n in inner.names()? {
                self.at(&inner, &n, &made, &n, depth + 1)
                    .map_err(|e| e.within(&n))?;
            }
            finish(&File::open(made.path())?, &meta)?;
        } else if kind.is_file() {
            self.file(from, name, to, new)?;
        } else if self.moving {
            return Err(Stop::new(
                "a pipe, socket or device cannot be moved to another drive",
            ));
        } else {
            self.left_out.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }

    fn file(&self, from: &Dir, name: &OsStr, to: &Dir, new: &OsStr) -> Result<(), Stop> {
        let mut old = open_file(&from.at(name), libc::O_NOFOLLOW)?;
        let meta = old.metadata()?;
        let mut target = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(to.at(new))?;
        let len = meta.len();
        let mut at = 0;
        while let Some((start, end)) = sys::next_data(&old, at, len)? {
            self.progress.add(start - at);
            at = start;
            old.seek(SeekFrom::Start(at))?;
            target.seek(SeekFrom::Start(at))?;
            while at < end {
                self.progress.go_on()?;
                // Copies inside the kernel where the drives can, and shares the data on btrfs.
                let n = io::copy(&mut io::Read::take(&old, STEP.min(end - at)), &mut target)?;
                if n == 0 {
                    break;
                }
                at += n;
                self.progress.add(n);
            }
            if at < end {
                break;
            }
        }
        let after = old.metadata()?;
        if self.moving && (after.len() != len || after.modified()? != meta.modified()?) {
            return Err(Stop::new("it was changed while it was copied"));
        }
        let len = len.min(after.len());
        self.progress.add(len.saturating_sub(at));
        // A hole at the end was not written.
        target.set_len(len)?;
        finish(&target, &meta)?;
        Ok(())
    }
}

/// Mode and time last, because writing changes the one and may need more than the other.
fn finish(new: &File, old: &Metadata) -> io::Result<()> {
    let modified = old.modified()?;
    new.set_times(
        FileTimes::new()
            .set_modified(modified)
            .set_accessed(old.accessed()?),
    )?;
    match new.set_permissions(Permissions::from_mode(old.permissions().mode() & 0o7777)) {
        // Drives without modes, such as USB sticks.
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(()),
        done => done,
    }
}

/// Only a real file: opening a pipe would wait for somebody to write.
pub fn open_file(path: &std::path::Path, flags: i32) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY | flags)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("it is not a file"));
    }
    Ok(file)
}

/// Deletes for good. Stops at the first thing that cannot be deleted.
pub fn remove(dir: &Dir, name: &OsStr, progress: &Progress) -> Result<(), Stop> {
    remove_at(dir, name, progress, false, 0).map_err(|e| e.within(name))
}

/// Removes something DeskRoost made itself, also from folders that got a read-only mode.
pub fn discard(dir: &Dir, name: &OsStr) -> io::Result<()> {
    if !sys::exists(&dir.at(name)) {
        return Ok(());
    }
    match remove_at(dir, name, &Progress::default(), true, 0) {
        Ok(()) | Err(Stop::Cancelled) => Ok(()),
        Err(Stop::Failed(_, why) | Stop::Said(why)) => Err(io::Error::other(why)),
    }
}

fn remove_at(
    dir: &Dir,
    name: &OsStr,
    progress: &Progress,
    own: bool,
    depth: usize,
) -> Result<(), Stop> {
    progress.go_on()?;
    deep(depth)?;
    let path = dir.at(name);
    if fs::symlink_metadata(&path)?.is_dir() {
        let inner = dir.enter(name)?;
        if own {
            fs::set_permissions(inner.path(), Permissions::from_mode(0o700))?;
        }
        for n in inner.names()? {
            remove_at(&inner, &n, progress, own, depth + 1).map_err(|e| e.within(&n))?;
        }
        fs::remove_dir(&path)?;
    } else {
        fs::remove_file(&path)?;
    }
    progress.add(1);
    Ok(())
}

/// Deletes the source of a move, but only what is in the copy unchanged. False when something was
/// added or changed meanwhile and so was kept.
pub fn remove_copied(from: &Dir, name: &OsStr, to: &Dir, new: &OsStr) -> Result<bool, Stop> {
    let (old, copy) = (from.at(name), to.at(new));
    let meta = fs::symlink_metadata(&old)?;
    let Ok(twin) = fs::symlink_metadata(&copy) else {
        return Ok(false);
    };
    if meta.file_type() != twin.file_type() {
        return Ok(false);
    }
    if meta.is_dir() {
        let (inner, twin) = (from.enter(name)?, to.enter(new)?);
        let mut all = true;
        for n in inner.names()? {
            all &= remove_copied(&inner, &n, &twin, &n).map_err(|e| e.within(&n))?;
        }
        if all {
            fs::remove_dir(&old)?;
        }
        return Ok(all);
    }
    let same = if meta.is_symlink() {
        fs::read_link(&old)? == fs::read_link(&copy)?
    } else {
        meta.len() == twin.len() && close(meta.modified()?, twin.modified()?)
    };
    if same {
        fs::remove_file(&old)?;
    }
    Ok(same)
}

/// Some drives keep times only to two seconds.
fn close(a: SystemTime, b: SystemTime) -> bool {
    let apart = a.duration_since(b).or_else(|_| b.duration_since(a));
    apart.is_ok_and(|d| d <= Duration::from_secs(2))
}

pub fn free_name(dir: &Dir, name: &OsStr, folder: bool) -> Option<OsString> {
    (2..10_000)
        .map(|n| crate::names::beside(name, n, folder))
        .find(|n| !sys::exists(&dir.at(n)))
}
