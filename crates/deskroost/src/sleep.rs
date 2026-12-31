//! Closes the Claude Code of chats that nobody uses, and opens it again with the next message. Their terminals stay, with only the
//! shell in them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use bytes::Bytes;
use deskroost_claude::launch::quoted;
use deskroost_claude::talk::{InputLine, input_line};
use deskroost_claude::{ClaudeMonitor, Copied, Launch, in_front, report};
use deskroost_metrics::{Metrics, end_process};
use deskroost_proto::sleep::{Reply, Req, Rules, Sleep, Slept, State};
use deskroost_proto::talk::{self as said, Seat};
use deskroost_proto::{
    ApiError, Chat, ChatId, ChatState, Millis, PaneId, PaneInput, PaneStream, TmuxPane,
    TmuxSessionId, TmuxTree,
};
use deskroost_tmux::TmuxServer;
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, mpsc};
use tokio::task::spawn_blocking;
use tokio::time::{Instant, sleep};

use crate::talk;

const LOOK_EVERY: Duration = Duration::from_secs(60);
const MINUTE: Millis = 60_000;
/// In percent. From here on memory is short.
const SHORT: f64 = 85.0;
/// Even then a chat that was just used is left alone.
const NOT_BEFORE: Millis = 15 * MINUTE;
/// A page says every minute which chats have an unsent text.
const DRAFT_LASTS: Millis = 5 * MINUTE / 2;
/// Chats that were started this soon after the PC were opened by a program, not by the user.
const AFTER_BOOT: Duration = Duration::from_secs(15 * 60);
/// They read their old messages first.
const SETTLED: Millis = MINUTE;
/// So many at a time, as each of them ends dozens of programs.
const AT_ONCE: usize = 4;
/// Below the time after which the page gives up.
const CLOSE_WITHIN: Duration = Duration::from_secs(8);
const CLOSE_AT_LAST: Duration = Duration::from_secs(60);
const OPEN_WITHIN: Duration = Duration::from_secs(60);
/// Claude may ask first whether to go on from a summary.
const ANSWER_WITHIN: Duration = Duration::from_secs(10 * 60);
const LOOK: Duration = Duration::from_millis(250);

const SHELL_WITHIN: Duration = Duration::from_secs(5);
/// What tells of a new chat may still be on its way.
const LOOK_AGAIN: Duration = Duration::from_secs(4);
const MOST_COPIES: usize = 200;

/// A chat whose Claude Code was closed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Nap {
    /// As it was then.
    chat: Chat,
    since: Millis,
    freed: u64,
    /// Opens it again.
    command: String,
    /// Where the shell was.
    folder: String,
    /// The program that its terminal was opened with.
    shell: u32,
    place: Spot,
    /// See [`TmuxServer::run_of_server`].
    server: String,
    /// See [`Sleep::branched`].
    #[serde(default)]
    branched: bool,
}

/// Finds the terminal again after a restart of the PC, when tmux gives new ids.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Spot {
    session: String,
    window: u32,
    pane: usize,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    rules: Rules,
    naps: Vec<Nap>,
    /// The user wants them awake.
    keep: Vec<ChatId>,
    /// Branches and forks whose other chat has got its tab. It does not come back when the user closes it.
    copies: Vec<ChatId>,
    /// Chats in the background, as they will sleep: Claude Code closes them by itself after a while.
    service: Vec<Nap>,
}

#[derive(Default)]
struct Waking {
    say: Vec<(String, Vec<String>)>,
    trouble: Option<String>,
}

#[derive(Default)]
struct Now {
    kept: Kept,
    waking: HashMap<ChatId, Waking>,
    /// Told to end, but perhaps still there.
    closing: HashSet<ChatId>,
    /// When somebody last looked at a chat.
    looked: HashMap<ChatId, Millis>,
    drafts: HashMap<ChatId, Millis>,
    /// Chats that were looked at for being a copy. With a time: look again then.
    checked: HashMap<ChatId, Option<Instant>>,
    /// Each one lives as long as somebody sees the terminal.
    views: HashMap<PaneId, Vec<mpsc::WeakSender<PaneInput>>>,
}

pub struct Naps {
    tmux: TmuxServer,
    claude: Arc<ClaudeMonitor>,
    metrics: Arc<Metrics>,
    file: PathBuf,
    now: Mutex<Now>,
    pub changed: Notify,
}

impl Naps {
    pub fn start(
        tmux: TmuxServer,
        claude: Arc<ClaudeMonitor>,
        metrics: Arc<Metrics>,
        data: &Path,
    ) -> Arc<Self> {
        let file = data.join("sleep.json");
        let kept = match std::fs::read(&file) {
            Ok(raw) => serde_json::from_slice(&raw).unwrap_or_else(|e| {
                tracing::error!("cannot read {}: {e}", file.display());
                // Never written over: it knows the sleeping chats.
                let _ = std::fs::rename(&file, file.with_extension("unreadable"));
                Kept::default()
            }),
            Err(_) => Kept::default(),
        };
        let naps = Arc::new(Self {
            tmux,
            claude,
            metrics,
            file,
            now: Mutex::new(Now {
                kept,
                ..Now::default()
            }),
            changed: Notify::new(),
        });
        tokio::spawn(rounds(Arc::downgrade(&naps)));
        naps
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Under the lock, so that an older state never replaces a newer one.
    fn save(&self, now: &Now) {
        let new = self.file.with_extension("new");
        let done = serde_json::to_vec_pretty(&now.kept)
            .map_err(std::io::Error::other)
            .and_then(|raw| std::fs::write(&new, raw))
            .and_then(|()| std::fs::rename(&new, &self.file));
        if let Err(e) = done {
            tracing::error!("cannot keep which chats sleep: {e}");
        }
    }

    pub async fn answer(self: &Arc<Self>, req: Req) -> Result<Reply, ApiError> {
        match req {
            Req::Rules => return Ok(Reply::Rules(self.now().kept.rules.clone())),
            Req::SetRules { rules } => {
                if !(5..=7 * 24 * 60).contains(&rules.after_minutes) {
                    return Err(ApiError::BadRequest("minutes".into()));
                }
                let mut now = self.now();
                now.kept.rules = rules;
                self.save(&now);
            }
            Req::Sleep { chats } => {
                let all = self.live().await?;
                let some: Vec<Chat> = all
                    .into_iter()
                    .filter(|c| c.id.as_ref().is_some_and(|id| chats.contains(id)))
                    .collect();
                return Ok(Reply::Slept(self.close(some).await));
            }
            Req::Wake {
                chat,
                text,
                pictures,
                ..
            } => {
                let empty = text.trim().is_empty() && pictures.is_empty();
                self.wake(chat, (!empty).then_some((text, pictures)))?;
            }
            Req::Keep { chat, on } => {
                let asleep = {
                    let mut now = self.now();
                    now.kept.keep.retain(|c| *c != chat);
                    if on {
                        now.kept.keep.push(chat.clone());
                    }
                    self.save(&now);
                    now.kept.nap(&chat).is_some()
                };
                if on && asleep {
                    self.wake(chat, None)?;
                }
            }
            Req::Drafts { chats } => {
                let at = report::now();
                let mut now = self.now();
                now.drafts.retain(|_, t| at - *t < DRAFT_LASTS);
                now.drafts.extend(chats.into_iter().map(|c| (c, at)));
                return Ok(Reply::Done);
            }
            Req::Forget { chat } => {
                let mut now = self.now();
                now.waking.remove(&chat);
                now.kept.naps.retain(|n| n.chat.id.as_ref() != Some(&chat));
                self.save(&now);
            }
        }
        self.changed.notify_one();
        Ok(Reply::Done)
    }

    /// Notes what a request says about the use of a chat. `None`: it was a message to a sleeping one, which now wakes.
    pub async fn before(self: &Arc<Self>, req: said::Req) -> Result<Option<said::Req>, ApiError> {
        match req {
            said::Req::More { ref chat, .. } => {
                let main = chat.0.split('/').next().unwrap_or_default();
                let id = ChatId(main.to_owned());
                self.now().looked.insert(id, report::now());
                Ok(Some(req))
            }
            said::Req::Say {
                at,
                text,
                pictures,
                once,
            } => {
                let asleep = self.now().kept.naps.iter().find_map(|n| {
                    let here = n.chat.pane.as_ref() == Some(&at.pane) && n.chat.pid == at.pid;
                    n.chat.id.clone().filter(|_| here)
                });
                match asleep {
                    Some(chat) => self.wake(chat, Some((text, pictures))).map(|()| None),
                    None => Ok(Some(said::Req::Say {
                        at,
                        text,
                        pictures,
                        once,
                    })),
                }
            }
            _ => Ok(Some(req)),
        }
    }

    pub fn viewed(&self, pane: PaneId, stream: &PaneStream) {
        let mut now = self.now();
        now.views.retain(|_, all| {
            all.retain(|v| v.upgrade().is_some());
            !all.is_empty()
        });
        now.views
            .entry(pane)
            .or_default()
            .push(stream.input.downgrade());
    }

    /// Puts the sleeping chats among the running ones.
    pub fn add_to(&self, chats: &mut Vec<Chat>, tree: &TmuxTree) {
        let mut now = self.now();
        if now.settle(chats) {
            self.save(&now);
        }
        for c in chats.iter_mut() {
            let Some(id) = &c.id else { continue };
            let waking = now.waking.get(id);
            c.sleep = (c.pane.is_some() || waking.is_some()).then(|| Sleep {
                state: match waking {
                    Some(w) if w.trouble.is_none() => State::Waking,
                    _ => State::Awake,
                },
                keep: now.kept.keep.contains(id),
                trouble: waking.and_then(|w| w.trouble.clone()),
                ..Sleep::default()
            });
        }
        let mut used: HashSet<u32> = chats.iter().map(|c| c.pid).collect();
        for (n, nap) in now.kept.naps.iter().enumerate() {
            let Some(id) = &nap.chat.id else { continue };
            if chats.iter().any(|c| c.id.as_ref() == Some(id)) {
                continue;
            }
            let waking = now.waking.get(id);
            let trouble = waking.and_then(|w| w.trouble.clone());
            let mut chat = nap.chat.clone();
            if !used.insert(chat.pid) {
                // The page tells chats apart by it. After a restart of the PC the numbers come again, and a branch has the one
                // of its original.
                chat.pid = u32::MAX - u32::try_from(n).unwrap_or_default();
            }
            chat.pane = nap.pane(tree).map(|p| p.id.clone());
            chat.sleep = Some(Sleep {
                state: match (waking, &trouble) {
                    (Some(_), None) => State::Waking,
                    _ => State::Asleep,
                },
                since: Some(nap.since),
                freed: nap.freed,
                keep: now.kept.keep.contains(id),
                trouble,
                branched: nap.branched,
            });
            chats.push(chat);
        }
    }

    async fn live(&self) -> Result<Vec<Chat>, ApiError> {
        let (claude, tree) = (self.claude.clone(), self.tmux.tree());
        let mut chats = blocking(move || claude.chats(&tree)).await?;
        talk::count_running(&self.tmux, &self.claude, &mut chats).await;
        Ok(chats)
    }

    /// Without what each has at work and in memory.
    async fn list(&self) -> Result<Vec<Chat>, ApiError> {
        let (claude, tree) = (self.claude.clone(), self.tmux.tree());
        blocking(move || claude.chats_only(&tree)).await
    }

    // ------------------------------------------------------------ to sleep

    async fn close(self: &Arc<Self>, chats: Vec<Chat>) -> Slept {
        let mut out = Slept::default();
        for some in chats.chunks(AT_ONCE) {
            for (c, done) in some
                .iter()
                .zip(join_all(some.iter().map(|c| self.close_one(c))).await)
            {
                match done {
                    Ok(id) => {
                        out.freed += c.rss_bytes;
                        out.chats.push(id);
                    }
                    Err(why) => out.why.push(format!("{}: {why}", called(c))),
                }
            }
        }
        self.changed.notify_one();
        out
    }

    async fn close_one(self: &Arc<Self>, c: &Chat) -> Result<ChatId, String> {
        busy(c).map_or(Ok(()), |why| Err(why.to_owned()))?;
        let tree = self.tmux.tree();
        let (id, pane) =
            c.id.as_ref()
                .zip(c.pane.as_ref())
                .ok_or("it runs outside tmux")?;
        let (place, at) = spots(&tree)
            .into_iter()
            .find(|(_, p)| p.id == *pane)
            .ok_or("its terminal cannot be found")?;
        if c.pid == at.pid {
            return Err("its tab would close with it".into());
        }
        if !in_front(c.pid) {
            return Err("it is not in front in its terminal".into());
        }
        let server = self.tmux.run_of_server().await.map_err(|e| e.to_string())?;
        let screen = self.tmux.screen(pane).await.map_err(|e| e.to_string())?;
        let mode = match input_line(&screen) {
            None => return Err("its input line is not in view".into()),
            Some(InputLine { written: true, .. }) => {
                return Err("a text in its terminal is not sent yet".into());
            }
            // With another mode it might do more than it may now.
            Some(InputLine { mode: None, .. }) => {
                return Err("its permission mode is not in view".into());
            }
            Some(InputLine {
                mode: Some(mode), ..
            }) => mode,
        };
        let (claude, chat, pid, shell) = (self.claude.clone(), id.clone(), c.pid, at.pid);
        let look = move || {
            let launch: Launch = claude.launch(pid, &chat, shell, mode)?;
            if claude.planned(&chat, launch.started) {
                return Err("it has planned to go on by itself later");
            }
            Ok((launch, folder_of(shell)?))
        };
        let (launch, folder) = blocking(look).await.map_err(|e| e.to_string())??;
        let again = self.list().await.map_err(|e| e.to_string())?;
        let again = again.iter().find(|n| n.pid == c.pid && n.id == c.id);
        if let Some(why) = again.map_or(Some("it has just changed"), busy) {
            return Err(why.to_owned());
        }
        let nap = Nap {
            chat: Chat {
                state: ChatState::Idle,
                running: 0,
                rss_bytes: 0,
                detached: false,
                sleep: None,
                ..c.clone()
            },
            since: report::now(),
            freed: c.rss_bytes,
            command: launch.command,
            folder,
            shell,
            place,
            server,
            branched: false,
        };
        {
            // Written down first: whatever happens next, the chat is not lost.
            let mut now = self.now();
            now.waking.remove(id);
            now.closing.insert(id.clone());
            now.kept.naps.retain(|n| n.chat.id.as_ref() != Some(id));
            now.kept.naps.push(nap);
            self.save(&now);
        }
        // As when the user ends a program: Claude Code gets the time to end its helpers.
        let (pid, ticks) = (c.pid, launch.ticks);
        let told = blocking(move || end_process(pid, ticks, false, &[shell])).await;
        if let Err(e) = told.and_then(|done| done) {
            let mut now = self.now();
            now.closing.remove(id);
            now.kept.naps.retain(|n| n.chat.id.as_ref() != Some(id));
            self.save(&now);
            return Err(e.to_string());
        }
        if ended(pid, CLOSE_WITHIN).await {
            // What showed a chat of the background closes a moment later. Until then that one cannot be opened again.
            let start = Instant::now();
            while !in_front(shell) && start.elapsed() < SHELL_WITHIN {
                sleep(LOOK).await;
            }
            self.now().closing.remove(id);
            return Ok(id.clone());
        }
        // It may still end. When it does not, the list of what runs says so.
        let (naps, id) = (self.clone(), id.clone());
        tokio::spawn(async move {
            ended(pid, CLOSE_AT_LAST).await;
            naps.now().closing.remove(&id);
            naps.changed.notify_one();
        });
        Err("Claude takes long to close".into())
    }

    // ------------------------------------------------------------ awake again

    fn wake(
        self: &Arc<Self>,
        chat: ChatId,
        say: Option<(String, Vec<String>)>,
    ) -> Result<(), ApiError> {
        let mut now = self.now();
        now.looked.insert(chat.clone(), report::now());
        if let Some(w) = now.waking.get_mut(&chat).filter(|w| w.trouble.is_none()) {
            w.say.extend(say);
            return Ok(());
        }
        let nap = now.kept.nap(&chat).cloned();
        let in_service = |n: &Nap| n.chat.id.as_ref() == Some(&chat);
        if nap.is_none() && say.is_none() && !now.kept.service.iter().any(in_service) {
            return Ok(());
        }
        let waking = Waking {
            say: say.into_iter().collect(),
            trouble: None,
        };
        now.waking.insert(chat.clone(), waking);
        drop(now);
        self.changed.notify_one();
        let naps = self.clone();
        tokio::spawn(async move {
            let done = naps.rouse(&chat, nap).await;
            {
                let mut now = naps.now();
                match (done, now.waking.get_mut(&chat)) {
                    (Err(why), Some(w)) => {
                        w.say.clear();
                        w.trouble = Some(why);
                    }
                    _ => drop(now.waking.remove(&chat)),
                }
            }
            naps.changed.notify_one();
        });
        Ok(())
    }

    async fn rouse(&self, chat: &ChatId, nap: Option<Nap>) -> Result<(), String> {
        let told = |e: ApiError| e.to_string();
        let start = Instant::now();
        let mut opened = nap.is_none();
        let mut shown = false;
        let mut pane = None;
        loop {
            let chats = self.list().await.map_err(told)?;
            let here = |c: &&Chat| {
                c.id.as_ref() == Some(chat) || (c.id.is_none() && pane.is_some() && c.pane == pane)
            };
            let live = chats.iter().find(here).cloned();
            match (&live, &nap) {
                (None, Some(nap)) if !opened => {
                    pane = Some(self.open(nap).await.map_err(told)?);
                    opened = true;
                }
                (Some(c), _) if c.detached && !shown => {
                    self.show(c, None).await.map_err(told)?;
                    shown = true;
                }
                (None, _) if start.elapsed() > OPEN_WITHIN => {
                    return Err("Claude did not start. Look into its terminal".into());
                }
                _ => {}
            }
            if let Some(c) = live
                && c.id.is_some()
                && let Some(pane) = c.pane
                && input_line(&self.tmux.screen(&pane).await.map_err(told)?).is_some()
            {
                let Some((text, pictures)) = self.next_to_say(chat) else {
                    return Ok(());
                };
                let at = Seat { pane, pid: c.pid };
                let say = said::Req::Say {
                    at,
                    text,
                    pictures,
                    once: None,
                };
                talk::answer(&self.tmux, &self.claude, say)
                    .await
                    .map_err(told)?;
                continue;
            }
            if start.elapsed() > ANSWER_WITHIN {
                return Err("Claude did not get ready. Look into its terminal".into());
            }
            // A question stands there until somebody answers it.
            let long = start.elapsed() > OPEN_WITHIN;
            sleep(if long { LOOK * 4 } else { LOOK }).await;
        }
    }

    /// When nothing is left, the chat is awake: at once, so that no message comes in between.
    fn next_to_say(&self, chat: &ChatId) -> Option<(String, Vec<String>)> {
        let mut now = self.now();
        let waiting = now.waking.get_mut(chat).filter(|w| !w.say.is_empty());
        if let Some(w) = waiting {
            return Some(w.say.remove(0));
        }
        now.waking.remove(chat);
        None
    }

    /// Types the command into the shell where the chat was. Another program may run there by now.
    async fn open(&self, nap: &Nap) -> Result<PaneId, ApiError> {
        let tree = self.tmux.tree();
        let old = nap.pane(&tree);
        let mut line = nap.command.clone();
        let pane = match old {
            Some(p) if in_front(p.pid) => {
                if Path::new(&p.cwd) != Path::new(&nap.folder) {
                    let folder =
                        quoted(&nap.folder).map_err(|e| ApiError::Unavailable(e.into()))?;
                    line = format!("cd {folder} && {line}");
                }
                p.id.clone()
            }
            _ => {
                let beside = old.map(|p| &p.id);
                self.new_tab(&tree, beside, &nap.place.session, &nap.folder)
                    .await?
            }
        };
        if old.is_none_or(|p| p.id != pane) {
            self.moved_to(nap, &pane).await;
        }
        // What stands on the line already is wiped. A line that starts with a space is not kept in the history.
        let keys = Bytes::from(format!("\x15 {line}\r"));
        talk::send(&self.tmux, &pane, vec![(PaneInput::Bytes(keys), false)]).await?;
        Ok(pane)
    }

    /// In the session of the pane `beside`, else in the one of this name.
    async fn new_tab(
        &self,
        tree: &TmuxTree,
        beside: Option<&PaneId>,
        session: &str,
        folder: &str,
    ) -> Result<PaneId, ApiError> {
        let home = beside
            .and_then(|p| spot_of(tree, p))
            .and_then(|(id, _)| tree.sessions.iter().find(|s| s.id == id));
        let named = tree.sessions.iter().find(|s| s.name == session);
        let found = home.or(named).or(tree.sessions.first()).and_then(|s| {
            let pane = s.windows.last()?.panes.first()?;
            Some((&s.id, &pane.id))
        });
        match found {
            Some((session, pane)) => self.tmux.new_window(session, pane, Some(folder)).await,
            None => self.tmux.new_session(folder).await,
        }
    }

    // ------------------------------------------------------------ branches, forks and chats in the background

    /// After `/branch` and `/fork` there are two chats where one was, and only one of them has the terminal. The other one gets a
    /// tab too.
    pub async fn follow_copies(&self, chats: &[Chat]) {
        for c in chats {
            let Some(id) = &c.id else { continue };
            {
                let mut now = self.now();
                let done = match now.checked.get(id) {
                    Some(again) => again.is_none_or(|t| Instant::now() < t),
                    None => now.kept.copies.contains(id),
                };
                if done {
                    continue;
                }
                // Another look may come before this one is through.
                now.checked.insert(id.clone(), None);
            }
            let (claude, chat) = (self.claude.clone(), c.clone());
            let copied = blocking(move || claude.copied(&chat)).await;
            let done = match copied.ok().flatten() {
                None => Err("it does not tell yet".to_owned()),
                Some(None) => Ok(false),
                Some(Some(Copied::Branch { of, by })) => {
                    self.keep_original(c, &of, by, chats).await
                }
                Some(Some(Copied::Fork(of))) => self.show_fork(c, &of, chats).await,
            };
            let mut now = self.now();
            match done {
                Ok(true) => {
                    now.kept.copies.push(id.clone());
                    let old = now.kept.copies.len().saturating_sub(MOST_COPIES);
                    now.kept.copies.drain(..old);
                    self.save(&now);
                    self.changed.notify_one();
                }
                Ok(false) => {}
                Err(why) => {
                    tracing::debug!("not known whether a chat is a copy: {why}");
                    let again = Instant::now() + LOOK_AGAIN;
                    now.checked.insert(id.clone(), Some(again));
                }
            }
        }
    }

    /// It is not running any more, so it sleeps in its tab until somebody writes to it. False when that is not wanted here, and
    /// an error when it cannot be told yet.
    async fn keep_original(
        &self,
        branch: &Chat,
        of: &ChatId,
        by: u32,
        chats: &[Chat],
    ) -> Result<bool, String> {
        let runs = chats.iter().any(|c| c.id.as_ref() == Some(of));
        if runs || self.now().kept.nap(of).is_some() {
            return Ok(true);
        }
        let told = |e: ApiError| e.to_string();
        let tree = self.tmux.tree();
        let found = spots(&tree).into_iter();
        let Some((place, at)) = found
            .clone()
            .find(|(_, p)| Some(&p.id) == branch.pane.as_ref())
        else {
            // Outside tmux it cannot get a tab. One in the background may still be opened in a terminal.
            return match branch.detached {
                true => Err("no terminal shows it".into()),
                false => Ok(false),
            };
        };
        let screen = self.tmux.screen(&at.id).await.map_err(told)?;
        let mode = input_line(&screen).and_then(|l| l.mode);
        let mode = mode.ok_or("its permission mode is not in view")?;
        let (claude, chat, of, shell) = (self.claude.clone(), branch.clone(), of.clone(), at.pid);
        let look = move || {
            let left = claude
                .left_for(&chat, &of)
                .ok_or("its file cannot be found")?;
            let launch = claude.launch(by, &of, shell, mode)?;
            Ok::<_, &str>((left, launch.command, folder_of(shell)?))
        };
        let (mut chat, command, folder) = match blocking(look).await.map_err(told)? {
            Ok(found) => found,
            Err(why) => {
                tracing::info!("the original of a branch gets no tab: {why}");
                return Ok(true);
            }
        };
        let pane = self
            .new_tab(&tree, Some(&at.id), &place.session, &folder)
            .await
            .map_err(told)?;
        let shell = self.tmux.program_in(&pane).await.map_err(told)?;
        let server = self.tmux.run_of_server().await.map_err(told)?;
        chat.pane = Some(pane.clone());
        let line = format!(" {command}");
        let nap = Nap {
            chat,
            since: report::now(),
            freed: 0,
            command,
            folder,
            shell: shell.ok_or("its tab was closed")?,
            // The next look puts in its number.
            place,
            server,
            branched: true,
        };
        {
            let mut now = self.now();
            now.kept.naps.push(nap);
            self.save(&now);
        }
        // Ready there for whoever sits at that terminal: only Enter is missing.
        let keys = PaneInput::Bytes(Bytes::from(line));
        let typed = talk::send(&self.tmux, &pane, vec![(keys, false)]).await;
        if let Err(e) = typed {
            tracing::debug!("the command does not stand in the new tab: {e}");
        }
        Ok(true)
    }

    async fn show_fork(&self, fork: &Chat, of: &ChatId, chats: &[Chat]) -> Result<bool, String> {
        if !fork.detached {
            return Ok(true);
        }
        let from = chats.iter().find(|c| c.id.as_ref() == Some(of));
        let from = from.and_then(|c| c.pane.clone());
        let from = from.or_else(|| self.now().kept.nap(of)?.chat.pane.clone());
        // Made outside of tmux: whoever did that looks at it there.
        let Some(from) = from else { return Ok(false) };
        let done = self.show(fork, Some(&from)).await;
        done.map(|()| true).map_err(|e| e.to_string())
    }

    /// Opens a tab that shows a chat in the background.
    async fn show(&self, c: &Chat, beside: Option<&PaneId>) -> Result<(), ApiError> {
        let (claude, pid) = (self.claude.clone(), c.pid);
        let line = blocking(move || claude.attach(pid)).await?;
        let line = line.ok_or_else(|| ApiError::NotFound("this chat".into()))?;
        let tree = self.tmux.tree();
        let pane = self.new_tab(&tree, beside, "", &c.cwd).await?;
        let keys = Bytes::from(format!(" {line}\r"));
        talk::send(&self.tmux, &pane, vec![(PaneInput::Bytes(keys), false)]).await?;
        Ok(())
    }

    /// Claude Code closes a chat in the background when nobody looks at it for an hour, and a restart of the PC ends it too.
    /// It sleeps then, like the others.
    pub async fn follow_service(&self, chats: &[Chat]) {
        let known = self.now().kept.service.clone();
        let mut service = Vec::new();
        for c in chats {
            let Some(id) = &c.id else { continue };
            let before = known.iter().find(|n| n.chat.id.as_ref() == Some(id));
            let command = match before.filter(|n| n.chat.pid == c.pid) {
                Some(n) => Some(n.command.clone()),
                None => {
                    let (claude, pid) = (self.claude.clone(), c.pid);
                    blocking(move || claude.attach(pid)).await.ok().flatten()
                }
            };
            // The others run in a terminal.
            let Some(command) = command else { continue };
            let tree = self.tmux.tree();
            let at = spots(&tree)
                .into_iter()
                .find(|(_, p)| Some(&p.id) == c.pane.as_ref());
            service.push(Nap {
                chat: Chat {
                    state: ChatState::Idle,
                    background: false,
                    running: 0,
                    rss_bytes: 0,
                    detached: false,
                    sleep: None,
                    ..c.clone()
                },
                since: 0,
                freed: c.rss_bytes,
                command,
                folder: c.cwd.clone(),
                shell: at.as_ref().map_or(0, |(_, p)| p.pid),
                place: at.map(|(place, _)| place).unwrap_or_default(),
                server: String::new(),
                branched: false,
            });
        }
        let same = |a: &Nap, b: &Nap| {
            let of = |n: &Nap| (n.chat.id.clone(), n.chat.pid, n.shell, n.chat.name.clone());
            of(a) == of(b)
        };
        let unchanged =
            known.len() == service.len() && known.iter().zip(&service).all(|(a, b)| same(a, b));
        if unchanged {
            return;
        }
        let server = self.tmux.run_of_server().await.unwrap_or_default();
        let mut now = self.now();
        for mut nap in known {
            let Some(id) = nap.chat.id.clone() else {
                continue;
            };
            let runs = chats.iter().any(|c| c.id.as_ref() == Some(&id));
            // Ended by the user, who may also have removed it from the list of Claude Code.
            let ended = !now.kept.service.iter().any(|n| n.chat.id == nap.chat.id);
            if runs || ended || now.kept.nap(&id).is_some() || !self.claude.is_kept(&nap.command) {
                continue;
            }
            // Its tab is left with the shell. The list of all chats is no terminal of its own.
            if !in_front(nap.shell) {
                nap.chat.pane = None;
            }
            nap.since = report::now();
            nap.server.clone_from(&server);
            now.kept.naps.push(nap);
        }
        now.kept.service = service;
        self.save(&now);
    }

    /// The user ends the chat of this process: it does not sleep then.
    pub fn ends(&self, pid: u32) {
        let mut now = self.now();
        now.kept.service.retain(|n| n.chat.pid != pid);
    }

    async fn moved_to(&self, nap: &Nap, pane: &PaneId) {
        let Ok(Some(shell)) = self.tmux.program_in(pane).await else {
            return;
        };
        let server = self.tmux.run_of_server().await.unwrap_or_default();
        let mut now = self.now();
        let mine = now.kept.naps.iter_mut().find(|n| n.chat.id == nap.chat.id);
        if let Some(n) = mine {
            (n.chat.pane, n.shell, n.server) = (Some(pane.clone()), shell, server);
        }
        self.save(&now);
    }

    // ------------------------------------------------------------ by itself

    async fn round(self: &Arc<Self>) -> Result<(), ApiError> {
        self.follow_terminals().await;
        let running = self.list().await?;
        self.follow_copies(&running).await;
        self.follow_service(&running).await;
        let rules = self.now().kept.rules.clone();
        if !rules.on {
            return Ok(());
        }
        let chats = self.live().await?;
        let used = self.last_used(&chats).await;
        let now = report::now();
        let short = rules.when_short && self.memory_short();
        let just_on = rules.after_restart && on_for().is_some_and(|t| t < AFTER_BOOT * 4);
        let mut due = Vec::new();
        for (c, used) in chats.into_iter().zip(used) {
            let Some(used) = used else { continue };
            let idle = now - used;
            let old = idle >= Millis::from(rules.after_minutes) * MINUTE;
            let restored = just_on && self.only_restored(&c, now).await;
            if old || restored || (short && idle >= NOT_BEFORE) {
                due.push((used, old || restored, c));
            }
        }
        due.sort_by_key(|(used, ..)| *used);
        // The next look tells whether that was enough.
        let mut early = AT_ONCE;
        due.retain(|(_, sure, _)| {
            *sure || {
                let take = early > 0;
                early = early.saturating_sub(1);
                take
            }
        });
        if due.is_empty() {
            return Ok(());
        }
        let slept = self.close(due.into_iter().map(|(.., c)| c).collect()).await;
        for why in slept.why {
            tracing::debug!("not put to sleep: {why}");
        }
        if !slept.chats.is_empty() {
            let (n, mb) = (slept.chats.len(), slept.freed >> 20);
            tracing::info!("{n} unused chats sleep now, which frees {mb} MB");
        }
        Ok(())
    }

    /// `None` for those that must not sleep by themselves.
    async fn last_used(&self, chats: &[Chat]) -> Vec<Option<Millis>> {
        let shown = self.tmux.in_view().await;
        let at = report::now();
        let mut now = self.now();
        now.views.retain(|_, all| {
            all.retain(|v| v.upgrade().is_some());
            !all.is_empty()
        });
        for c in chats {
            if let (Some(id), Some(pane)) = (&c.id, &c.pane)
                && (shown.contains(pane) || now.views.contains_key(pane))
            {
                now.looked.insert(id.clone(), at);
            }
        }
        let used = |c: &Chat| {
            let id = c.id.as_ref()?;
            let draft = now.drafts.get(id).is_some_and(|t| at - t < DRAFT_LASTS);
            let stays = draft || now.waking.contains_key(id) || now.kept.keep.contains(id);
            if busy(c).is_some() || c.pane.is_none() || stays {
                return None;
            }
            let looked = now.looked.get(id).copied();
            [c.state_since, c.prompted_at, looked]
                .into_iter()
                .flatten()
                .max()
        };
        chats.iter().map(used).collect()
    }

    /// tmux-assistant-resurrect opens all chats again when the PC starts, wanted or not.
    async fn only_restored(&self, c: &Chat, now: Millis) -> bool {
        let Some(id) = c.id.clone() else { return false };
        if self.now().looked.contains_key(&id) {
            return false;
        }
        let Some(shell) = c.pane.as_ref().and_then(|pane| {
            let tree = self.tmux.tree();
            let found = spots(&tree).into_iter().find(|(_, p)| p.id == *pane);
            found.map(|(_, p)| p.pid)
        }) else {
            return false;
        };
        let (claude, pid) = (self.claude.clone(), c.pid);
        if pid == shell {
            return false;
        }
        let launch = blocking(move || claude.launch(pid, &id, shell, "manual")).await;
        launch.ok().and_then(Result::ok).is_some_and(|l| {
            let prompted = c.prompted_at.is_some_and(|t| t > l.started);
            l.reopened && l.after_boot < AFTER_BOOT && now - l.started > SETTLED && !prompted
        })
    }

    fn memory_short(&self) -> bool {
        let s = self.metrics.latest();
        s.mem_total > 0 && 100.0 - s.mem_available as f64 * 100.0 / s.mem_total as f64 > SHORT
    }

    /// Keeps in mind where the terminals of sleeping chats are, and lets go of those that were closed.
    pub async fn follow_terminals(&self) {
        let tree = self.tmux.tree();
        if tree.sessions.is_empty() {
            return;
        }
        let missing: Vec<Nap> = {
            let mut now = self.now();
            let mut moved = false;
            let mut missing = Vec::new();
            for nap in &mut now.kept.naps {
                let found = nap.pane(&tree).map(|p| p.id.clone());
                match found.and_then(|id| spots(&tree).into_iter().find(|(_, p)| p.id == id)) {
                    Some((place, _)) if place != nap.place => {
                        nap.place = place;
                        moved = true;
                    }
                    Some(_) => {}
                    None => missing.push(nap.clone()),
                }
            }
            if moved {
                self.save(&now);
            }
            missing
        };
        if missing.is_empty() {
            return;
        }
        let Ok(server) = self.tmux.run_of_server().await else {
            return;
        };
        // On the same server it was closed. tmux itself has to say so: the tree here may be a moment old.
        let mut closed = Vec::new();
        for nap in missing.into_iter().filter(|n| n.server == server) {
            let Some(pane) = &nap.chat.pane else { continue };
            if let Ok(shell) = self.tmux.program_in(pane).await
                && shell != Some(nap.shell)
            {
                closed.extend(nap.chat.id);
            }
        }
        let mut now = self.now();
        let before = now.kept.naps.len();
        let Now { kept, waking, .. } = &mut *now;
        let gone = |id: &ChatId| closed.contains(id) && !waking.contains_key(id);
        kept.naps.retain(|n| !n.chat.id.as_ref().is_some_and(gone));
        if kept.find_again(&tree, &server) || kept.naps.len() != before {
            self.save(&now);
        }
    }
}

impl Now {
    /// Compares with what runs. True when something has to be written down.
    fn settle(&mut self, chats: &mut [Chat]) -> bool {
        let before = self.kept.naps.len();
        for c in chats
            .iter_mut()
            .filter(|c| c.id.is_none() && c.pane.is_some())
        {
            // Claude Code tells its chat only after a question at the start, but this one was opened here with its id.
            let nap = self.kept.naps.iter().find(|n| n.chat.pane == c.pane);
            if let Some(id) = nap.and_then(|n| n.chat.id.as_ref())
                && self.waking.contains_key(id)
            {
                c.id = Some(id.clone());
                c.name = c.name.take().or_else(|| nap?.chat.name.clone());
            }
        }
        let (closing, waking) = (&self.closing, &self.waking);
        // Until it is awake: its Claude Code may still go away again.
        let kept = |id: &ChatId| closing.contains(id) || waking.contains_key(id);
        self.kept.naps.retain(|n| {
            let id = n.chat.id.as_ref();
            let same =
                |c: &Chat| c.id.as_ref() == id || (c.pane.is_some() && c.pane == n.chat.pane);
            id.is_some_and(kept) || !chats.iter().any(same)
        });
        before != self.kept.naps.len()
    }
}

impl Kept {
    fn nap(&self, chat: &ChatId) -> Option<&Nap> {
        self.naps.iter().find(|n| n.chat.id.as_ref() == Some(chat))
    }

    /// After a restart of the PC, for sleeping chats whose terminal has other numbers now. True when it found one.
    fn find_again(&mut self, tree: &TmuxTree, server: &str) -> bool {
        let mut changed = false;
        let mut taken: Vec<PaneId> = self
            .naps
            .iter()
            .filter_map(|n| n.pane(tree).map(|p| p.id.clone()))
            .collect();
        let all = spots(tree);
        for exact in [true, false] {
            for nap in &mut self.naps {
                // Without a terminal it needs none before it wakes.
                if nap.pane(tree).is_some() || nap.server == server || nap.chat.pane.is_none() {
                    continue;
                }
                let fits = |(place, p): &&(Spot, &TmuxPane)| {
                    let same = match exact {
                        true => *place == nap.place,
                        false => place.session == nap.place.session,
                    };
                    same && p.cwd == nap.folder && !taken.contains(&p.id) && in_front(p.pid)
                };
                if let Some((place, p)) = all.iter().find(fits) {
                    taken.push(p.id.clone());
                    nap.chat.pane = Some(p.id.clone());
                    nap.shell = p.pid;
                    nap.place = place.clone();
                    nap.server = server.to_owned();
                    changed = true;
                }
            }
        }
        changed
    }
}

impl Nap {
    /// The terminal it had, when that is still there. The number of a pane alone may be another one after a restart.
    fn pane<'a>(&self, tree: &'a TmuxTree) -> Option<&'a TmuxPane> {
        let mut all = tree
            .sessions
            .iter()
            .flat_map(|s| &s.windows)
            .flat_map(|w| &w.panes);
        all.find(|p| Some(&p.id) == self.chat.pane.as_ref() && p.pid == self.shell)
    }
}

/// Where a shell is now. The name goes into a command line later.
fn folder_of(shell: u32) -> Result<String, &'static str> {
    let folder = std::fs::read_link(format!("/proc/{shell}/cwd")).ok();
    let folder = folder.and_then(|f| f.into_os_string().into_string().ok());
    let folder = folder.filter(|f| quoted(f).is_ok());
    folder.ok_or("its folder cannot be found")
}

fn spots(tree: &TmuxTree) -> Vec<(Spot, &TmuxPane)> {
    let mut out = Vec::new();
    for s in &tree.sessions {
        for w in &s.windows {
            out.extend(w.panes.iter().enumerate().map(|(pane, p)| {
                let spot = Spot {
                    session: s.name.clone(),
                    window: w.index,
                    pane,
                };
                (spot, p)
            }));
        }
    }
    out
}

fn spot_of(tree: &TmuxTree, pane: &PaneId) -> Option<(TmuxSessionId, u32)> {
    tree.sessions.iter().find_map(|s| {
        let w = s
            .windows
            .iter()
            .find(|w| w.panes.iter().any(|p| p.id == *pane))?;
        Some((s.id.clone(), w.index))
    })
}

/// How long the PC runs.
fn on_for() -> Option<Duration> {
    let text = std::fs::read_to_string("/proc/uptime").ok()?;
    let seconds = text.split_whitespace().next()?.parse().ok()?;
    Duration::try_from_secs_f64(seconds).ok()
}

/// Why a chat cannot sleep now, whoever asks.
fn busy(c: &Chat) -> Option<&'static str> {
    match c.state {
        ChatState::Running => Some("it is at work"),
        ChatState::Waiting => Some("it waits for you"),
        ChatState::Unknown => Some("it does not tell what it does"),
        ChatState::Idle if c.background || c.running > 0 => Some("commands or agents still run"),
        ChatState::Idle => None,
    }
}

fn called(c: &Chat) -> String {
    let folder = || Path::new(&c.cwd).file_name()?.to_str().map(str::to_owned);
    c.name
        .clone()
        .or_else(folder)
        .unwrap_or_else(|| "A chat".into())
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ApiError> {
    spawn_blocking(f).await.map_err(|_| ApiError::Internal)
}

/// Whether the process is gone in time.
async fn ended(pid: u32, within: Duration) -> bool {
    let end = Instant::now() + within;
    while Path::new(&format!("/proc/{pid}")).exists() {
        if Instant::now() > end {
            return false;
        }
        sleep(Duration::from_millis(50)).await;
    }
    true
}

async fn rounds(naps: Weak<Naps>) {
    loop {
        sleep(LOOK_EVERY).await;
        let Some(naps) = naps.upgrade() else { return };
        if let Err(e) = naps.round().await {
            tracing::warn!("looking for unused chats failed: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use deskroost_proto::{ProfileId, TmuxSession, TmuxWindow, WindowId};

    use super::*;

    fn chat(id: Option<&str>, pid: u32, pane: &str) -> Chat {
        Chat {
            id: id.map(|i| ChatId(i.into())),
            name: Some("docs".into()),
            profile: ProfileId("default".into()),
            pid,
            pane: Some(PaneId(pane.into())),
            cwd: "/work".into(),
            state: ChatState::Idle,
            background: false,
            running: 0,
            state_since: Some(1),
            prompted_at: None,
            model: None,
            rss_bytes: 0,
            detached: false,
            was: None,
            sleep: None,
        }
    }
    fn nap(id: &str, pane: &str, shell: u32, window: u32) -> Nap {
        Nap {
            chat: chat(Some(id), 900, pane),
            since: 5,
            freed: 100,
            command: "claude --resume a".into(),
            folder: "/work".into(),
            shell,
            place: Spot {
                session: "main".into(),
                window,
                pane: 0,
            },
            server: "old".into(),
            branched: false,
        }
    }
    /// Windows from 1 on, each with one pane: its number, program and folder.
    fn tree(panes: &[(&str, u32, &str)]) -> TmuxTree {
        let windows = panes
            .iter()
            .zip(1..)
            .map(|((id, pid, cwd), index)| TmuxWindow {
                id: WindowId(format!("@{index}")),
                index,
                name: "w".into(),
                active: index == 1,
                cols: 80,
                rows: 24,
                panes: vec![TmuxPane {
                    id: PaneId((*id).into()),
                    pid: *pid,
                    active: true,
                    left: 0,
                    top: 0,
                    cols: 80,
                    rows: 24,
                    command: "fish".into(),
                    cwd: (*cwd).into(),
                    title: String::new(),
                }],
            });
        TmuxTree {
            sessions: vec![TmuxSession {
                id: TmuxSessionId("$0".into()),
                name: "main".into(),
                other_clients: 0,
                windows: windows.collect(),
            }],
        }
    }
    fn ids(now: &Now) -> Vec<&str> {
        let naps = now.kept.naps.iter();
        naps.map(|n| n.chat.id.as_ref().unwrap().0.as_str())
            .collect()
    }

    #[test]
    fn a_chat_that_runs_does_not_sleep() {
        let mut now = Now::default();
        now.kept.naps = vec![
            nap("a", "%1", 11, 1),
            nap("b", "%2", 12, 2),
            nap("c", "%3", 13, 3),
        ];
        // `a` was opened somewhere else, and in the terminal of `b` runs another one.
        let mut chats = [chat(Some("a"), 1, "%9"), chat(Some("x"), 2, "%2")];
        assert!(now.settle(&mut chats));
        assert_eq!(ids(&now), ["c"]);
        assert!(!now.settle(&mut chats));
    }

    #[test]
    fn nothing_is_lost_while_it_closes_or_wakes() {
        let mut now = Now::default();
        now.kept.naps = vec![nap("a", "%1", 11, 1), nap("b", "%2", 12, 2)];
        now.closing.insert(ChatId("a".into()));
        now.waking.insert(ChatId("b".into()), Waking::default());
        // Claude Code does not tell its chat yet.
        let mut chats = [chat(Some("a"), 1, "%1"), chat(None, 2, "%2")];
        assert!(!now.settle(&mut chats));
        assert_eq!(chats[1].id, Some(ChatId("b".into())));
        now.closing.clear();
        now.waking.clear();
        assert!(now.settle(&mut chats));
        assert_eq!(ids(&now), [""; 0]);
    }

    #[test]
    fn its_terminal_is_found_again_after_a_restart() {
        // A program that is in front, as a shell at its prompt would be, cannot be made up here.
        let mut kept = Kept {
            naps: vec![nap("a", "%2", 11, 2)],
            ..Kept::default()
        };
        // The same number is another terminal now.
        let after = tree(&[("%1", 21, "/work"), ("%2", 22, "/else")]);
        assert!(kept.naps[0].pane(&after).is_none());
        assert!(!kept.find_again(&after, "old"), "closed on the same server");
        let same = tree(&[("%1", 21, "/work"), ("%2", 11, "/else")]);
        assert_eq!(kept.naps[0].pane(&same).unwrap().id.0, "%2");
    }

    #[test]
    fn who_is_busy_stays_awake() {
        let of = |state, background, running| {
            busy(&Chat {
                state,
                background,
                running,
                ..chat(Some("a"), 1, "%1")
            })
        };
        assert!(of(ChatState::Idle, false, 0).is_none());
        assert!(of(ChatState::Idle, true, 0).is_some());
        assert!(of(ChatState::Idle, false, 1).is_some());
        for state in [ChatState::Running, ChatState::Waiting, ChatState::Unknown] {
            assert!(of(state, false, 0).is_some());
        }
    }

    #[test]
    fn a_file_of_an_earlier_version_is_read() {
        let kept: Kept = serde_json::from_str("{}").unwrap();
        assert_eq!(kept.rules, Rules::default());
        let kept: Kept = serde_json::from_str(r#"{"rules":{"after_minutes":30}}"#).unwrap();
        assert!(kept.rules.on && kept.rules.after_minutes == 30);
    }
}
