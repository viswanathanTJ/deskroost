//! Finds live Claude Code chats, their state and pane, and counts tokens and limits per profile.
//! Claude's own files are only read.
//!
//! All calls are synchronous. `chats` reads `/proc` and `usage` queries SQLite, so async callers
//! should use `spawn_blocking`.

pub mod launch;
mod proc;
mod queue;
pub mod report;
mod session;
mod store;
pub mod talk;
mod tasks;
mod usage;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result};
use deskroost_proto::{Chat, ChatId, ChatState, Limits, Millis, PaneId, TmuxTree, UsageRow};
use rusqlite::Connection;
use tokio::sync::broadcast;

pub use proc::in_front;
use proc::{Claude, Scan};
use report::{HOOKS, HookReport, STATUS, StatusReport};
use session::{Job, Session};
use usage::{Pass, Scanner};

/// How quickly a hook report is noticed.
const REPORT_EVERY: Duration = Duration::from_millis(250);
/// How quickly a chat that started or ended without a report is noticed. Looking through all
/// processes is most of what this crate costs.
const PROCESS_EVERY: Duration = Duration::from_secs(5);
const USAGE_EVERY: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct ClaudeConfig {
    /// Holds the default profile, `.claude`. Processes with another `HOME` are ignored.
    pub home: PathBuf,
    pub extra_profiles: Vec<PathBuf>,
    /// Our own folder for hook and status-line reports.
    pub state_dir: PathBuf,
    pub db_path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// A chat appeared, ended or changed. Memory and tmux changes are not announced.
    Chats,
    Limits,
    Usage,
}

/// Chats that ended are only let go of when there are more than this many.
const MOST_QUEUES: usize = 50;

/// Dropping it stops the background work.
pub struct ClaudeMonitor {
    inner: Arc<Inner>,
    changes: broadcast::Sender<Change>,
    threads: Vec<(SyncSender<()>, JoinHandle<()>)>,
}

/// See [`ClaudeMonitor::launch`].
#[derive(Debug, Clone)]
pub struct Launch {
    /// For the shell.
    pub command: String,
    /// With the pid, names exactly this process.
    pub ticks: u64,
    pub started: Millis,
    /// How long the PC was on when it was started.
    pub after_boot: Duration,
    /// It went on with an earlier chat.
    pub reopened: bool,
}

/// How a chat came out of another one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Copied {
    /// With `/branch`: the same program, `by`, went on with the copy and left this chat.
    Branch { of: ChatId, by: u32 },
    /// With `/fork`: the copy runs in the background, and this chat goes on.
    Fork(ChatId),
}

struct Inner {
    cfg: ClaudeConfig,
    db: Mutex<Connection>,
    stopping: AtomicBool,
    last_pass: Mutex<Option<Pass>>,
    /// When each `.claude.json` that was read had changed. It is large and changes often.
    settings_seen: Mutex<HashMap<PathBuf, SystemTime>>,
    tasks_seen: Mutex<tasks::Seen>,
    /// What waits in chats that somebody looks at, by the Claude Code that runs them.
    queues: Mutex<HashMap<(u32, PathBuf), queue::Queue>>,
    /// The last prompt of chats that Claude Code itself does not tell it of, and how far each was read.
    prompts_seen: Mutex<HashMap<ChatId, (Option<Millis>, u64)>>,
}

impl ClaudeMonitor {
    pub fn start(mut cfg: ClaudeConfig) -> Result<Self> {
        cfg.home = fs::canonicalize(&cfg.home).context("finding the home folder")?;
        for kind in [HOOKS, STATUS] {
            report::private_dir(&cfg.state_dir.join(kind)).context("creating the state folder")?;
        }
        let mut db = store::open(&cfg.db_path)?;
        let home = &cfg.home;
        store::profile(&mut db, &home.join(".claude"), home)?;
        for dir in &cfg.extra_profiles {
            store::profile(&mut db, dir, home)?;
        }
        let scanner = Scanner::new(store::open(&cfg.db_path)?)?;
        let inner = Arc::new(Inner {
            cfg,
            db: Mutex::new(db),
            stopping: AtomicBool::new(false),
            last_pass: Mutex::new(None),
            settings_seen: Mutex::default(),
            tasks_seen: Mutex::default(),
            queues: Mutex::default(),
            prompts_seen: Mutex::default(),
        });
        // Profiles of running chats must be known before the first usage pass.
        inner.live()?;
        let mut monitor = Self {
            inner: inner.clone(),
            changes: broadcast::channel(16).0,
            threads: Vec::new(),
        };
        let (me, out) = (inner.clone(), monitor.changes.clone());
        monitor.spawn("claude-chats", move |stop| me.watch_chats(&out, stop))?;
        let out = monitor.changes.clone();
        monitor.spawn("claude-usage", move |stop| {
            inner.watch_usage(scanner, &out, stop)
        })?;
        Ok(monitor)
    }

    fn spawn(
        &mut self,
        name: &str,
        work: impl FnOnce(&mpsc::Receiver<()>) + Send + 'static,
    ) -> Result<()> {
        let (stop, stopped) = mpsc::sync_channel(0);
        let thread = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || work(&stopped))?;
        self.threads.push((stop, thread));
        Ok(())
    }

    /// As `chats`, but without their memory, which takes much longer to read.
    pub fn chats_only(&self, tree: &TmuxTree) -> Vec<Chat> {
        let found = self.inner.live();
        let found = found.and_then(|scan| self.inner.describe(&scan, tree));
        found.unwrap_or_default()
    }

    /// Every live chat now, oldest first. Two entries with one id mean it is open twice.
    pub fn chats(&self, tree: &TmuxTree) -> Vec<Chat> {
        let found = self.inner.live().and_then(|scan| {
            let mut chats = self.inner.describe(&scan, tree)?;
            for c in &mut chats {
                c.rss_bytes = scan.memory_with_children(c.pid);
            }
            Ok(chats)
        });
        found.unwrap_or_else(|e| {
            tracing::error!("listing chats failed: {e:#}");
            Vec::new()
        })
    }

    /// Whole hours that start before `to`, beginning with the hour `from` lies in.
    pub fn usage(&self, from: Millis, to: Millis) -> Vec<UsageRow> {
        store::usage(&self.inner.db(), from, to).unwrap_or_else(|e| {
            tracing::error!("reading usage failed: {e}");
            Vec::new()
        })
    }

    /// False until all chat files were read once, while totals are still too low.
    pub fn usage_complete(&self) -> bool {
        lock(&self.inner.last_pass).is_some()
    }

    pub fn limits(&self) -> Vec<Limits> {
        self.inner.limits()
    }

    /// The file Claude Code keeps a chat in, running or not.
    pub fn chat_file(&self, chat: &ChatId) -> Option<PathBuf> {
        let dirs = store::profiles(&self.inner.db()).ok()?;
        talk::file(dirs.iter().map(|(_, dir)| dir.as_path()), chat)
    }

    /// The file of the chat that this running one is a copy of. Claude Code writes the copy down with
    /// its first message.
    pub fn copied_from(&self, chat: &ChatId) -> Option<PathBuf> {
        let pid = self.running(chat)?.pid;
        let args = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        let fork_of = || self.inner.job(pid)?.fork_of.map(ChatId);
        self.chat_file(&talk::origin(&args).or_else(fork_of)?)
    }

    /// Whether a running chat is a copy of another one. `None` while that cannot be told yet.
    pub fn copied(&self, chat: &Chat) -> Option<Option<Copied>> {
        let id = chat.id.as_ref()?;
        let (dir, mut session) = self.inner.session(chat.pid)?;
        if session.session_id != id.0 {
            return None;
        }
        let mut by = chat.pid;
        if session.in_service() {
            let job = session.job(&dir)?;
            if let Some(of) = job.fork_of {
                return Some(Some(Copied::Fork(ChatId(of))));
            }
            // It may have been a branch before it went to the background.
            let scan = self.inner.live().ok()?;
            let mut all = scan.chats.iter();
            let left = all.find_map(|c| {
                let s = Session::read(&dir, &c.stat)?;
                (s.parked.as_ref() == Some(&job.id)).then_some((c.stat.pid, s))
            });
            let Some(left) = left else { return Some(None) };
            (by, session) = left;
        }
        let file = self.chat_file(&ChatId(session.session_id.clone()))?;
        let of = session.began(&file).then(|| talk::branch_of(&file));
        Some(of.flatten().map(|of| Copied::Branch { of, by }))
    }

    /// The chat that `branch` was made of, as it was left.
    pub fn left_for(&self, branch: &Chat, of: &ChatId) -> Option<Chat> {
        let file = self.chat_file(of)?;
        Some(Chat {
            id: Some(of.clone()),
            name: talk::name(&file),
            state: ChatState::Idle,
            state_since: Some(report::now()),
            prompted_at: self.inner.prompt_in_file(file.ancestors().nth(3)?, &of.0),
            background: false,
            running: 0,
            rss_bytes: 0,
            was: None,
            sleep: None,
            ..branch.clone()
        })
    }

    /// The line that shows a chat in a terminal, when it runs in the background.
    pub fn attach(&self, pid: u32) -> Option<String> {
        launch::attach(&[], &self.inner.job(pid)?.id).ok()
    }

    /// Whether Claude Code still has the chat in the background that a line from `attach` opens.
    pub fn is_kept(&self, line: &str) -> bool {
        let job = line.rsplit(' ').next().unwrap_or_default();
        let dirs = store::profiles(&self.inner.db()).unwrap_or_default();
        let mut files = dirs.iter().map(|(_, dir)| dir.join("jobs").join(job));
        !job.is_empty() && files.any(|f| f.join("state.json").exists())
    }

    /// Ends a chat in the background. Its service would start it again when it only ended. False when it is none, or that did
    /// not work.
    pub fn stop_in_service(&self, pid: u32, ticks: u64) -> bool {
        let done = || {
            proc::stat(pid).filter(|s| s.start == ticks)?;
            let job = self.inner.job(pid)?;
            let program = fs::read_link(format!("/proc/{pid}/exe")).ok()?;
            let mut stop = std::process::Command::new(program);
            let scan = self.inner.live().ok()?;
            let config_dir = scan.chats.iter().find(|c| c.stat.pid == pid);
            if let Some(dir) = config_dir.and_then(|c| c.config_dir.as_ref()) {
                stop.env("CLAUDE_CONFIG_DIR", dir);
            }
            let out = stop.args(["stop", &job.id]).output().ok()?;
            Some(out.status.success())
        };
        done().unwrap_or(false)
    }

    /// Where the Claude Code of this chat keeps its files. A new chat has no file yet.
    pub fn profile_dir(&self, chat: &ChatId) -> Option<PathBuf> {
        let chat = &main_chat(chat);
        // PROFILE/projects/FOLDER/CHAT.jsonl
        if let Some(file) = self.chat_file(chat) {
            return file.ancestors().nth(3).map(PathBuf::from);
        }
        let pid = self.running(chat)?.pid;
        let scan = self.inner.live().ok()?;
        let c = scan.chats.iter().find(|c| c.stat.pid == pid)?;
        Some(self.inner.profile_dir(c.config_dir.as_deref()))
    }

    /// The agent that the terminal of this chat shows instead of the chat itself.
    pub fn viewing(&self, chat: &ChatId, foot: &[String], text: &str) -> Option<ChatId> {
        let shown = talk::agents(foot).rows;
        // The first row is the chat itself.
        let agent = shown.iter().skip(1).find(|r| r.here)?;
        let file = self.chat_file(&main_chat(chat))?;
        // The list tells what the agent does at the moment, the title what it was started for.
        let name = agent.label.split("  ").next()?;
        let task = talk::title_above(text).map(|t| format!("{name}  {t}"));
        task.and_then(|t| talk::agent_chat(&file, &t))
            .or_else(|| talk::agent_chat(&file, &agent.label))
    }

    /// The commands that the Claude Code `pid` of this chat runs in the background.
    pub fn tasks(&self, chat: &ChatId, pid: u32) -> Vec<deskroost_proto::talk::Task> {
        let Some(file) = self.chat_file(&main_chat(chat)) else {
            return Vec::new();
        };
        let seen = self.inner.tasks_seen.lock();
        seen.unwrap_or_else(PoisonError::into_inner)
            .tasks(pid, &file)
    }

    /// What the user wrote in this chat and Claude has not read yet, the oldest first. Then all that was
    /// taken back since the Claude Code `pid` runs. `None` for an agent, which has no such list.
    pub fn waiting(&self, chat: &ChatId, pid: u32) -> Option<(Vec<String>, Vec<String>)> {
        if main_chat(chat) != *chat {
            return None;
        }
        let file = self.chat_file(chat)?;
        let since = tasks::started(pid)?;
        let mut all = lock(&self.inner.queues);
        if all.len() > MOST_QUEUES {
            all.retain(|(pid, _), _| Path::new(&format!("/proc/{pid}")).exists());
        }
        let queue = all.entry((pid, file.clone())).or_default();
        queue.read(&file, since).ok()?;
        Some((queue.waits(), queue.taken().to_vec()))
    }

    fn running(&self, chat: &ChatId) -> Option<Chat> {
        let mut chats = self.chats(&TmuxTree::default()).into_iter();
        chats.find(|c| c.id.as_ref() == Some(chat))
    }

    /// How to close the Claude Code `pid` of a chat and open it again as it is now. `shell` is the program that its terminal
    /// was opened with, `mode` its permission mode. Else why that cannot be done.
    pub fn launch(
        &self,
        pid: u32,
        chat: &ChatId,
        shell: u32,
        mode: &str,
    ) -> Result<Launch, &'static str> {
        let scan = self.inner.live().map_err(|_| "it cannot be found")?;
        let c = scan.chats.iter().find(|c| c.stat.pid == pid);
        let c = c.ok_or("it cannot be found")?;
        let started = tasks::started(pid).ok_or("it cannot be found")?;
        // In hundredths, as in `started`.
        let after_boot = Duration::from_millis(c.stat.start * 10);
        if let Some(job) = self.inner.job(pid) {
            let viewer = scan.viewer(&job.id, None);
            let viewer = viewer.filter(|v| scan.line(v.stat.pid).contains(&shell));
            let viewer = viewer.ok_or("it is open in Claude's own list of chats")?;
            // It keeps its mode and all else by itself.
            return Ok(Launch {
                command: launch::attach(&viewer.args, &job.id)?,
                ticks: c.stat.start,
                started,
                after_boot,
                reopened: false,
            });
        }
        if !scan.line(pid).contains(&shell) {
            return Err("its terminal cannot be found");
        }
        if !launch::same_settings(pid, shell) {
            return Err("it was started with settings of its own");
        }
        let reopened =
            |a: &String| a == "-r" || a == "-c" || a.starts_with("--resume") || a == "--continue";
        Ok(Launch {
            command: launch::command(&c.args, chat, Some(mode))?,
            ticks: c.stat.start,
            started,
            after_boot,
            reopened: c.args.iter().skip(1).any(reopened),
        })
    }

    /// Whether the chat wants to go on by itself later, which it forgets when it is closed. Also when nobody can tell.
    pub fn planned(&self, chat: &ChatId, since: Millis) -> bool {
        // Without a file nothing was said yet.
        let Some(file) = self.chat_file(chat) else {
            return false;
        };
        talk::planned(&file, since, report::now()).unwrap_or(true)
    }

    /// `None` for a chat whose Claude Code does not report its status line.
    pub fn status(&self, pid: u32) -> Option<deskroost_proto::talk::Status> {
        report::status_of(&self.inner.cfg.state_dir, pid)
    }

    pub fn chat_folders(&self) -> Vec<deskroost_proto::talk::Recent> {
        let dirs = store::profiles(&self.inner.db()).unwrap_or_default();
        talk::folders(dirs.iter().map(|(_, dir)| dir.as_path()))
    }

    /// Only of the usual profile: `claude` finds no others. An empty folder stands for all.
    pub fn earlier_chats(&self, folder: &str) -> Vec<deskroost_proto::talk::Earlier> {
        let dirs = store::profiles(&self.inner.db()).unwrap_or_default();
        let usual = dirs.iter().find(|(_, dir)| dir.ends_with(".claude"));
        usual.map_or(vec![], |(_, dir)| talk::earlier(dir, folder))
    }

    /// A receiver that falls behind should simply read everything again.
    pub fn changes(&self) -> broadcast::Receiver<Change> {
        self.changes.subscribe()
    }
}

impl Drop for ClaudeMonitor {
    fn drop(&mut self) {
        self.inner.stopping.store(true, Ordering::Relaxed);
        for (stop, thread) in self.threads.drain(..) {
            drop(stop);
            if thread.join().is_err() {
                tracing::error!("a Claude watcher had crashed");
            }
        }
    }
}

/// Without the agent that may stand behind it.
fn main_chat(chat: &ChatId) -> ChatId {
    ChatId(chat.0.split('/').next().unwrap_or_default().to_owned())
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// False when the monitor was dropped.
fn wait(stop: &mpsc::Receiver<()>, time: Duration) -> bool {
    stop.recv_timeout(time) == Err(RecvTimeoutError::Timeout)
}

/// Logs a failure once until it changes or goes away.
fn log_new(last: &mut Option<String>, result: Result<()>) {
    let error = result.err().map(|e| format!("{e:#}"));
    if let Some(e) = error.as_ref().filter(|e| last.as_ref() != Some(*e)) {
        tracing::error!("watching Claude failed: {e}");
    }
    *last = error;
}

impl Inner {
    fn db(&self) -> MutexGuard<'_, Connection> {
        lock(&self.db)
    }

    fn profile_dir(&self, config_dir: Option<&Path>) -> PathBuf {
        config_dir.map_or_else(|| self.cfg.home.join(".claude"), Path::to_owned)
    }

    fn report_path(&self, kind: &str, key: &str) -> PathBuf {
        self.cfg.state_dir.join(kind).join(format!("{key}.json"))
    }

    fn live(&self) -> Result<Scan> {
        let scan = Scan::new(&self.cfg.home)?;
        let mut db = self.db();
        for c in &scan.chats {
            let dir = self.profile_dir(c.config_dir.as_deref());
            store::profile(&mut db, &dir, &self.cfg.home)?;
        }
        Ok(scan)
    }

    /// Claude Code forgets when a chat was written to as soon as it closes. Its file still tells.
    fn prompt_in_file(&self, profile: &Path, chat: &str) -> Option<Millis> {
        let chat = ChatId(chat.to_owned());
        let file = talk::file(std::iter::once(profile), &chat)?;
        let mut seen = lock(&self.prompts_seen);
        let (before, read) = seen.get(&chat).copied().unwrap_or_default();
        if fs::metadata(&file).ok()?.len() == read {
            return before;
        }
        let (now, read) = talk::last_prompt(&file, read)
            .inspect_err(|e| tracing::debug!("a chat file cannot be read: {e}"))
            .ok()?;
        let last = now.or(before);
        seen.insert(chat, (last, read));
        last
    }

    /// What Claude Code notes about the process `pid`, and the profile that it belongs to.
    fn session(&self, pid: u32) -> Option<(PathBuf, Session)> {
        let scan = self.live().ok()?;
        let c = scan.chats.iter().find(|c| c.stat.pid == pid)?;
        let dir = self.profile_dir(c.config_dir.as_deref());
        let session = Session::read(&dir, &c.stat)?;
        Some((dir, session))
    }

    /// `None` when it does not run in the background.
    fn job(&self, pid: u32) -> Option<Job> {
        let (dir, session) = self.session(pid)?;
        session.job(&dir)
    }

    /// Everything but memory, which costs more to read.
    fn describe(&self, scan: &Scan, tree: &TmuxTree) -> Result<Vec<Chat>> {
        let mut found = Vec::new();
        for c in &scan.chats {
            let dir = self.profile_dir(c.config_dir.as_deref());
            let session = Session::read(&dir, &c.stat);
            let in_service = c.is_spare() || session.as_ref().is_some_and(Session::in_service);
            let job = session.as_ref().and_then(|s| s.job(&dir));
            if in_service && job.is_none() {
                continue;
            }
            let parked = session.as_ref().and_then(|s| s.parked.clone());
            let mut chat = self.describe_one(c, &dir, session, scan, tree)?;
            if let Some(job) = &job {
                // Its own terminal is one that nobody sees.
                let viewer = scan.viewer(&job.id, chat.name.as_deref());
                chat.pane = viewer.and_then(|v| pane_of(v, scan, tree, None));
            }
            let job = job.map(|j| j.id);
            found.push(Found { chat, job, parked });
        }
        Ok(seated(found, tree))
    }

    fn describe_one(
        &self,
        c: &Claude,
        dir: &Path,
        session: Option<Session>,
        scan: &Scan,
        tree: &TmuxTree,
    ) -> Result<Chat> {
        let (_, profile) = store::profile(&mut self.db(), dir, &self.cfg.home)?;
        let hook: Option<HookReport> = report::read(&self.report_path(HOOKS, &c.key()));
        let status: StatusReport =
            report::read(&self.report_path(STATUS, &c.key())).unwrap_or_default();
        // Hooks know more: Claude Code's own note does not tell what it waits for.
        let (state, since) = match (&hook, &session) {
            (Some(h), _) => (h.state(), Some(h.since)),
            (None, Some(s)) => (s.state(), s.since()),
            (None, None) => (ChatState::Unknown, None),
        };
        let background =
            state == ChatState::Idle && session.as_ref().is_some_and(Session::in_background);
        let prompted_at = session.as_ref().and_then(|s| {
            let before = || self.prompt_in_file(dir, &s.session_id);
            s.prompted_at.or_else(before).or(s.started_at)
        });
        let hook_model = hook.as_ref().map_or(0, |h| h.model_at);
        let pane = pane_of(c, scan, tree, hook.as_ref().and_then(|h| h.pane.as_deref()));
        let (id, cwd, model) = match hook {
            Some(h) => (h.session, h.cwd, h.model),
            None => match &session {
                Some(s) => (
                    Some(s.session_id.clone()),
                    Some(s.cwd.clone()),
                    s.model(dir),
                ),
                None => (status.session, None, None),
            },
        };
        let title = |id: &PaneId| session::name_in_title(title_of(tree, id)?);
        let name = session
            .and_then(|s| s.name())
            .or_else(|| pane.as_ref().and_then(title));
        Ok(Chat {
            id: id.map(ChatId),
            name,
            profile,
            pid: c.stat.pid,
            pane,
            cwd: cwd.or_else(|| c.cwd()).unwrap_or_default(),
            state,
            background,
            // On its screen, which only the terminal side sees.
            running: 0,
            state_since: since.filter(|_| state != ChatState::Unknown),
            prompted_at,
            model: if status.model_at >= hook_model {
                status.model.or(model)
            } else {
                model
            },
            rss_bytes: 0,
            detached: false,
            was: None,
            sleep: None,
        })
    }

    fn limits(&self) -> Vec<Limits> {
        store::limits(&self.db(), report::now()).unwrap_or_else(|e| {
            tracing::error!("reading limits failed: {e}");
            Vec::new()
        })
    }

    fn report_times(&self) -> [Option<SystemTime>; 3] {
        let [hooks, status] = [HOOKS, STATUS].map(|kind| {
            fs::metadata(self.cfg.state_dir.join(kind))
                .and_then(|m| m.modified())
                .ok()
        });
        [hooks, status, session::changed(&self.profile_dir(None))]
    }

    fn watch_chats(&self, out: &broadcast::Sender<Change>, stop: &mpsc::Receiver<()>) {
        let (mut chats, mut limits) = (Vec::new(), Vec::new());
        let mut seen = [None; 3];
        let mut last_scan: Option<Instant> = None;
        let mut failure = None;
        loop {
            let times = self.report_times();
            let due = last_scan.is_none_or(|t| t.elapsed() >= PROCESS_EVERY);
            if due || times != seen {
                seen = times;
                last_scan = Some(Instant::now());
                let done = self.store_reports().and_then(|()| {
                    let new = self.describe(&self.live()?, &TmuxTree::default())?;
                    if new != chats {
                        chats = new;
                        // Fails only when nobody listens.
                        let _ = out.send(Change::Chats);
                    }
                    Ok(())
                });
                log_new(&mut failure, done);
                let new = self.limits();
                if new != limits {
                    limits = new;
                    let _ = out.send(Change::Limits);
                }
            }
            if !wait(stop, REPORT_EVERY) {
                return;
            }
        }
    }

    /// Keeps limits in the database, then removes reports of processes that ended.
    fn store_reports(&self) -> Result<()> {
        let profiles = store::profiles(&self.db())?;
        for (id, dir) in profiles {
            // Only the usual folder has it beside itself.
            let beside = dir == self.cfg.home.join(".claude");
            let folder = if beside { &self.cfg.home } else { &dir };
            let file = folder.join(".claude.json");
            let Ok(changed) = fs::metadata(&file).and_then(|m| m.modified()) else {
                continue;
            };
            if lock(&self.settings_seen).insert(file.clone(), changed) != Some(changed)
                && let Some(kept) = session::kept_limits(&file)
            {
                store::store_limits(&self.db(), id, &kept)?;
            }
        }
        for kind in [STATUS, HOOKS] {
            for entry in fs::read_dir(self.cfg.state_dir.join(kind))?.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                let Some(key) = name.strip_suffix(".json") else {
                    let old = entry.metadata().and_then(|m| m.modified()).ok();
                    if old.is_some_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() > 60)) {
                        fs::remove_file(&path)?;
                    }
                    continue;
                };
                // Asked first: a report written by a process that ends now is read below.
                let alive = proc::key_alive(key);
                if kind == STATUS
                    && let Some(r) = report::read::<StatusReport>(&path)
                {
                    let mut db = self.db();
                    let dir = self.profile_dir(r.config_dir.as_deref());
                    let (id, _) = store::profile(&mut db, &dir, &self.cfg.home)?;
                    store::store_limits(&db, id, &r)?;
                }
                if !alive {
                    fs::remove_file(&path)?;
                }
            }
        }
        Ok(())
    }

    fn watch_usage(
        &self,
        mut scanner: Scanner,
        out: &broadcast::Sender<Change>,
        stop: &mpsc::Receiver<()>,
    ) {
        let mut failure = None;
        loop {
            let done = scanner
                .pass(&|| self.stopping.load(Ordering::Relaxed))
                .map(|pass| {
                    if self.stopping.load(Ordering::Relaxed) {
                        return;
                    }
                    let first = lock(&self.last_pass).replace(pass).is_none();
                    if first || pass.changed {
                        let _ = out.send(Change::Usage);
                    }
                });
            log_new(&mut failure, done);
            if !wait(stop, USAGE_EVERY) {
                return;
            }
        }
    }
}

struct Found {
    chat: Chat,
    /// It runs in the background.
    job: Option<String>,
    /// It went there, and its program shows such chats since.
    parked: Option<String>,
}

/// Gives a chat in the background the terminal that shows it. The program that it left there is no chat any more.
fn seated(mut found: Vec<Found>, tree: &TmuxTree) -> Vec<Chat> {
    let parked: Vec<Found> = found.extract_if(.., |f| f.parked.is_some()).collect();
    for left in parked {
        if let Some(f) = found.iter_mut().find(|f| f.job == left.parked) {
            f.chat.was = left.chat.id;
        }
        let Some(pane) = left.chat.pane else { continue };
        let title = title_of(tree, &pane).unwrap_or_default();
        if session::is_list(title) {
            continue;
        }
        let shown = session::name_in_title(title);
        let shown = shown.as_deref().unwrap_or(title.trim());
        // Any of them can be opened there, and two may have one name.
        let fits = |f: &Found| {
            let named = f.chat.name.as_deref().map(str::trim) == Some(shown);
            u8::from(named) * 2 + u8::from(f.job == left.parked)
        };
        let free = found
            .iter_mut()
            .filter(|f| f.job.is_some() && f.chat.pane.is_none() && fits(f) > 0);
        if let Some(f) = free.max_by_key(|f| fits(f)) {
            f.chat.pane = Some(pane);
        }
    }
    let done = |f: Found| Chat {
        detached: f.job.is_some() && f.chat.pane.is_none(),
        ..f.chat
    };
    found.into_iter().map(done).collect()
}

fn title_of<'a>(tree: &'a TmuxTree, id: &PaneId) -> Option<&'a str> {
    let windows = tree.sessions.iter().flat_map(|s| &s.windows);
    let mut panes = windows.flat_map(|w| &w.panes);
    panes.find(|p| p.id == *id).map(|p| p.title.as_str())
}

fn pane_of(c: &Claude, scan: &Scan, tree: &TmuxTree, reported: Option<&str>) -> Option<PaneId> {
    let panes = || {
        tree.sessions
            .iter()
            .flat_map(|s| &s.windows)
            .flat_map(|w| &w.panes)
    };
    let line = scan.line(c.stat.pid);
    let holder = line
        .iter()
        .find_map(|pid| panes().find(|p| p.pid == *pid))
        // The shell in between may have ended. The same pane id can exist on another tmux server, so
        // the terminal has to match too.
        .or_else(|| {
            let id = reported.or(c.env_pane.as_deref())?;
            panes().find(|p| p.id.0 == id && scan.tty(p.pid) == Some(c.stat.tty))
        })?;
    Some(holder.id.clone())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn kb(field: &str) -> u64 {
        let raw = fs::read_to_string("/proc/self/status").unwrap();
        let line = raw.lines().find_map(|l| l.strip_prefix(field)).unwrap();
        line.split_whitespace().next().unwrap().parse().unwrap()
    }

    fn cpu_ticks() -> u64 {
        let raw = fs::read_to_string("/proc/self/stat").unwrap();
        let f: Vec<&str> = raw.rsplit_once(')').unwrap().1.split_whitespace().collect();
        f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap()
    }

    /// Measures against a real home folder, read-only. Prints counts, model names and timings only.
    #[test]
    #[ignore]
    fn measure() {
        let out = PathBuf::from(std::env::var("MEASURE_OUT").unwrap());
        let began = Instant::now();
        let m = ClaudeMonitor::start(ClaudeConfig {
            home: std::env::var("MEASURE_HOME").unwrap().into(),
            extra_profiles: vec![],
            state_dir: out.join("state"),
            db_path: out.join("claude.db"),
        })
        .unwrap();
        let started = began.elapsed();
        let mut slowest = Duration::ZERO;
        while !m.usage_complete() {
            let t = Instant::now();
            m.usage(0, Millis::MAX);
            slowest = slowest.max(t.elapsed());
            std::thread::sleep(Duration::from_millis(100));
        }
        let pass = lock(&m.inner.last_pass).unwrap();
        println!(
            "start {started:?}, first pass {:?}, slowest query meanwhile {slowest:?}",
            began.elapsed()
        );
        println!(
            "{pass:?}, peak {} kB, now {} kB",
            kb("VmHWM:"),
            kb("VmRSS:")
        );
        let mut models = std::collections::BTreeMap::<String, [u64; 5]>::new();
        let rows = m.usage(0, Millis::MAX);
        for r in &rows {
            let t = r.tokens;
            let sum = models.entry(r.model.clone()).or_default();
            for (s, n) in
                sum.iter_mut()
                    .zip([t.replies, t.input, t.output, t.cache_read, t.cache_write])
            {
                *s += n;
            }
        }
        println!(
            "{} usage rows; per model: replies, input, output, cache read, cache write",
            rows.len()
        );
        for (model, sum) in models {
            println!("  {model}: {sum:?}");
        }
        let t = Instant::now();
        let chats = m.chats(&TmuxTree::default());
        println!(
            "{} live chats in {:?}, {} MB together",
            chats.len(),
            t.elapsed(),
            chats.iter().map(|c| c.rss_bytes).sum::<u64>() >> 20
        );
        let (ticks, t) = (cpu_ticks(), Instant::now());
        std::thread::sleep(Duration::from_secs(20));
        let used = (cpu_ticks() - ticks) as f64 / 100.0;
        println!(
            "idle CPU {:.2}% of one core, {} kB",
            used / t.elapsed().as_secs_f64() * 100.0,
            kb("VmRSS:")
        );
    }
}
