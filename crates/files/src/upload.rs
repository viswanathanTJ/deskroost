//! Files that arrive in pieces from a browser. They get their name only when they are complete.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use deskroost_proto::ApiError;
use deskroost_proto::files::{FileId, OnClash, OpenFile, PIECE, Reply, encode};
use std::os::unix::fs::MetadataExt;

use crate::names::{show, why};
use crate::parts::Part;
use crate::place::{Failed, How, Tools};
use crate::sys;
use crate::tree::open_file;

const MOST_OPEN: usize = 32;
pub const ABANDONED: Duration = Duration::from_secs(10 * 60);
/// Written to the drive this often, so that the last step has little left to do.
const SYNC_EVERY: u64 = 32 << 20;

#[derive(Default)]
pub struct Uploads(Mutex<HashMap<u64, Arc<Mutex<Upload>>>>);

struct Upload {
    /// `None` once it has its name.
    part: Option<(Part, File)>,
    folder: PathBuf,
    name: OsString,
    size: u64,
    received: u64,
    synced: u64,
    touched: Instant,
    /// The final path. Kept for a while, because the answer may have been lost on its way.
    done: Option<String>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn bad(text: impl Into<String>) -> ApiError {
    ApiError::BadRequest(text.into())
}

impl Uploads {
    pub fn start(
        &self,
        tools: &Tools,
        folder: &Path,
        name: OsString,
        size: u64,
    ) -> Result<Reply, ApiError> {
        self.tidy(ABANDONED);
        let failed =
            |e: io::Error| bad(format!("cannot upload to “{}”: {}", show(folder), why(&e)));
        let folder = folder.canonicalize().map_err(failed)?;
        if name.len() > 255 {
            return Err(bad("the name is too long"));
        }
        if sys::free_space(&folder).map_err(failed)? < size {
            return Err(bad(format!(
                "there is not enough free space for “{}”",
                show(&name)
            )));
        }
        let open = lock(&self.0)
            .values()
            // A locked one is being written right now.
            .filter(|u| u.try_lock().map_or(true, |u| u.done.is_none()))
            .count();
        if open >= MOST_OPEN {
            return Err(ApiError::Unavailable("too many uploads are running".into()));
        }
        let part = tools.parts.claim(&folder).map_err(failed)?;
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(part.path())
            .map_err(failed)?;
        let exists = sys::exists(&folder.join(&name));
        let id = u64::from(rand::random::<u32>());
        let upload = Upload {
            part: Some((part, file)),
            folder,
            name,
            size,
            received: 0,
            synced: 0,
            touched: Instant::now(),
            done: None,
        };
        lock(&self.0).insert(id, Arc::new(Mutex::new(upload)));
        Ok(Reply::Upload { id, exists })
    }

    fn find(&self, id: u64) -> Result<Arc<Mutex<Upload>>, ApiError> {
        lock(&self.0)
            .get(&id)
            .cloned()
            .ok_or_else(|| ApiError::NotFound("this upload was stopped".into()))
    }

    pub fn write(&self, id: u64, offset: u64, data: &str) -> Result<u64, ApiError> {
        let data = STANDARD
            .decode(data)
            .map_err(|_| bad("the data is damaged"))?;
        let upload = self.find(id)?;
        let mut u = lock(&upload);
        u.touched = Instant::now();
        let end = offset.saturating_add(data.len() as u64);
        if offset > u.received || end > u.size {
            return Err(bad("a piece of the file is missing"));
        }
        // The same piece again, because its answer was lost.
        let known = (u.received - offset) as usize;
        let Some(new) = data.get(known..).filter(|d| !d.is_empty()) else {
            return Ok(u.received);
        };
        let sync = end - u.synced >= SYNC_EVERY;
        let Some((_, file)) = &u.part else {
            return Ok(u.received);
        };
        let failed = |e| {
            bad(format!(
                "“{}” cannot be written: {}",
                show(&u.name),
                why(&e)
            ))
        };
        file.write_all_at(new, u.received).map_err(failed)?;
        if sync {
            file.sync_data().map_err(failed)?;
            u.synced = end;
        }
        u.received = end;
        Ok(end)
    }

    pub fn finish(&self, tools: &Tools, id: u64, clash: OnClash) -> Result<Reply, ApiError> {
        if clash == OnClash::Skip {
            self.stop(id);
            return Ok(Reply::Done);
        }
        let upload = self.find(id)?;
        let mut u = lock(&upload);
        u.touched = Instant::now();
        if let Some(path) = &u.done {
            return Ok(Reply::Path(path.clone()));
        }
        if u.received != u.size {
            return Err(bad("the file is not complete yet"));
        }
        let Some((part, file)) = &u.part else {
            return Err(ApiError::Internal);
        };
        let failed = |e| {
            bad(format!(
                "“{}” cannot be written: {}",
                show(&u.name),
                why(&e)
            ))
        };
        file.sync_all().map_err(failed)?;
        let how = match clash {
            OnClash::Replace => How::Replace,
            OnClash::KeepBoth => How::Beside,
            _ => How::New,
        };
        let name = match tools.put(&part.path(), &u.folder, &u.name, false, how) {
            Ok(Some(name)) => name,
            Ok(None) => return Ok(Reply::Exists),
            Err(Failed::Because(why)) => return Err(bad(why)),
            Err(Failed::OtherDrive) => return Err(bad("the folder is now on another drive")),
        };
        let path = encode(u.folder.join(name));
        u.done = Some(path.clone());
        if let Some((part, _)) = u.part.take() {
            part.placed();
        }
        Ok(Reply::Path(path))
    }

    pub fn stop(&self, id: u64) {
        // Dropping it removes the file.
        lock(&self.0).remove(&id);
    }

    /// Ends uploads that nobody continued.
    pub fn tidy(&self, after: Duration) {
        let old: Vec<_> = {
            let mut all = lock(&self.0);
            let old: Vec<_> = all
                .iter()
                // A locked one is being written right now.
                .filter(|(_, u)| u.try_lock().is_ok_and(|u| u.touched.elapsed() >= after))
                .map(|(id, _)| *id)
                .collect();
            old.iter().filter_map(|id| all.remove(id)).collect()
        };
        drop(old);
    }
}

pub fn open(path: &Path) -> Result<OpenFile, ApiError> {
    let file = open_file(path, 0).map_err(|e| unreadable(path, &e))?;
    let meta = file.metadata().map_err(|e| unreadable(path, &e))?;
    Ok(OpenFile {
        name: show(path.file_name().unwrap_or_default()),
        size: meta.len(),
        file: FileId {
            device: meta.dev(),
            inode: meta.ino(),
        },
    })
}

pub fn read(path: &Path, id: FileId, offset: u64, len: u64) -> Result<String, ApiError> {
    let failed = |e: io::Error| unreadable(path, &e);
    let file = open_file(path, 0).map_err(failed)?;
    let meta = file.metadata().map_err(failed)?;
    let now = FileId {
        device: meta.dev(),
        inode: meta.ino(),
    };
    if now != id {
        return Err(bad(format!("“{}” was replaced meanwhile", show(path))));
    }
    let mut data = vec![0; len.min(PIECE) as usize];
    file.read_exact_at(&mut data, offset)
        .map_err(|e| match e.kind() {
            io::ErrorKind::UnexpectedEof => {
                bad(format!("“{}” became shorter meanwhile", show(path)))
            }
            _ => failed(e),
        })?;
    Ok(STANDARD.encode(data))
}

fn unreadable(path: &Path, e: &io::Error) -> ApiError {
    bad(format!(
        "“{}”: {}",
        show(path.file_name().unwrap_or_default()),
        why(e)
    ))
}
