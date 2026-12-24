//! Copy, move and delete in the background, one thread per job.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use deskroost_proto::ApiError;
use deskroost_proto::files::{Job, JobKind, JobStatus, OnClash, State, encode};
use tokio::sync::{Notify, oneshot};

use crate::guard::Item;
use crate::names::why;
use crate::place::{Failed, How, Tools};
use crate::sys::{self, Dir};
use crate::tree::{self, Copy, Progress, Size, Stop};

const MOST_RUNNING: usize = 8;
const MOST_FINISHED: usize = 10;
const MOST_PROBLEMS: usize = 5;
/// A job without problems leaves the list by itself.
const SHOWN_FOR: Duration = Duration::from_secs(15);

pub struct Jobs {
    tools: Arc<Tools>,
    list: Mutex<Vec<Arc<Task>>>,
    next: AtomicU64,
    pub changed: Arc<Notify>,
}

struct Task {
    id: u64,
    kind: JobKind,
    paths: Vec<PathBuf>,
    to: Option<PathBuf>,
    progress: Progress,
    live: Mutex<Live>,
    /// The user answered or cancelled.
    wake: Condvar,
}

struct Live {
    status: JobStatus,
    bytes: bool,
    total: Option<u64>,
    problems: Vec<String>,
    failed: usize,
    answer: Option<(OnClash, bool)>,
    /// For every later clash.
    always: Option<OnClash>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Jobs {
    pub fn new(tools: Arc<Tools>) -> Self {
        // Numbers do not repeat after a restart, so a page never mixes two jobs up.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_millis() as u64);
        Self {
            tools,
            list: Mutex::default(),
            next: AtomicU64::new(now),
            changed: Arc::default(),
        }
    }

    pub fn state(&self) -> State {
        State {
            jobs: lock(&self.list).iter().map(|t| t.job()).collect(),
        }
    }

    /// The caller has checked that the paths may be changed.
    pub fn start(
        self: &Arc<Self>,
        kind: JobKind,
        paths: Vec<PathBuf>,
        to: Option<PathBuf>,
    ) -> Result<u64, ApiError> {
        let mut list = lock(&self.list);
        if list.iter().filter(|t| !t.ended()).count() >= MOST_RUNNING {
            return Err(ApiError::Unavailable(
                "too many things are running, wait until one has finished".into(),
            ));
        }
        let task = Arc::new(Task {
            id: self.next.fetch_add(1, Ordering::Relaxed),
            kind,
            paths,
            to,
            progress: Progress {
                changed: self.changed.clone(),
                ..Progress::default()
            },
            live: Mutex::new(Live {
                status: JobStatus::Counting,
                bytes: false,
                total: None,
                problems: Vec::new(),
                failed: 0,
                answer: None,
                always: None,
            }),
            wake: Condvar::new(),
        });
        let (ended, end) = oneshot::channel::<()>();
        let (work, tools) = (task.clone(), self.tools.clone());
        // Not a thread of the runtime: that would hold up the exit of DeskRoost until the job is done.
        std::thread::Builder::new()
            .name("files-job".into())
            .spawn(move || {
                let _ended = ended;
                work.run(&tools);
            })
            .map_err(|e| {
                tracing::error!("cannot start a file job: {e}");
                ApiError::Internal
            })?;
        let id = task.id;
        list.push(task.clone());
        let finished = list.iter().filter(|t| t.ended()).count();
        let mut extra = finished.saturating_sub(MOST_FINISHED);
        list.retain(|t| {
            !(extra > 0 && t.ended() && {
                extra -= 1;
                true
            })
        });
        drop(list);
        self.changed.notify_one();
        let jobs = Arc::downgrade(self);
        tokio::spawn(async move {
            let _ = end.await;
            if !task.ended() {
                task.problem("something went wrong inside DeskRoost".into());
                lock(&task.live).status = JobStatus::Done;
            }
            task.progress.changed.notify_one();
            if lock(&task.live).failed == 0 {
                tokio::time::sleep(SHOWN_FOR).await;
                if let Some(jobs) = jobs.upgrade() {
                    lock(&jobs.list).retain(|t| t.id != task.id);
                    jobs.changed.notify_one();
                }
            }
        });
        Ok(id)
    }

    fn find(&self, id: u64) -> Result<Arc<Task>, ApiError> {
        lock(&self.list)
            .iter()
            .find(|t| t.id == id)
            .cloned()
            .ok_or_else(|| ApiError::NotFound("this has already ended".into()))
    }

    pub fn answer(&self, id: u64, clash: OnClash, all: bool) -> Result<(), ApiError> {
        let task = self.find(id)?;
        let mut live = lock(&task.live);
        let JobStatus::Asking { only_beside, .. } = live.status else {
            return Err(ApiError::BadRequest(
                "this question was already answered".into(),
            ));
        };
        if clash == OnClash::Ask || (only_beside && clash == OnClash::Replace) {
            return Err(ApiError::BadRequest("this item cannot be replaced".into()));
        }
        live.answer = Some((clash, all));
        task.wake.notify_all();
        Ok(())
    }

    pub fn cancel(&self, id: u64) -> Result<(), ApiError> {
        let task = self.find(id)?;
        if task.ended() {
            lock(&self.list).retain(|t| t.id != id);
        } else {
            let _live = lock(&task.live);
            task.progress.cancelled.store(true, Ordering::Relaxed);
            task.wake.notify_all();
        }
        self.changed.notify_one();
        Ok(())
    }
}

impl Task {
    fn ended(&self) -> bool {
        matches!(
            lock(&self.live).status,
            JobStatus::Done | JobStatus::Cancelled
        )
    }

    fn job(&self) -> Job {
        let live = lock(&self.live);
        let first = self.paths.first().map(PathBuf::as_path);
        let done = self.progress.done.load(Ordering::Relaxed);
        Job {
            id: self.id,
            kind: self.kind,
            first: encode(first.and_then(Path::file_name).unwrap_or_default()),
            items: self.paths.len(),
            from: encode(first.and_then(Path::parent).unwrap_or(Path::new("/"))),
            to: self.to.as_ref().map(encode),
            bytes: live.bytes,
            done: live.total.map_or(done, |t| done.min(t)),
            total: live.total,
            status: live.status.clone(),
            problems: live.problems.clone(),
            failed: live.failed,
        }
    }

    fn set(&self, status: JobStatus) {
        lock(&self.live).status = status;
        self.progress.changed.notify_one();
    }

    fn problem(&self, text: String) {
        let mut live = lock(&self.live);
        live.failed += 1;
        if live.problems.len() < MOST_PROBLEMS {
            live.problems.push(text);
        }
    }

    fn run(&self, tools: &Tools) {
        let end = match self.work(tools) {
            Ok(()) => JobStatus::Done,
            Err(_) => JobStatus::Cancelled,
        };
        self.set(end);
    }

    /// `Err` only when cancelled.
    fn work(&self, tools: &Tools) -> Result<(), Stop> {
        let sizes = self.count()?;
        self.set(JobStatus::Running);
        let mut before = 0;
        for (path, size) in self.paths.iter().zip(sizes) {
            self.progress.go_on()?;
            let done = match (&self.to, self.kind) {
                (Some(to), JobKind::Copy) => self.transfer(tools, path, to, false),
                (Some(to), _) => self.transfer(tools, path, to, true),
                (None, JobKind::Trash) => tools.to_trash(path).map(|_| ()).map_err(Stop::Said),
                (None, _) => self.delete(tools, path),
            };
            if let Err(stop) = done {
                match stop.text() {
                    Some(text) => self.problem(text),
                    None => return Err(Stop::Cancelled),
                }
            }
            before += size;
            self.progress.done.store(before, Ordering::Relaxed);
            self.progress.changed.notify_one();
        }
        Ok(())
    }

    /// What each item adds to the progress.
    fn count(&self) -> Result<Vec<u64>, Stop> {
        let bytes = match (&self.to, self.kind) {
            (Some(_), JobKind::Copy) => true,
            (Some(to), _) => !self.same_drive(to),
            _ => false,
        };
        let look = bytes || self.kind == JobKind::Delete;
        let mut sizes = Vec::with_capacity(self.paths.len());
        for path in &self.paths {
            let mut size = Size::default();
            if look
                && let Ok(item) = Item::at(path)
                && let Ok(dir) = Dir::open(&item.folder)
            {
                tree::measure(&dir, &item.name, &mut size, &|| {
                    self.progress.go_on().is_ok()
                });
            }
            self.progress.go_on()?;
            sizes.push(if bytes { size.bytes } else { size.items.max(1) });
        }
        let mut live = lock(&self.live);
        live.bytes = bytes;
        live.total = Some(sizes.iter().sum());
        Ok(sizes)
    }

    fn same_drive(&self, to: &Path) -> bool {
        let Ok(mounts) = sys::mounts() else {
            return false;
        };
        let drive = |p: &Path| sys::mount_of(&mounts, &p.canonicalize().ok()?).map(|m| m.id);
        let target = drive(to);
        let mut folders: Vec<_> = self.paths.iter().filter_map(|p| p.parent()).collect();
        folders.dedup();
        folders.into_iter().all(|f| drive(f) == target)
    }

    fn delete(&self, tools: &Tools, path: &Path) -> Result<(), Stop> {
        let item = tools.guard.check(path).map_err(because)?;
        tree::remove(&Dir::open(&item.folder)?, &item.name, &self.progress)?;
        tools.trash.forget(&item);
        Ok(())
    }

    fn transfer(&self, tools: &Tools, path: &Path, to: &Path, moving: bool) -> Result<(), Stop> {
        let item = if moving {
            tools.guard.check(path).map_err(because)?
        } else {
            Item::at(path).map_err(because)?
        };
        let failed = |why: String| Stop::Failed(PathBuf::from(&item.name), why);
        let source = Dir::open(&item.folder)?;
        let meta = fs::symlink_metadata(source.at(&item.name)).map_err(|e| failed(why(&e)))?;
        let to = to
            .canonicalize()
            .map_err(|e| failed(format!("the target folder: {}", why(&e))))?;
        let is_folder = meta.is_dir();
        if is_folder && to.starts_with(item.path()) {
            return Err(failed("a folder cannot be put into itself".into()));
        }
        if moving && to == item.folder {
            return Err(failed("it is already in this folder".into()));
        }
        let clash = Clash {
            name: &item.name,
            source: &item,
            target: to.join(&item.name),
            of: (meta.dev(), meta.ino()),
        };
        // Asks before a long copy, not after it.
        let mut how = How::New;
        if sys::exists(&clash.target) {
            match self.ask(&clash)? {
                Some(answer) => how = answer,
                None => return Ok(()),
            }
        }
        if moving {
            match self.put(
                tools,
                &source.at(&item.name),
                &to,
                &clash,
                is_folder,
                &mut how,
            ) {
                Ok(_) => {
                    tools.trash.forget(&item);
                    return Ok(());
                }
                Err(Put::Stop(stop)) => return Err(stop),
                Err(Put::OtherDrive) => {}
            }
        }
        let part = tools.parts.claim(&to).map_err(|e| failed(why(&e)))?;
        let copy = Copy {
            progress: &self.progress,
            moving,
            left_out: AtomicU64::new(0),
        };
        copy.run(&source, &item.name, &part.folder, &part.name)?;
        if moving {
            part.folder.sync_drive().map_err(|e| failed(why(&e)))?;
        }
        if copy.left_out.load(Ordering::Relaxed) > 0 && !sys::exists(&part.path()) {
            return Err(failed("a pipe, socket or device cannot be copied".into()));
        }
        self.progress.go_on()?;
        let name = match self.put(tools, &part.path(), &to, &clash, is_folder, &mut how) {
            Ok(Some(name)) => name,
            Ok(None) => return Ok(()),
            Err(Put::Stop(stop)) => return Err(stop),
            Err(Put::OtherDrive) => {
                return Err(failed("the target folder is now on another drive".into()));
            }
        };
        part.placed();
        let left_out = copy.left_out.into_inner();
        if left_out > 0 {
            return Err(failed(format!(
                "copied, but without pipes, sockets and devices ({left_out})"
            )));
        }
        if moving {
            let kept = |why: &str| {
                failed(format!(
                    "it was copied, but {why}, so some of the original is still there"
                ))
            };
            match tree::remove_copied(&source, &item.name, &Dir::open(&to)?, &name) {
                Ok(true) => tools.trash.forget(&item),
                Ok(false) => return Err(kept("it changed meanwhile")),
                Err(Stop::Failed(_, why) | Stop::Said(why)) => return Err(kept(&why)),
                Err(Stop::Cancelled) => return Err(Stop::Cancelled),
            }
        }
        Ok(())
    }

    /// Asks again when the name was taken meanwhile. `None` when the item is skipped.
    fn put(
        &self,
        tools: &Tools,
        from: &Path,
        to: &Path,
        clash: &Clash,
        is_folder: bool,
        how: &mut How,
    ) -> Result<Option<std::ffi::OsString>, Put> {
        loop {
            match tools.put(from, to, clash.name, is_folder, *how) {
                Ok(Some(name)) => return Ok(Some(name)),
                Ok(None) => match self.ask(clash).map_err(Put::Stop)? {
                    Some(answer) => *how = answer,
                    None => return Ok(None),
                },
                Err(Failed::OtherDrive) => return Err(Put::OtherDrive),
                Err(Failed::Because(why)) => {
                    return Err(Put::Stop(Stop::Said(why)));
                }
            }
        }
    }

    /// `None` to skip the item.
    fn ask(&self, clash: &Clash) -> Result<Option<How>, Stop> {
        let there = fs::symlink_metadata(&clash.target).ok();
        // Replacing would take the source away before it was used.
        let only_beside = there
            .as_ref()
            .is_some_and(|m| (m.dev(), m.ino()) == clash.of)
            || clash.source.path().starts_with(&clash.target);
        let mut live = lock(&self.live);
        let answer = match live.always {
            Some(OnClash::Replace) if only_beside => None,
            known => known,
        };
        let answer = match answer {
            Some(answer) => answer,
            None => {
                live.status = JobStatus::Asking {
                    name: encode(clash.name),
                    folder: there.is_some_and(|m| m.is_dir()),
                    only_beside,
                };
                live.answer = None;
                self.progress.changed.notify_one();
                let answer = loop {
                    self.progress.go_on()?;
                    if let Some((answer, all)) = live.answer.take() {
                        if all {
                            live.always = Some(answer);
                        }
                        break answer;
                    }
                    live = self.wake.wait(live).unwrap_or_else(PoisonError::into_inner);
                };
                live.status = JobStatus::Running;
                self.progress.changed.notify_one();
                answer
            }
        };
        Ok(match answer {
            OnClash::Replace => Some(How::Replace),
            OnClash::KeepBoth => Some(How::Beside),
            OnClash::Ask | OnClash::Skip => None,
        })
    }
}

struct Clash<'a> {
    name: &'a OsStr,
    source: &'a Item,
    target: PathBuf,
    /// Device and inode of the source.
    of: (u64, u64),
}

enum Put {
    OtherDrive,
    Stop(Stop),
}

/// The text names the item already.
fn because(text: String) -> Stop {
    Stop::Said(text)
}
