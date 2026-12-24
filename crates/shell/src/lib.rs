//! Ordinary terminals: the user's shell on a pseudo terminal of its own, without tmux.
//!
//! They live as long as this program. Viewers come and go, and each reads at its own pace, so a slow
//! one never holds up the shell. In the tree they are the windows of a session called [`SESSION`].

mod modes;
mod pty;
mod screen;

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use deskroost_proto::{
    ApiError, PaneEvent, PaneId, PaneInput, PaneStream, TmuxPane, TmuxSession, TmuxSessionId,
    TmuxWindow, WindowId,
};
use tokio::sync::{Notify, mpsc, watch};

use screen::{Next, Screen};

/// Id of the session that holds these terminals. tmux ids start with `$`.
pub const SESSION: &str = "shells";
/// More than anybody keeps open, and few enough to stay harmless.
const MOST: usize = 32;
/// How often the program in front and its folder are looked up.
const LOOK_EVERY: Duration = Duration::from_millis(600);
/// How long a shell may take to end before it is killed.
const PATIENCE: Duration = Duration::from_secs(3);
const MOST_PASTED: usize = 16 * 1024 * 1024;

pub fn is_shell(pane: &PaneId) -> bool {
    pane.0.starts_with('s') && pane.0[1..].bytes().all(|b| b.is_ascii_digit()) && pane.0.len() > 1
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Dropping the last clone ends every shell.
#[derive(Clone)]
pub struct Shells(Arc<Inner>);

struct Inner {
    shell: PathBuf,
    list: Mutex<Vec<Arc<Shell>>>,
    next: AtomicU64,
    windows: watch::Sender<Vec<TmuxWindow>>,
    /// Something opened, closed or changed its size.
    changed: Notify,
}

impl Drop for Inner {
    fn drop(&mut self) {
        for shell in lock(&self.list).drain(..) {
            shell.hang_up();
        }
    }
}

struct Shell {
    id: String,
    pid: i32,
    folder: PathBuf,
    master: File,
    screen: Mutex<Screen>,
    /// Counts what was printed. `None` once the shell has ended.
    printed: watch::Sender<Option<u64>>,
    typed: mpsc::Sender<Bytes>,
    size: Mutex<(u16, u16)>,
    /// Open viewers, and the one that answers for the terminal: the last that did anything.
    viewers: Mutex<(Vec<u64>, u64)>,
    was_open: AtomicBool,
}

impl Shells {
    /// Has to be called inside a tokio runtime.
    pub fn start() -> Self {
        Self::with(pty::usual())
    }

    fn with(shell: PathBuf) -> Self {
        // Numbers of an earlier run must not come back, or a page would show the wrong terminal.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let first = now.map_or(1, |d| d.as_secs()) * 100;
        let inner = Arc::new(Inner {
            shell,
            list: Mutex::default(),
            next: AtomicU64::new(first),
            windows: watch::channel(Vec::new()).0,
            changed: Notify::new(),
        });
        let weak = Arc::downgrade(&inner);
        tokio::spawn(async move {
            loop {
                let Some(inner) = weak.upgrade() else { return };
                let idle = lock(&inner.list).is_empty();
                inner.look();
                // Not held while waiting, or it would never be dropped.
                let pause = if idle { LOOK_EVERY * 5 } else { LOOK_EVERY };
                let _ = tokio::time::timeout(pause, inner.changed.notified()).await;
            }
        });
        Self(inner)
    }

    pub fn watch(&self) -> watch::Receiver<Vec<TmuxWindow>> {
        self.0.windows.subscribe()
    }

    /// `None` while there are none.
    pub fn session(&self) -> Option<TmuxSession> {
        let windows = self.0.windows.borrow().clone();
        (!windows.is_empty()).then(|| TmuxSession {
            id: TmuxSessionId(SESSION.into()),
            name: "Normal".into(),
            other_clients: 0,
            windows,
        })
    }

    /// The folder a terminal is in now.
    pub fn folder(&self, pane: &PaneId) -> Option<PathBuf> {
        let shell = self.find(&pane.0).ok()?;
        Some(shell.program().1)
    }

    pub async fn open_new(&self, folder: PathBuf) -> Result<PaneId, ApiError> {
        if lock(&self.0.list).len() >= MOST {
            return Err(ApiError::Unavailable(format!(
                "{MOST} normal terminals are open, close one first"
            )));
        }
        let id = format!("s{}", self.0.next.fetch_add(1, Ordering::Relaxed));
        let (program, start_in, name) = (self.0.shell.clone(), folder, id.clone());
        let started = tokio::task::spawn_blocking(move || Shell::start(name, &program, start_in));
        let shell = started.await.map_err(|_| ApiError::Internal)?;
        let (shell, ended) =
            shell.map_err(|e| ApiError::Unavailable(format!("the shell did not start: {e}")))?;
        lock(&self.0.list).push(shell.clone());
        self.0.look();
        let inner = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            let _ = ended.await;
            // What it printed last is still on its way.
            tokio::time::sleep(Duration::from_millis(50)).await;
            shell.printed.send_replace(None);
            if let Some(inner) = inner.upgrade() {
                lock(&inner.list).retain(|s| s.id != shell.id);
                inner.look();
            }
        });
        Ok(PaneId(id))
    }

    /// Puts one right before or after another in the list.
    pub fn move_beside(&self, id: &str, beside: &str, after: bool) -> Result<(), ApiError> {
        let shell = self.find(id)?;
        self.find(beside)?;
        if id != beside {
            let mut list = lock(&self.0.list);
            list.retain(|s| s.id != id);
            let at = list.iter().position(|s| s.id == beside);
            let at = at.map_or(list.len(), |at| at + usize::from(after));
            list.insert(at, shell);
        }
        self.0.changed.notify_one();
        Ok(())
    }

    pub fn close(&self, id: &str) -> Result<(), ApiError> {
        let shell = self.find(id)?;
        shell.hang_up();
        tokio::spawn(async move {
            tokio::time::sleep(PATIENCE).await;
            if shell.printed.borrow().is_some() {
                // SAFETY: a plain call. The shell has not been waited for, so the pid is its own.
                unsafe { libc::kill(shell.pid, libc::SIGKILL) };
            }
        });
        Ok(())
    }

    /// The first viewer gets all output as it comes and answers what the shell asks its terminal.
    /// Later ones start with a snapshot, whose questions are old.
    pub fn open(&self, pane: &PaneId) -> Result<PaneStream, ApiError> {
        static VIEWERS: AtomicU64 = AtomicU64::new(1);
        let shell = self.find(&pane.0)?;
        let me = VIEWERS.fetch_add(1, Ordering::Relaxed);
        {
            let mut v = lock(&shell.viewers);
            v.0.push(me);
            v.1 = me;
        }
        let (events_tx, events) = mpsc::channel(8);
        let (input, input_rx) = mpsc::channel(64);
        let again = Arc::new(Notify::new());
        tokio::spawn(show(shell.clone(), events_tx, again.clone()));
        let inner = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            shell
                .listen(me, input_rx, &again, || {
                    if let Some(inner) = inner.upgrade() {
                        inner.changed.notify_one();
                    }
                })
                .await;
            let mut v = lock(&shell.viewers);
            v.0.retain(|x| *x != me);
            if v.1 == me {
                v.1 = v.0.last().copied().unwrap_or(0);
            }
        });
        Ok(PaneStream { events, input })
    }

    fn find(&self, id: &str) -> Result<Arc<Shell>, ApiError> {
        let list = lock(&self.0.list);
        let found = list.iter().find(|s| s.id == id).cloned();
        found.ok_or_else(|| ApiError::NotFound(format!("terminal {id}")))
    }
}

impl Inner {
    /// Tells watchers when a terminal looks different in the list.
    fn look(&self) {
        let shells = lock(&self.list).clone();
        let mut now = Vec::with_capacity(shells.len());
        for (index, s) in shells.iter().enumerate() {
            now.push(s.window(u32::try_from(index).unwrap_or(0)));
        }
        self.windows.send_if_modified(|was| {
            let new = *was != now;
            *was = now;
            new
        });
    }
}

impl Shell {
    fn start(
        id: String,
        program: &Path,
        folder: PathBuf,
    ) -> std::io::Result<(Arc<Self>, tokio::sync::oneshot::Receiver<()>)> {
        const SIZE: (u16, u16) = (80, 24);
        let (master, mut child) = pty::start(program, &folder, SIZE.0, SIZE.1)?;
        let (mut from, mut to) = (master.try_clone()?, master.try_clone()?);
        let (typed, mut keys) = mpsc::channel::<Bytes>(64);
        let shell = Arc::new(Self {
            id,
            pid: i32::try_from(child.id()).unwrap_or(0),
            folder,
            master,
            screen: Mutex::default(),
            printed: watch::channel(Some(0)).0,
            typed,
            size: Mutex::new(SIZE),
            viewers: Mutex::default(),
            was_open: AtomicBool::new(false),
        });
        let (ended, end) = tokio::sync::oneshot::channel();
        // Terminals block, so each side has a thread. They end with the shell.
        let reader = Arc::downgrade(&shell);
        std::thread::spawn(move || {
            let mut buf = vec![0; 32 * 1024];
            loop {
                let n = match from.read(&mut buf) {
                    Ok(n @ 1..) => n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    // EIO: nobody has the other side open any more.
                    _ => return,
                };
                let Some(shell) = reader.upgrade() else {
                    return;
                };
                lock(&shell.screen).push(&buf[..n]);
                shell.printed.send_modify(|p| *p = p.map(|p| p + n as u64));
            }
        });
        std::thread::spawn(move || {
            while let Some(data) = keys.blocking_recv() {
                if to.write_all(&data).is_err() {
                    return;
                }
            }
        });
        std::thread::spawn(move || {
            let _ = child.wait();
            let _ = ended.send(());
        });
        Ok((shell, end))
    }

    fn hang_up(&self) {
        if let Some(front) = pty::front(&self.master) {
            pty::hang_up(front);
        }
        pty::hang_up(self.pid);
    }

    /// The name of the program in front, and its folder.
    fn program(&self) -> (String, PathBuf) {
        let front = pty::front(&self.master).unwrap_or(self.pid);
        let name = |pid| std::fs::read_to_string(format!("/proc/{pid}/comm")).ok();
        // Programs of another user, such as sudo, keep their folder to themselves.
        let folder = |pid| std::fs::read_link(format!("/proc/{pid}/cwd")).ok();
        let command = name(front).or_else(|| name(self.pid)).unwrap_or_default();
        let folder = folder(front).or_else(|| folder(self.pid));
        (
            command.trim_end().to_owned(),
            folder.unwrap_or_else(|| self.folder.clone()),
        )
    }

    fn window(&self, index: u32) -> TmuxWindow {
        let (command, cwd) = self.program();
        let (cols, rows) = *lock(&self.size);
        TmuxWindow {
            id: WindowId(self.id.clone()),
            index,
            name: command.clone(),
            active: false,
            cols,
            rows,
            panes: vec![TmuxPane {
                id: PaneId(self.id.clone()),
                pid: u32::try_from(self.pid).unwrap_or(0),
                active: true,
                left: 0,
                top: 0,
                cols,
                rows,
                command,
                cwd: deskroost_proto::files::encode(cwd),
                title: String::new(),
            }],
        }
    }

    async fn listen(
        &self,
        me: u64,
        mut input: mpsc::Receiver<PaneInput>,
        again: &Notify,
        changed: impl Fn(),
    ) {
        let mut pasted: Vec<u8> = Vec::new();
        while let Some(input) = input.recv().await {
            let data = match input {
                PaneInput::Bytes(data) => {
                    let mut v = lock(&self.viewers);
                    if !is_answer(&data) {
                        v.1 = me;
                    } else if v.1 != me {
                        // Every viewer answers, and the program expects one answer.
                        continue;
                    }
                    data
                }
                PaneInput::Paste { data, last } => {
                    if pasted.len() + data.len() <= MOST_PASTED {
                        pasted.extend_from_slice(&data);
                    }
                    if !last {
                        continue;
                    }
                    let marked = lock(&self.screen).now.is_on(2004);
                    paste(&std::mem::take(&mut pasted), marked)
                }
                PaneInput::Resync => {
                    again.notify_one();
                    continue;
                }
                PaneInput::Size(Some((cols, rows))) => {
                    lock(&self.viewers).1 = me;
                    let new = (cols.clamp(2, 1000), rows.clamp(2, 1000));
                    let old = std::mem::replace(&mut *lock(&self.size), new);
                    if old != new {
                        if let Err(e) = pty::resize(&self.master, new.0, new.1) {
                            tracing::warn!("cannot resize a terminal: {e}");
                        }
                        changed();
                    }
                    continue;
                }
                PaneInput::Size(None) => continue,
            };
            if self.typed.send(data).await.is_err() {
                return;
            }
        }
    }

    /// A program that draws the whole screen draws it again when the size changes.
    async fn redraw(&self) {
        let (cols, rows) = *lock(&self.size);
        let _ = pty::resize(&self.master, cols, rows - 1);
        tokio::time::sleep(Duration::from_millis(40)).await;
        // It may have another size by now.
        let (cols, rows) = *lock(&self.size);
        let _ = pty::resize(&self.master, cols, rows);
    }
}

async fn show(shell: Arc<Shell>, events: mpsc::Sender<PaneEvent>, again: Arc<Notify>) {
    let mut printed = shell.printed.subscribe();
    let snapshot = |data: Vec<u8>| {
        let (cols, rows) = *lock(&shell.size);
        PaneEvent::Snapshot {
            cols,
            rows,
            data: data.into(),
        }
    };
    let mut at = 0;
    let mut whole = shell.was_open.swap(true, Ordering::AcqRel);
    if !whole && events.send(snapshot(Vec::new())).await.is_err() {
        return;
    }
    loop {
        if std::mem::take(&mut whole) {
            let (data, end, full) = {
                let s = lock(&shell.screen);
                let (data, end) = s.whole();
                (data, end, s.now.alternate())
            };
            at = end;
            if events.send(snapshot(data)).await.is_err() {
                return;
            }
            if full {
                shell.redraw().await;
            }
        }
        // Read before the output, so that nothing printed in between is missed.
        let ended = printed.borrow_and_update().is_none();
        loop {
            let next = lock(&shell.screen).after(at);
            match next {
                Next::Nothing => break,
                Next::Output(data) => {
                    at += data.len() as u64;
                    if events.send(PaneEvent::Output(data.into())).await.is_err() {
                        return;
                    }
                }
                Next::Lost => {
                    whole = true;
                    break;
                }
            }
        }
        if whole {
            continue;
        }
        if ended {
            let _ = events.send(PaneEvent::Closed).await;
            return;
        }
        tokio::select! {
            r = printed.changed() => if r.is_err() { return },
            () = again.notified() => whole = true,
            () = events.closed() => return,
        }
    }
}

/// What a terminal says by itself when a program asks: its kind, a mode, a colour, the cursor's place.
fn is_answer(data: &[u8]) -> bool {
    match data {
        [0x1b, b'P' | b']', ..] => true,
        [0x1b, b'[', .., last] => {
            matches!(last, b'c' | b'n' | b'R' | b'y' | b't') || (*last == b'u' && data[2] == b'?')
        }
        _ => false,
    }
}

/// Pasted text without control characters, so that it can neither end the paste early nor press keys.
fn paste(text: &[u8], marked: bool) -> Bytes {
    let mut out = Vec::with_capacity(text.len() + 12);
    if marked {
        out.extend(b"\x1b[200~");
    }
    let mut before = 0;
    for &b in text {
        match b {
            b'\n' if before == b'\r' => {}
            // Enter on a keyboard.
            b'\r' | b'\n' => out.push(b'\r'),
            b'\t' => out.push(b),
            0..=0x1f | 0x7f => {}
            _ => out.push(b),
        }
        before = b;
    }
    if marked {
        out.extend(b"\x1b[201~");
    }
    out.into()
}

#[cfg(test)]
mod tests;
