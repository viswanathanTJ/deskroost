//! What is in a folder.

use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, UNIX_EPOCH};

use deskroost_proto::ApiError;
use deskroost_proto::files::{Entry, Folder, Kind, Sizes, encode};

use crate::guard::Item;
use crate::names::{show, why};
use crate::sys::{self, Dir};
use crate::tree::{self, Size};

const MOST_ENTRIES: usize = 200_000;
/// JSON of one answer. Answers must stay under 1 MB.
const PAGE: usize = 600_000;
/// How long the rest of a large folder is kept for `More`.
pub const KEPT_FOR: Duration = Duration::from_secs(60);
const MOST_KEPT: usize = 4;
const MEASURE_FOR: Duration = Duration::from_secs(4);

/// Large folders that somebody is reading in pages.
#[derive(Default)]
pub struct Lists {
    kept: Mutex<VecDeque<Kept>>,
}

struct Kept {
    id: u64,
    used: Instant,
    entries: Arc<Vec<Entry>>,
}

impl Lists {
    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<Kept>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn list(&self, path: &Path, trash: bool) -> Result<Folder, ApiError> {
        let failed = |e| ApiError::BadRequest(format!("“{}”: {}", show(path), why(&e)));
        let mut entries = Vec::new();
        let mut cut = false;
        let inside = match fs::read_dir(path) {
            // The trash appears with the first deleted item.
            Err(e) if trash && e.kind() == std::io::ErrorKind::NotFound => None,
            inside => Some(inside.map_err(failed)?),
        };
        for e in inside.into_iter().flatten() {
            if entries.len() == MOST_ENTRIES {
                cut = true;
                break;
            }
            let e = e.map_err(failed)?;
            entries.extend(entry(&e.path(), encode(e.file_name())));
        }
        let first = page(&entries);
        let mut folder = Folder {
            path: encode(path),
            id: 0,
            total: entries.len(),
            cut,
            writable: sys::writable(path),
            trash,
            entries: first,
        };
        if folder.entries.len() < folder.total {
            // Below 2^53, so a browser can hold it.
            folder.id = u64::from(rand::random::<u32>());
            let mut kept = self.lock();
            kept.push_back(Kept {
                id: folder.id,
                used: Instant::now(),
                entries: Arc::new(entries),
            });
            if kept.len() > MOST_KEPT {
                kept.pop_front();
            }
        }
        Ok(folder)
    }

    pub fn more(&self, id: u64, from: usize) -> Result<Vec<Entry>, ApiError> {
        let mut kept = self.lock();
        let gone = || ApiError::NotFound("the folder must be read again".into());
        let at = kept.iter().position(|k| k.id == id).ok_or_else(gone)?;
        kept[at].used = Instant::now();
        let all = kept[at].entries.clone();
        let next = page(all.get(from..).unwrap_or_default());
        if from + next.len() >= all.len() {
            kept.remove(at);
        }
        Ok(next)
    }

    pub fn tidy(&self) {
        self.lock().retain(|k| k.used.elapsed() < KEPT_FOR);
    }
}

/// `None` when it vanished meanwhile.
pub fn entry(path: &Path, name: String) -> Option<Entry> {
    let own = fs::symlink_metadata(path).ok()?;
    let link = own.is_symlink().then(|| fs::read_link(path).ok()).flatten();
    let target = if own.is_symlink() {
        fs::metadata(path).ok()
    } else {
        Some(own.clone())
    };
    let kind = match &target {
        None => Kind::Broken,
        Some(m) if m.is_dir() => Kind::Folder,
        Some(m) if m.is_file() => Kind::File,
        Some(_) => Kind::Other,
    };
    let meta = target.unwrap_or(own);
    let modified = meta.modified().ok()?;
    let modified = match modified.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_millis() as i64,
        Err(e) => -(e.duration().as_millis() as i64),
    };
    Some(Entry {
        name,
        kind,
        size: if meta.is_file() { meta.len() } else { 0 },
        modified,
        link: link.map(encode),
        writable: sys::writable(path),
    })
}

/// As many as fit into one answer, and at least one.
pub fn page(entries: &[Entry]) -> Vec<Entry> {
    let mut size = 0;
    entries
        .iter()
        .take_while(|e| {
            let first = size == 0;
            size += serde_json::to_string(e).map_or(0, |t| t.len() + 1);
            first || size <= PAGE
        })
        .cloned()
        .collect()
}

pub fn measure(paths: &[std::path::PathBuf]) -> Sizes {
    let end = Instant::now() + MEASURE_FOR;
    let mut complete = true;
    let each = paths
        .iter()
        .map(|path| {
            let item = Item::at(path).ok()?;
            let dir = Dir::open(&item.folder).ok()?;
            let mut size = Size::default();
            complete &= tree::measure(&dir, &item.name, &mut size, &|| Instant::now() < end);
            (size.items > 0).then_some(size.bytes)
        })
        .collect();
    Sizes { each, complete }
}
