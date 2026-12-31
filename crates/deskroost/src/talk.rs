//! Follows a Claude chat and types into it.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use deskroost_claude::talk::{
    InputLine, TaskView, agents, at_work, commands, input_line, lists_chats, more, page, screen,
    task_view, typed,
};
use deskroost_claude::{ClaudeMonitor, in_front};
use deskroost_proto::talk::{AgentAct, Key, More, Page, Place, Reply, Req, Seat, Sent};
use deskroost_proto::{ApiError, Chat, ChatId, PaneId, PaneInput, ProfileId};
use deskroost_tmux::TmuxServer;
use futures_util::future::join_all;
use tokio::sync::Mutex as Turn;
use tokio::task::spawn_blocking;
use tokio::time::{Instant, sleep};

use crate::config::{Places, private_dir};

/// Well below the time after which the hub gives up.
const WAIT: Duration = Duration::from_secs(8);
const LOOK: Duration = Duration::from_millis(150);
/// The seconds that count up are the usual change on a screen.
const SCREEN: Duration = Duration::from_millis(900);
/// Claude Code takes an Enter that comes with pasted text for a part of it.
const BEFORE_ENTER: Duration = Duration::from_millis(150);
/// JavaScript has no larger whole numbers.
const NOT_ITS_OWN: u64 = 1 << 52;
const LONGEST: usize = 512 << 10;
const MOST_PICTURES: usize = 20;
/// Claude Code reads a picture whose path is pasted, and then writes this in its place.
const PICTURE: &str = "[Image #";
/// It stays a path, which Claude can open as well, when this takes longer.
const PICTURE_WITHIN: Duration = Duration::from_secs(4);
/// Chats keep their own copy.
const KEEP_PICTURES: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// A message is several inputs with pauses. Two at once would be typed into each other.
fn turn(pane: &PaneId) -> Arc<Turn<()>> {
    static TURNS: LazyLock<Mutex<HashMap<PaneId, Weak<Turn<()>>>>> = LazyLock::new(Mutex::default);
    let mut all = TURNS.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|_, t| t.strong_count() > 0);
    if let Some(turn) = all.get(pane).and_then(Weak::upgrade) {
        return turn;
    }
    let turn = Arc::default();
    all.insert(pane.clone(), Arc::downgrade(&turn));
    turn
}

pub async fn answer(
    tmux: &TmuxServer,
    claude: &Arc<ClaudeMonitor>,
    req: Req,
) -> Result<Reply, ApiError> {
    match req {
        Req::Page { chat, before } => {
            let claude = claude.clone();
            blocking(move || {
                // A new chat has no file before its first message.
                if let Some(path) = claude.chat_file(&chat) {
                    return page(&path, before).map(Reply::Page).map_err(failed);
                }
                let Some(path) = claude.copied_from(&chat) else {
                    return Ok(Reply::Page(Page::default()));
                };
                let mut page = page(&path, before).map_err(failed)?;
                // Past the end of any file, so that all is read again when the copy has its own.
                page.next = Place {
                    at: NOT_ITS_OWN,
                    last: None,
                };
                Ok(Reply::Page(page))
            })
            .await
        }
        Req::More {
            chat,
            after,
            at,
            seen,
        } => follow(tmux, claude, chat, after, at, seen).await,
        Req::Commands { chat, cwd } => {
            let claude = claude.clone();
            blocking(move || {
                let profile = claude.profile_dir(&chat).ok_or_else(|| missing(&chat))?;
                Ok(Reply::Commands(commands(&profile, &PathBuf::from(cwd))))
            })
            .await
        }
        Req::Folders => {
            let claude = claude.clone();
            blocking(move || Ok(Reply::Folders(claude.chat_folders()))).await
        }
        Req::Earlier { folder } => {
            let claude = claude.clone();
            blocking(move || Ok(Reply::Earlier(claude.earlier_chats(&folder)))).await
        }
        Req::Typed { chat, cwd } => {
            let claude = claude.clone();
            blocking(move || {
                let profile = claude.profile_dir(&chat).ok_or_else(|| missing(&chat))?;
                Ok(Reply::Typed(typed(&profile, &chat, &cwd)))
            })
            .await
        }
        Req::Pictures => blocking(|| picture_folder(true).map(Reply::Pictures)).await,
        Req::Say {
            at, text, pictures, ..
        } => {
            if (text.trim().is_empty() && pictures.is_empty()) || text.len() > LONGEST {
                return Err(ApiError::BadRequest("text".into()));
            }
            let turn = turn(&at.pane);
            let _turn = turn.lock().await;
            let pictures = blocking(move || own_pictures(pictures)).await?;
            here(tmux, claude, &at).await?;
            leave_chats(tmux, &at).await?;
            line_of(tmux, &at.pane).await?;
            // Letters would be keys of the list, and `x` stops an agent.
            leave_list(tmux, &at).await?;
            send(tmux, &at.pane, message(text, pictures)).await
        }
        Req::TakeBack {
            chat,
            at,
            only,
            sent,
        } => {
            let turn = turn(&at.pane);
            let _turn = turn.lock().await;
            take_back(tmux, claude, &chat, &at, only, sent).await
        }
        Req::Press { at, key } => {
            here(tmux, claude, &at).await?;
            let bytes: &'static [u8] = match key {
                Key::Escape => b"\x1b",
                Key::Enter => b"\r",
                Key::Tab => b"\t",
                Key::ShiftTab => b"\x1b[Z",
                Key::Space => b" ",
                Key::Up => b"\x1b[A",
                Key::Down => b"\x1b[B",
                Key::Right => b"\x1b[C",
                Key::Left => b"\x1b[D",
                Key::Digit(n) => std::slice::from_ref(
                    b"0123456789"
                        .get(usize::from(n))
                        .ok_or_else(|| ApiError::BadRequest("key".into()))?,
                ),
            };
            // With the list open these would only close it, or do nothing.
            if matches!(key, Key::Escape | Key::ShiftTab) {
                leave_list(tmux, &at).await?;
            }
            send(tmux, &at.pane, vec![(typed_key(bytes), false)]).await
        }
        Req::Agent {
            at,
            act,
            row,
            label,
            total,
        } => {
            here(tmux, claude, &at).await?;
            if act == AgentAct::Leave {
                leave_list(tmux, &at).await?;
            } else {
                go_to_agent(tmux, &at, act, (row, &label, total)).await?;
            }
            Ok(Reply::Done)
        }
        Req::StopTask {
            at,
            name,
            newer,
            of,
        } => {
            here(tmux, claude, &at).await?;
            stop_task(tmux, &at, &name, newer, of).await?;
            Ok(Reply::Done)
        }
    }
}

/// Fills in what each chat has at work, as its screen tells. A question hides that part of the screen,
/// so then only the commands count.
pub async fn count_running(tmux: &TmuxServer, claude: &Arc<ClaudeMonitor>, chats: &mut [Chat]) {
    let panes: Vec<PaneId> = chats.iter().filter_map(|c| c.pane.clone()).collect();
    tmux.make_room(&panes).await;
    let looks = chats.iter().map(async |c| {
        let pane = c.pane.as_ref().filter(|_| c.id.is_some())?;
        Some(screen(&tmux.screen(pane).await.ok()?, None).foot)
    });
    let feet = join_all(looks).await;
    let asked: Vec<_> = chats.iter().map(|c| (c.id.clone(), c.pid)).collect();
    let claude = Arc::clone(claude);
    let counts = spawn_blocking(move || {
        let all = asked.into_iter().zip(feet);
        let count = all.map(|((id, pid), foot)| {
            let tasks = id.map_or(0, |id| claude.tasks(&id, pid).len());
            at_work(&foot.unwrap_or_default(), tasks)
        });
        count.collect::<Vec<_>>()
    });
    for (c, n) in chats.iter_mut().zip(counts.await.unwrap_or_default()) {
        c.running = n;
    }
}

/// Pictures come before the text.
fn message(text: String, pictures: Vec<String>) -> Vec<(PaneInput, bool)> {
    let paste = |text: String| PaneInput::Paste {
        data: text.into(),
        last: true,
    };
    let mut inputs: Vec<_> = pictures.into_iter().map(|p| (paste(p), true)).collect();
    if !text.trim().is_empty() {
        inputs.push((paste(text), false));
    }
    inputs.push((typed_key(b"\r"), false));
    inputs
}

/// Claude's input line, and an error while a question stands there. A screen that is just drawn anew has
/// none for a moment, so it looks more than once. `None`: nothing at all is shown.
async fn line_of(tmux: &TmuxServer, pane: &PaneId) -> Result<Option<InputLine>, ApiError> {
    let mut text = tmux.screen(pane).await?;
    for _ in 0..3 {
        if let Some(line) = input_line(&text) {
            return Ok(Some(line));
        }
        sleep(LOOK).await;
        text = tmux.screen(pane).await?;
    }
    let line = input_line(&text);
    if line.is_none() && !screen(&text, None).ask.is_empty() {
        let why = "Claude shows a question or menu. Answer or close it first";
        return Err(ApiError::Unavailable(why.into()));
    }
    Ok(line)
}

/// How long Claude Code may take to give back what waits, and to write that down.
const BACK_WITHIN: Duration = Duration::from_secs(2);
/// Some of what waits, such as a command, comes back by itself.
const MOST_BACK: usize = 12;

/// Up in its empty input line is how Claude Code gives back what waits. There it would only be in the way
/// of the next message, so the line is emptied again.
async fn take_back(
    tmux: &TmuxServer,
    claude: &Arc<ClaudeMonitor>,
    chat: &ChatId,
    at: &Seat,
    only: Option<String>,
    sent: Vec<Sent>,
) -> Result<Reply, ApiError> {
    let queue = async || -> Result<(Vec<String>, Vec<String>), ApiError> {
        let (claude, chat, pid) = (claude.clone(), chat.clone(), at.pid);
        blocking(move || Ok(claude.waiting(&chat, pid).unwrap_or_default())).await
    };
    here(tmux, claude, at).await?;
    let (waits, taken) = queue().await?;
    let before = taken.len();
    if only
        .as_ref()
        .map_or(waits.is_empty(), |o| !waits.contains(o))
    {
        return Ok(Reply::Taken(Vec::new()));
    }
    let mut again = Vec::new();
    if let Some(only) = &only {
        let mut others = waits.clone();
        if let Some(at) = others.iter().position(|w| w == only) {
            others.remove(at);
        }
        let known = |w: &String| sent.iter().any(|s| s.waits == *w && !s.pictures.is_empty());
        if others.iter().any(|w| w.contains(PICTURE) && !known(w)) {
            let why = "another message that waits has a picture, which would be lost. Take back all of them with ↑";
            return Err(ApiError::Unavailable(why.into()));
        }
        for s in sent {
            let pictures = blocking(move || own_pictures(s.pictures)).await?;
            again.push((s.waits, s.text, pictures));
        }
    }
    leave_chats(tmux, at).await?;
    leave_list(tmux, at).await?;
    let written =
        async || Ok::<_, ApiError>(line_of(tmux, &at.pane).await?.is_some_and(|l| l.written));
    if written().await? {
        let why = "something is written in Claude's own input line. Send or delete it in the terminal first";
        return Err(ApiError::Unavailable(why.into()));
    }
    let mut back = Vec::new();
    for _ in 0..MOST_BACK {
        send(tmux, &at.pane, vec![(typed_key(b"\x1b[A"), false)]).await?;
        let end = Instant::now() + BACK_WITHIN;
        let on = loop {
            let (waits, taken) = queue().await?;
            let came = taken.len() > before + back.len();
            // When Claude has just read them, Up brings back an earlier message. That is deleted as well.
            if waits.is_empty() || came || Instant::now() > end {
                back = taken.into_iter().skip(before).collect();
                break came && !waits.is_empty();
            }
            sleep(LOOK).await;
        };
        let end = Instant::now() + BACK_WITHIN;
        // It is drawn a moment after it was written down.
        sleep(DRAWN).await;
        while written().await? {
            if Instant::now() > end {
                let why = "what waited is now in Claude's own input line. It can only be deleted in the terminal";
                return Err(ApiError::Unavailable(why.into()));
            }
            // Each deletes what is before the cursor in its line, or the end of the line above.
            let keys = PaneInput::Bytes(Bytes::from_static(&[0x15; 16]));
            send(tmux, &at.pane, vec![(keys, false)]).await?;
        }
        if !on {
            break;
        }
    }
    let Some(only) = only else {
        return Ok(Reply::Taken(back));
    };
    let mut gone = Vec::new();
    if let Some(at) = back.iter().position(|b| *b == only) {
        gone.push(back.remove(at));
    }
    // Commands come back after all else, but go out in the order in which they waited.
    back.sort_by_key(|b| waits.iter().position(|w| w == b).unwrap_or(usize::MAX));
    let mut rest = back.into_iter();
    while let Some(waits) = rest.next() {
        let known = again.iter().position(|(w, ..)| *w == waits);
        let (text, pictures) = known.map_or_else(
            || (waits.clone(), Vec::new()),
            |at| {
                let (_, text, pictures) = again.remove(at);
                (text, pictures)
            },
        );
        if send(tmux, &at.pane, message(text, pictures)).await.is_err() {
            // The page has them, so nothing is lost.
            gone.push(waits);
            gone.extend(rest);
            break;
        }
    }
    Ok(Reply::Taken(gone))
}

/// How long Claude Code may take to open its list, or to stop a command.
const TASKS_WITHIN: Duration = Duration::from_secs(4);

/// Goes to the command in Claude's own list and presses `x` there, so that Claude knows that the
/// user stopped it. Looks before every key. When it is not sure, the list stays open for the user.
async fn stop_task(
    tmux: &TmuxServer,
    at: &Seat,
    name: &str,
    newer: usize,
    of: usize,
) -> Result<(), ApiError> {
    let unsure =
        || ApiError::Unavailable("it is not clear which one that is. Stop it in the list".into());
    let look = async || -> Result<(bool, Option<TaskView>), ApiError> {
        let ask = screen(&tmux.screen(&at.pane).await?, None).ask;
        Ok((!ask.is_empty(), task_view(&ask)))
    };
    let (asks, view) = look().await?;
    let opened = view.is_none();
    if opened {
        if asks {
            let why = "Claude shows a question or menu. Answer or close it first";
            return Err(ApiError::Unavailable(why.into()));
        }
        leave_list(tmux, at).await?;
        let open = PaneInput::Paste {
            data: "/tasks".into(),
            last: true,
        };
        send(
            tmux,
            &at.pane,
            vec![(open, false), (typed_key(b"\r"), false)],
        )
        .await?;
    }
    let end = Instant::now() + TASKS_WITHIN;
    let left = loop {
        if Instant::now() > end {
            let why = "Claude's list did not follow the keys. Try it in the terminal";
            return Err(ApiError::Unavailable(why.into()));
        }
        let Some(view) = look().await?.1 else {
            if !opened {
                return Err(unsure());
            }
            sleep(DRAWN).await;
            continue;
        };
        let found = view.named(name);
        let key: &'static [u8] = match &view {
            TaskView::One { stoppable, .. } if !found.is_empty() => {
                if !stoppable {
                    return Err(ApiError::Unavailable("it has already ended".into()));
                }
                b"x"
            }
            TaskView::One { .. } => return Err(unsure()),
            TaskView::List { rows, stoppable } => {
                if found.len() != of {
                    return Err(unsure());
                }
                let to = *found.get(newer).ok_or_else(unsure)?;
                match rows.iter().position(|r| r.marked) {
                    Some(now) if now == to && *stoppable => b"x",
                    Some(now) if now < to => b"\x1b[B",
                    // Without a mark on a row it is below them.
                    _ => b"\x1b[A",
                }
            }
        };
        send(tmux, &at.pane, vec![(typed_key(key), false)]).await?;
        sleep(DRAWN).await;
        if key == b"x" {
            break of - 1;
        }
    };
    let end = Instant::now() + TASKS_WITHIN;
    loop {
        // It closes by itself after the last one. Escape would stop Claude then.
        let Some(view) = look().await?.1 else {
            return Ok(());
        };
        if matches!(view, TaskView::List { .. }) && view.named(name).len() <= left {
            if opened {
                send(tmux, &at.pane, vec![(typed_key(b"\x1b"), false)]).await?;
            }
            return Ok(());
        }
        if Instant::now() > end {
            return Err(ApiError::Unavailable("Claude did not stop it".into()));
        }
        sleep(DRAWN).await;
    }
}

fn typed_key(bytes: &'static [u8]) -> PaneInput {
    PaneInput::Bytes(Bytes::from_static(bytes))
}

/// How long Claude Code takes to draw what a key did.
const DRAWN: Duration = Duration::from_millis(120);

/// Looks at the list before every key: rows come and go, and a key too many would do something else.
async fn go_to_agent(
    tmux: &TmuxServer,
    at: &Seat,
    act: AgentAct,
    (row, label, total): (usize, &str, usize),
) -> Result<(), ApiError> {
    let gone = || ApiError::Unavailable("this agent is no longer in Claude's list".into());
    for _ in 0..60 {
        let shown = screen(&tmux.screen(&at.pane).await?, None);
        let list = agents(&shown.foot);
        let to = list.find(row, label, total).ok_or_else(gone)?;
        let mut seen = list.rows.iter().enumerate();
        let there = seen.any(|(i, r)| r.here && list.place(i) == to);
        if there && act == AgentAct::View {
            return leave_list(tmux, at).await;
        }
        // Arrows can go together: the next round looks where they led.
        let key: Vec<u8> = match list.marked() {
            Some(now) if now < to => b"\x1b[B".repeat(to - now),
            Some(now) if now > to => b"\x1b[A".repeat(now - to),
            Some(_) if act == AgentAct::Mark => return Ok(()),
            Some(_) if act == AgentAct::View => b"\r".to_vec(),
            Some(_) if list.stoppable => {
                send(tmux, &at.pane, vec![(typed_key(b"x"), false)]).await?;
                sleep(DRAWN).await;
                return leave_list(tmux, at).await;
            }
            // The one in view is stopped with Escape, once the list has let go of the keys.
            Some(_) if there => {
                leave_list(tmux, at).await?;
                send(tmux, &at.pane, vec![(typed_key(b"\x1b"), false)]).await?;
                return Ok(());
            }
            Some(_) => return Err(ApiError::Unavailable("this agent has ended".into())),
            None => b"\x1b[B".to_vec(),
        };
        let opens = key == b"\r";
        // This waits a moment, which is enough for an arrow.
        send(tmux, &at.pane, vec![(PaneInput::Bytes(key.into()), false)]).await?;
        if opens {
            sleep(DRAWN).await;
        }
    }
    Err(ApiError::Unavailable(
        "Claude's list did not follow the keys. Try it in the terminal".into(),
    ))
}

/// With an arrow to the left Claude Code shows the list of all its chats. A message written there would start another one.
async fn leave_chats(tmux: &TmuxServer, at: &Seat) -> Result<(), ApiError> {
    let end = Instant::now() + TASKS_WITHIN;
    while lists_chats(&screen(&tmux.screen(&at.pane).await?, None).foot) {
        if Instant::now() > end {
            let why = "its terminal shows Claude's list of all chats. Close it there first";
            return Err(ApiError::Unavailable(why.into()));
        }
        send(tmux, &at.pane, vec![(typed_key(b"\x1b"), false)]).await?;
        sleep(DRAWN * 4).await;
    }
    Ok(())
}

/// Gives the keys back to the input line. Another Escape would stop Claude, so it looks first.
async fn leave_list(tmux: &TmuxServer, at: &Seat) -> Result<(), ApiError> {
    for _ in 0..3 {
        if !agents(&screen(&tmux.screen(&at.pane).await?, None).foot).focused {
            return Ok(());
        }
        send(tmux, &at.pane, vec![(typed_key(b"\x1b"), false)]).await?;
        sleep(DRAWN).await;
    }
    Err(ApiError::Unavailable(
        "Claude's list of agents has the keyboard. Close it in the terminal".into(),
    ))
}

fn missing(chat: &ChatId) -> ApiError {
    ApiError::NotFound(format!("chat {chat}"))
}
fn failed(e: io::Error) -> ApiError {
    ApiError::Unavailable(format!("cannot read the chat: {e}"))
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    spawn_blocking(f).await.map_err(|_| ApiError::Internal)?
}

async fn follow(
    tmux: &TmuxServer,
    claude: &Arc<ClaudeMonitor>,
    chat: ChatId,
    after: Place,
    at: Option<Seat>,
    seen: Option<u64>,
) -> Result<Reply, ApiError> {
    let mut path = None;
    // Checked once: this only looks, and a pane id never comes back.
    if let Some(at) = &at {
        here(tmux, claude, at).await?;
    }
    let end = Instant::now() + WAIT;
    // The viewer has just got one, so the next one can wait.
    let mut look = Instant::now()
        + if seen.is_some() {
            SCREEN
        } else {
            Duration::ZERO
        };
    loop {
        let news = {
            let (claude, chat, after) = (claude.clone(), chat.clone(), after.clone());
            let known = path.take();
            let (news, found) = blocking(move || {
                let Some(path) = known.or_else(|| claude.chat_file(&chat)) else {
                    return Ok((None, None));
                };
                Ok((more(&path, &after).map_err(failed)?, Some(path)))
            })
            .await?;
            path = found;
            news
        };
        let mut now = None;
        if let Some(at) = &at
            && (news.is_some() || Instant::now() >= look)
        {
            look = Instant::now() + SCREEN;
            let text = tmux.screen(&at.pane).await?;
            let (claude, pid) = (claude.clone(), at.pid);
            let chat = chat.clone();
            let shown = blocking(move || {
                let mut shown = screen(&text, claude.status(pid));
                shown.viewing = claude.viewing(&chat, &shown.foot, &text);
                shown.add_tasks(claude.tasks(&chat, pid));
                shown.add_waits(claude.waiting(&chat, pid).map(|(waits, _)| waits));
                Ok(shown)
            });
            now = Some(Box::new(shown.await?)).filter(|s| Some(s.mark) != seen);
        }
        if news.is_some() || now.is_some() || Instant::now() >= end {
            let news = news.unwrap_or_else(|| More {
                next: after.clone(),
                ..More::default()
            });
            return Ok(Reply::More(More {
                screen: now,
                ..news
            }));
        }
        sleep(LOOK).await;
    }
}

/// Fails unless this chat still runs in this pane and reads its keys.
async fn here(
    tmux: &TmuxServer,
    claude: &Arc<ClaudeMonitor>,
    at: &Seat,
) -> Result<ProfileId, ApiError> {
    let (claude, tree, at) = (claude.clone(), tmux.tree(), at.clone());
    blocking(move || {
        let chats = claude.chats(&tree);
        let chat = chats
            .into_iter()
            .find(|c| c.pid == at.pid && c.pane.as_ref() == Some(&at.pane) && in_front(c.pid));
        chat.map(|c| c.profile).ok_or_else(|| {
            ApiError::NotFound("this chat is no longer in front in its terminal".into())
        })
    })
    .await
}

fn picture_folder(tidy: bool) -> Result<String, ApiError> {
    let problem = |e: &dyn std::fmt::Display| ApiError::Unavailable(format!("pictures: {e}"));
    let dir = Places::find().map_err(|e| problem(&e))?.pictures;
    private_dir(&dir).map_err(|e| problem(&e))?;
    for old in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let age = old.metadata().and_then(|m| m.modified());
        let age = age.map(|at| SystemTime::now().duration_since(at).unwrap_or_default());
        if tidy && age.is_ok_and(|a| a > KEEP_PICTURES) {
            let _ = std::fs::remove_file(old.path());
        }
    }
    dir.into_os_string()
        .into_string()
        .map_err(|_| problem(&"the folder has an unreadable name"))
}

/// Only what was uploaded for a message may be typed as one.
fn own_pictures(paths: Vec<String>) -> Result<Vec<String>, ApiError> {
    if paths.is_empty() {
        return Ok(paths);
    }
    let dir = picture_folder(false)?;
    let own = |p: &String| {
        let path = Path::new(p);
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '.');
        path.parent() == Some(Path::new(&dir))
            && name.chars().all(plain)
            && path.symlink_metadata().is_ok_and(|m| m.is_file())
    };
    if paths.len() > MOST_PICTURES || !paths.iter().all(own) {
        return Err(ApiError::BadRequest("pictures".into()));
    }
    Ok(paths)
}

/// `true` goes with a picture: the next input waits until Claude Code has taken it.
pub async fn send(
    tmux: &TmuxServer,
    pane: &PaneId,
    inputs: Vec<(PaneInput, bool)>,
) -> Result<Reply, ApiError> {
    let mut stream = tmux.open_pane(pane.clone()).await?;
    let drain = async { while stream.events.recv().await.is_some() {} };
    let typing = async {
        let shown = async || {
            let text = tmux.screen(pane).await.unwrap_or_default();
            text.matches(PICTURE).count()
        };
        for (input, picture) in inputs {
            let before = if picture { shown().await } else { 0 };
            stream.input.send(input).await.map_err(|_| {
                ApiError::Unavailable("the terminal closed while typing".to_owned())
            })?;
            sleep(BEFORE_ENTER).await;
            let end = Instant::now() + PICTURE_WITHIN;
            while picture && shown().await <= before && Instant::now() < end {
                sleep(LOOK).await;
            }
        }
        Ok(Reply::Done)
    };
    tokio::select! {
        done = typing => done,
        () = drain => Err(ApiError::Unavailable("the terminal closed while typing".into())),
    }
}
