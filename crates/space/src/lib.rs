//! What fills a drive, and cleaning it up.

mod busy;
mod clean;
mod find;
mod manual;
mod plan;
mod scan;
mod sys;
#[cfg(test)]
mod tests;

use std::fs::File;
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use deskroost_proto::space::{Folder, Reply, Req, Scan, State};
use deskroost_proto::{ApiError, Millis};
use tokio::sync::watch;
use tokio::task::spawn_blocking;

use clean::Cleaner;
use scan::Saved;

/// Older scans are deleted.
const SCANS: usize = 10;

pub struct SpaceConfig {
    pub home: PathBuf,
    /// A private folder that exists; this crate's own files start with `space`.
    pub data: PathBuf,
}

pub struct Space {
    home: PathBuf,
    data: PathBuf,
    state: watch::Sender<State>,
    /// Set to stop the running scan. `None` when nothing runs.
    scanning: Mutex<Option<Arc<AtomicBool>>>,
    cleaner: Cleaner,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> Millis {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_millis() as Millis)
}

fn unavailable(text: &str) -> ApiError {
    ApiError::Unavailable(text.into())
}

/// A reason in words for the person who asked.
fn reason(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::NotFound => "it does not exist any more".into(),
        io::ErrorKind::PermissionDenied => "no permission".into(),
        io::ErrorKind::StorageFull => "the drive is full".into(),
        io::ErrorKind::ResourceBusy => "it is in use".into(),
        io::ErrorKind::ReadOnlyFilesystem => "the drive is read-only".into(),
        _ => e.to_string(),
    }
}

impl Space {
    pub async fn start(cfg: SpaceConfig) -> anyhow::Result<Arc<Self>> {
        Ok(spawn_blocking(move || Self::open(cfg)).await??)
    }

    fn open(cfg: SpaceConfig) -> io::Result<Arc<Self>> {
        // Handles never follow links, so the way to the home folder must have none.
        let home = cfg.home.canonicalize()?;
        for name in std::fs::read_dir(&cfg.data)? {
            let path = name?.path();
            if path.extension().is_some_and(|e| e == "tmp") && is_ours(&path) {
                std::fs::remove_file(path)?;
            }
        }
        let state = watch::Sender::new(State {
            home: home.to_string_lossy().into_owned(),
            ..State::default()
        });
        let space = Self {
            cleaner: Cleaner::new(home.clone(), cfg.data.join("space-plan.tmp"), state.clone()),
            home,
            data: cfg.data,
            state,
            scanning: Mutex::new(None),
        };
        space.refresh_scans();
        Ok(Arc::new(space))
    }

    pub fn watch(&self) -> watch::Receiver<State> {
        self.state.subscribe()
    }

    pub async fn request(self: &Arc<Self>, req: Req) -> Result<Reply, ApiError> {
        let space = self.clone();
        let answer = spawn_blocking(move || space.answer(req)).await;
        answer.unwrap_or_else(|e| {
            tracing::error!("a request about disk space failed: {e}");
            Err(ApiError::Internal)
        })
    }

    fn answer(self: &Arc<Self>, req: Req) -> Result<Reply, ApiError> {
        match req {
            Req::State => return Ok(Reply::State(Box::new(self.state.borrow().clone()))),
            Req::Folder { path } => return Ok(Reply::Folder(self.folder(&self.place(path)?))),
            Req::Scan { path } => self.scan(self.place(path)?)?,
            Req::CancelScan => {
                if let Some(stop) = &*lock(&self.scanning) {
                    stop.store(true, Ordering::Relaxed);
                }
            }
            Req::Plan { id, from } => return self.cleaner.page(id, from).map(Reply::Plan),
            Req::Look { days } => self.cleaner.look(days)?,
            Req::DryRun { groups, days } => self.cleaner.dry_run(groups, days)?,
            Req::DropPlan => self.cleaner.drop_plan(),
            Req::Remove { id, skip } => self.cleaner.remove(id, skip)?,
            Req::CancelClean => self.cleaner.cancel(),
        }
        Ok(Reply::Done)
    }

    fn place(&self, path: Option<String>) -> Result<PathBuf, ApiError> {
        let Some(path) = path.map(PathBuf::from) else {
            return Ok(self.home.clone());
        };
        if !path.is_absolute() {
            return Err(ApiError::BadRequest(
                "Give the full path of a folder.".into(),
            ));
        }
        // A folder that is gone can still be in a scan.
        Ok(path.canonicalize().unwrap_or(path))
    }

    /// Saved scans, newest first.
    fn saved(&self) -> Vec<(PathBuf, Saved)> {
        let Ok(names) = std::fs::read_dir(&self.data) else {
            return Vec::new();
        };
        let paths = names.flatten().map(|n| n.path());
        let scans = paths.filter(|p| is_ours(p) && p.extension().is_some_and(|e| e == "scan"));
        let mut all: Vec<_> = scans
            .filter_map(|p| match Saved::open(&p) {
                Ok(s) => Some((p, s)),
                Err(e) => {
                    tracing::warn!("a saved scan cannot be read: {e}");
                    None
                }
            })
            .collect();
        all.sort_by_key(|(_, s)| std::cmp::Reverse(s.scanned().at));
        all
    }

    fn refresh_scans(&self) {
        let mut all = self.saved();
        for (path, _) in all.drain(SCANS.min(all.len())..) {
            if let Err(e) = std::fs::remove_file(path) {
                tracing::warn!("an old scan cannot be deleted: {e}");
            }
        }
        let scans = all.iter().map(|(_, s)| s.scanned().clone()).collect();
        self.state.send_modify(|s| s.scans = scans);
    }

    fn folder(&self, path: &Path) -> Option<Folder> {
        self.saved().into_iter().find_map(|(_, s)| {
            s.folder(path).unwrap_or_else(|e| {
                tracing::warn!("a saved scan cannot be read: {e}");
                None
            })
        })
    }

    fn scan(self: &Arc<Self>, root: PathBuf) -> Result<(), ApiError> {
        if !root.is_dir() {
            return Err(ApiError::BadRequest(
                "This is not a folder on this PC.".into(),
            ));
        }
        let mut scanning = lock(&self.scanning);
        if scanning.is_some() {
            return Err(unavailable(
                "Another scan is running. Wait for it or cancel it.",
            ));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let space = self.clone();
        let started = now();
        let running = Scan {
            root: root.to_string_lossy().into_owned(),
            started,
            files: 0,
            folders: 0,
            bytes: 0,
            expected: self.expected(&root),
        };
        let (flag, mark) = (stop.clone(), running.clone());
        let worker = move || {
            sys::low_priority();
            let result = space.run_scan(&root, started, &flag);
            space.refresh_scans();
            // Held until the state is right, so that the next scan cannot start in between.
            let mut scanning = lock(&space.scanning);
            *scanning = None;
            space.state.send_modify(|s| {
                s.scan = None;
                s.scan_error = result
                    .err()
                    .map(|e| format!("{} was not scanned: {}.", root.display(), reason(&e)));
            });
        };
        self.state.send_modify(|s| {
            s.scan = Some(Box::new(mark));
            s.scan_error = None;
        });
        let thread = std::thread::Builder::new().name("space-scan".into());
        if let Err(e) = thread.spawn(worker) {
            tracing::error!("cannot start a scan: {e}");
            self.state.send_modify(|s| s.scan = None);
            return Err(ApiError::Internal);
        }
        *scanning = Some(stop);
        Ok(())
    }

    fn run_scan(&self, root: &Path, started: Millis, stop: &AtomicBool) -> io::Result<()> {
        let part = self.data.join("space-scan.tmp");
        let mut file = BufWriter::new(File::create(&part)?);
        let done = scan::scan(root, &mut file, started, stop, |count| {
            self.state.send_modify(|s| {
                if let Some(scan) = &mut s.scan {
                    scan.files = count.files;
                    scan.folders = count.folders;
                    scan.bytes = count.bytes;
                }
            });
        });
        if let Ok(Some(_)) = done {
            file.get_ref().sync_all()?;
            return std::fs::rename(part, self.data.join(file_name(root)));
        }
        std::fs::remove_file(part).or_else(|e| match e.kind() {
            io::ErrorKind::NotFound => Ok(()),
            _ => Err(e),
        })?;
        done.map(drop)
    }

    fn expected(&self, root: &Path) -> Option<u64> {
        let dev = |p: &Path| sys::Dir::open(p).and_then(|d| d.meta()).map(|m| m.dev);
        let name = root.to_string_lossy();
        let before = self
            .state
            .borrow()
            .scans
            .iter()
            .find(|s| s.root == name)
            .map(|s| s.bytes);
        if before.is_some() {
            return before;
        }
        let whole_drive = match root.parent() {
            None => true,
            Some(above) => dev(above).ok()? != dev(root).ok()?,
        };
        whole_drive.then(|| sys::used(root).ok()).flatten()
    }
}

fn is_ours(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str());
    name.is_some_and(|n| n.starts_with("space-"))
}

/// One file per root. FNV-1a, because the name must stay the same in later versions.
fn file_name(root: &Path) -> String {
    let bytes = root.as_os_str().as_encoded_bytes();
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("space-{hash:016x}.scan")
}
