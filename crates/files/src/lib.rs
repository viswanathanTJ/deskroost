//! The file manager: browse, change, upload and download.

mod guard;
mod http;
mod jobs;
mod list;
mod names;
mod parts;
mod place;
mod search;
mod sys;
#[cfg(test)]
mod tests;
mod trash;
mod tree;
mod upload;
mod view;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use deskroost_proto::ApiError;
use deskroost_proto::files::{JobKind, Places, Reply, Req, State, decode, decode_name, encode};
use tokio::sync::{Semaphore, oneshot, watch};

pub use http::routes;

use guard::{Guard, Item};
use jobs::Jobs;
use list::Lists;
use names::{show, why};
use place::Tools;
use search::Searches;
use trash::Trash;
use upload::Uploads;

/// `State` changes at most this often.
const PUSH_EVERY: Duration = Duration::from_millis(500);
/// Below the 15 s a request may take.
const ANSWER_WITHIN: Duration = Duration::from_secs(12);
const MOST_ITEMS: usize = 100_000;

pub struct FilesConfig {
    pub home: PathBuf,
    /// A private folder that exists; this crate's own files start with `files`.
    pub data: PathBuf,
}

pub struct Files {
    home: PathBuf,
    tools: Arc<Tools>,
    jobs: Arc<Jobs>,
    lists: Arc<Lists>,
    searches: Searches,
    uploads: Arc<Uploads>,
    /// Threads that read a drive. One that hangs keeps its place, so they cannot pile up.
    threads: Arc<Semaphore>,
    state: watch::Sender<State>,
}

impl Files {
    pub async fn start(cfg: FilesConfig) -> anyhow::Result<Arc<Self>> {
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| cfg.home.join(".local/share"));
        Self::with_trash(cfg, data_home.join("Trash"))
    }

    fn with_trash(cfg: FilesConfig, trash: PathBuf) -> anyhow::Result<Arc<Self>> {
        let tools = Arc::new(Tools {
            guard: Guard::new(&cfg.home),
            trash: Trash::new(trash),
            parts: parts::Parts::open(&cfg.data)?,
        });
        let files = Arc::new(Self {
            home: cfg.home,
            jobs: Arc::new(Jobs::new(tools.clone())),
            tools,
            lists: Arc::default(),
            searches: Searches::default(),
            uploads: Arc::default(),
            threads: Arc::new(Semaphore::new(24)),
            state: watch::Sender::new(State::default()),
        });
        tokio::spawn(push(Arc::downgrade(&files), files.jobs.changed.clone()));
        tokio::spawn(tidy(Arc::downgrade(&files)));
        Ok(files)
    }

    pub async fn request(&self, req: Req) -> Result<Reply, ApiError> {
        let tools = self.tools.clone();
        match req {
            Req::State => Ok(Reply::State(self.jobs.state())),
            Req::Places => {
                let home = encode(&self.home);
                self.run(move || {
                    let mounts = sys::mounts().unwrap_or_default();
                    let trash = tools.trash.folders(&mounts).iter().map(encode).collect();
                    Ok(Reply::Places(Places { home, trash }))
                })
                .await
            }
            Req::List { folder } => {
                let folder = folder.map_or_else(|| Ok(self.home.clone()), |f| path(&f))?;
                let lists = self.lists.clone();
                self.run(move || {
                    let mounts = sys::mounts().unwrap_or_default();
                    let trash = tools.trash.holds(&folder, &mounts);
                    lists.list(&folder, trash).map(Reply::Folder)
                })
                .await
            }
            Req::More { id, from } => self.lists.more(id, from).map(Reply::More),
            Req::Measure { paths } => {
                let paths = all(&paths)?;
                self.run(move || Ok(Reply::Sizes(list::measure(&paths))))
                    .await
            }
            Req::Search {
                folder,
                text,
                hidden,
            } => {
                if text.trim().is_empty() {
                    return Err(ApiError::BadRequest("type a name to search for".into()));
                }
                self.searches
                    .start(path(&folder)?, text.trim(), hidden)
                    .map(Reply::Id)
            }
            Req::Found { id, from } => self.searches.found(id, from).await.map(Reply::Found),
            Req::StopSearch { id } => {
                self.searches.stop(id);
                Ok(Reply::Done)
            }
            Req::NewFolder { folder, name } => {
                let new = path(&folder)?.join(file_name(&name)?);
                self.run(move || {
                    std::fs::create_dir(&new).map_err(|e| failed(&new, &e))?;
                    Ok(Reply::Path(encode(new)))
                })
                .await
            }
            Req::Rename { path: old, name } => {
                let (old, name) = (path(&old)?, file_name(&name)?);
                self.run(move || {
                    let item = tools.guard.check(&old).map_err(ApiError::BadRequest)?;
                    let new = old.with_file_name(&name);
                    sys::rename_new(&item.path(), &item.folder.join(&name))
                        .map_err(|e| failed(&new, &e))?;
                    tools.trash.forget(&item);
                    Ok(Reply::Path(encode(new)))
                })
                .await
            }
            Req::Copy { paths, to } => self.transfer(JobKind::Copy, &paths, &to).await,
            Req::Move { paths, to } => self.transfer(JobKind::Move, &paths, &to).await,
            Req::Delete { paths, permanent } => {
                let paths = all(&paths)?;
                let kind = if permanent {
                    JobKind::Delete
                } else {
                    JobKind::Trash
                };
                let paths = self
                    .run(move || {
                        tools.guard.check_all(&paths)?;
                        let mounts = sys::mounts().unwrap_or_default();
                        let folder = |p: &PathBuf| Item::at(p).map(|i| i.folder);
                        if !permanent && paths.first().and_then(|p| folder(p).ok()).is_some_and(|f| tools.trash.holds(&f, &mounts)) {
                            return Err(ApiError::BadRequest(
                                "this is already in the trash, so it can only be deleted permanently".into(),
                            ));
                        }
                        Ok(paths)
                    })
                    .await?;
                self.jobs.start(kind, paths, None).map(Reply::Id)
            }
            Req::Answer { job, clash, all } => {
                self.jobs.answer(job, clash, all).map(|()| Reply::Done)
            }
            Req::Cancel { job } => self.jobs.cancel(job).map(|()| Reply::Done),
            Req::Open { path: p } => {
                let p = path(&p)?;
                self.run(move || upload::open(&p).map(Reply::File)).await
            }
            Req::Read {
                path: p,
                file,
                offset,
                len,
            } => {
                let p = path(&p)?;
                self.run(move || upload::read(&p, file, offset, len).map(Reply::Data))
                    .await
            }
            Req::Upload { folder, name, size } => {
                let (folder, name) = (path(&folder)?, file_name(&name)?);
                let uploads = self.uploads.clone();
                self.run(move || uploads.start(&tools, &folder, name, size))
                    .await
            }
            Req::Write { id, offset, data } => {
                let uploads = self.uploads.clone();
                self.run(move || uploads.write(id, offset, &data).map(Reply::Received))
                    .await
            }
            Req::Finish { id, clash } => {
                let uploads = self.uploads.clone();
                self.run(move || uploads.finish(&tools, id, clash)).await
            }
            Req::StopUpload { id } => {
                let uploads = self.uploads.clone();
                self.run(move || {
                    uploads.stop(id);
                    Ok(Reply::Done)
                })
                .await
            }
        }
    }

    pub fn watch(&self) -> watch::Receiver<State> {
        self.state.subscribe()
    }

    async fn transfer(&self, kind: JobKind, paths: &[String], to: &str) -> Result<Reply, ApiError> {
        let (paths, to) = (all(paths)?, path(to)?);
        let tools = self.tools.clone();
        let (paths, to) = self
            .run(move || {
                if kind == JobKind::Move {
                    tools.guard.check_all(&paths)?;
                }
                let about = |what: &str| ApiError::BadRequest(format!("“{}”: {what}", show(&to)));
                if !to.is_dir() {
                    return Err(about("this folder does not exist"));
                }
                if !sys::writable(&to) {
                    return Err(about("you may not write to this folder"));
                }
                Ok((paths, to))
            })
            .await?;
        self.jobs.start(kind, paths, Some(to)).map(Reply::Id)
    }

    /// On a thread of its own: a broken network drive can hang for ever, and then neither the
    /// request nor the exit of DeskRoost may wait for it.
    async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
    ) -> Result<T, ApiError> {
        let place = self
            .threads
            .clone()
            .try_acquire_owned()
            .map_err(|_| ApiError::Unavailable("the drives of this PC are busy".into()))?;
        let (tx, rx) = oneshot::channel();
        std::thread::Builder::new()
            .name("files".into())
            .spawn(move || {
                let _place = place;
                let _ = tx.send(work());
            })
            .map_err(|e| {
                tracing::error!("cannot start a thread: {e}");
                ApiError::Internal
            })?;
        match tokio::time::timeout(ANSWER_WITHIN, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(ApiError::Internal),
            Err(_) => Err(ApiError::Unavailable(
                "the drive did not answer in time".into(),
            )),
        }
    }
}

async fn push(files: std::sync::Weak<Files>, changed: Arc<tokio::sync::Notify>) {
    loop {
        // Wakes up now and then to notice that `Files` is gone.
        let _ = tokio::time::timeout(Duration::from_secs(60), changed.notified()).await;
        let Some(files) = files.upgrade() else { return };
        let now = files.jobs.state();
        files.state.send_if_modified(|old| {
            let new = *old != now;
            *old = now;
            new
        });
        drop(files);
        tokio::time::sleep(PUSH_EVERY).await;
    }
}

async fn tidy(files: std::sync::Weak<Files>) {
    loop {
        tokio::time::sleep(list::KEPT_FOR).await;
        let Some(files) = files.upgrade() else { return };
        files.lists.tidy();
        let uploads = files.uploads.clone();
        let _ = files
            .run(move || {
                uploads.tidy(upload::ABANDONED);
                Ok(())
            })
            .await;
    }
}

fn path(text: &str) -> Result<PathBuf, ApiError> {
    decode(text).ok_or_else(|| ApiError::BadRequest("this is not a full path".into()))
}

fn all(paths: &[String]) -> Result<Vec<PathBuf>, ApiError> {
    if paths.is_empty() || paths.len() > MOST_ITEMS {
        return Err(ApiError::BadRequest(format!(
            "choose between 1 and {MOST_ITEMS} items"
        )));
    }
    paths.iter().map(|p| path(p)).collect()
}

fn file_name(name: &str) -> Result<std::ffi::OsString, ApiError> {
    decode_name(name).ok_or_else(|| {
        ApiError::BadRequest("a name cannot be empty, “.” or “..”, or contain “/”".into())
    })
}

fn failed(path: &Path, e: &std::io::Error) -> ApiError {
    ApiError::BadRequest(format!(
        "“{}”: {}",
        show(path.file_name().unwrap_or_default()),
        why(e)
    ))
}
