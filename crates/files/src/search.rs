//! Looking for names below a folder.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use deskroost_proto::ApiError;
use deskroost_proto::files::{Entry, Found, encode};
use tokio::sync::Notify;

use crate::list::{entry, page};
use crate::sys;

const MOST_HITS: usize = 1000;
const MOST_SEARCHES: usize = 8;
const ABANDONED: Duration = Duration::from_secs(10);
const WAIT: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Searches(Mutex<HashMap<u64, Arc<Search>>>);

struct Search {
    hits: Mutex<Vec<Entry>>,
    asked: Mutex<Instant>,
    looked_at: AtomicU64,
    stop: AtomicBool,
    cut: AtomicBool,
    done: AtomicBool,
    news: Notify,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Searches {
    pub fn start(&self, folder: PathBuf, text: &str, hidden: bool) -> Result<u64, ApiError> {
        let mut all = lock(&self.0);
        all.retain(|_, s| lock(&s.asked).elapsed() < ABANDONED);
        if all.len() >= MOST_SEARCHES {
            return Err(ApiError::Unavailable(
                "too many searches are running".into(),
            ));
        }
        let search = Arc::new(Search {
            hits: Mutex::default(),
            asked: Mutex::new(Instant::now()),
            looked_at: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            cut: AtomicBool::new(false),
            done: AtomicBool::new(false),
            news: Notify::new(),
        });
        let (work, text) = (search.clone(), text.to_lowercase());
        std::thread::Builder::new()
            .name("files-search".into())
            .spawn(move || {
                work.run(folder, &text, hidden);
                work.done.store(true, Ordering::Release);
                work.news.notify_one();
            })
            .map_err(|e| {
                tracing::error!("cannot start a search: {e}");
                ApiError::Internal
            })?;
        let id = u64::from(rand::random::<u32>());
        all.insert(id, search);
        Ok(id)
    }

    pub async fn found(&self, id: u64, from: usize) -> Result<Found, ApiError> {
        let search = lock(&self.0)
            .get(&id)
            .cloned()
            .ok_or_else(|| ApiError::NotFound("this search has ended".into()))?;
        *lock(&search.asked) = Instant::now();
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            // Before the hits, so that nothing found in between is missed.
            let done = search.done.load(Ordering::Acquire);
            let hits = page(lock(&search.hits).get(from..).unwrap_or_default());
            let late = tokio::time::Instant::now() >= deadline;
            if done || late || !hits.is_empty() {
                let done = done && from + hits.len() >= lock(&search.hits).len();
                if done {
                    lock(&self.0).remove(&id);
                }
                return Ok(Found {
                    hits,
                    looked_at: search.looked_at.load(Ordering::Relaxed),
                    done,
                    cut: search.cut.load(Ordering::Relaxed),
                });
            }
            let _ = tokio::time::timeout_at(deadline, search.news.notified()).await;
        }
    }

    pub fn stop(&self, id: u64) {
        if let Some(search) = lock(&self.0).remove(&id) {
            search.stop.store(true, Ordering::Relaxed);
        }
    }
}

impl Search {
    /// Level by level, so near things come first.
    fn run(&self, top: PathBuf, text: &str, hidden: bool) {
        let skip: Vec<_> = sys::mounts()
            .unwrap_or_default()
            .into_iter()
            .filter(|m| sys::is_virtual(&m.fs))
            .map(|m| m.point)
            .collect();
        let mut folders = VecDeque::from([top.clone()]);
        while let Some(folder) = folders.pop_front() {
            let Ok(inside) = fs::read_dir(&folder) else {
                continue;
            };
            for e in inside.flatten() {
                let looked = self.looked_at.fetch_add(1, Ordering::Relaxed);
                if self.stop.load(Ordering::Relaxed)
                    || (looked.is_multiple_of(1024) && lock(&self.asked).elapsed() > ABANDONED)
                {
                    return;
                }
                let name = e.file_name();
                if !hidden && name.as_encoded_bytes().starts_with(b".") {
                    continue;
                }
                let path = e.path();
                if name.to_string_lossy().to_lowercase().contains(text) {
                    let below = path.strip_prefix(&top).unwrap_or(&path);
                    let mut hits = lock(&self.hits);
                    if hits.len() == MOST_HITS {
                        self.cut.store(true, Ordering::Relaxed);
                        return;
                    }
                    hits.extend(entry(&path, encode(below)));
                    self.news.notify_one();
                }
                // Links are not followed, so no folder comes twice.
                if e.file_type().is_ok_and(|t| t.is_dir()) && !skip.contains(&path) {
                    folders.push_back(path);
                }
            }
        }
    }
}
