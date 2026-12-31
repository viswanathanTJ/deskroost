//! Shows and types into existing tmux panes through tmux control mode.
//!
//! Attaching is never invisible to tmux, so this crate keeps the footprint small: no window size is
//! ever sent, the session environment is left alone, a server is started only for `new_session`, and a session gets a
//! client only while one of its panes is open. One client always stays attached somewhere, because
//! tmux reports changes only to attached clients.
//!
//! See docs/superpowers/specs/2026-12-23-deskroost-backend-design.md

mod client;
mod core;
mod keys;
mod snapshot;
mod track;
mod tree;
mod wire;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use deskroost_proto::{ApiError, PaneId, PaneStream, TmuxSessionId, TmuxTree, WindowId};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot, watch};

/// Which tmux server to use. There is no default: the caller always names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TmuxTarget {
    pub socket: TmuxSocket,
    /// Passed as `-f`. Only useful to tests, because this crate never starts a server.
    pub config: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TmuxSocket {
    /// `tmux -L name`. The user's ordinary server is called `default`.
    Name(String),
    /// `tmux -S path`.
    Path(PathBuf),
}

impl TmuxTarget {
    fn command(&self) -> Command {
        // `attach` would otherwise start a server when none is running.
        self.with(&["-u", "-N"])
    }

    /// A command that may start the server, which keeps this environment for all its shells. What
    /// systemd set for this program alone would mislead them.
    fn starting(&self) -> Command {
        let mut c = self.with(&["-u"]);
        for name in [
            "INVOCATION_ID",
            "JOURNAL_STREAM",
            "SYSTEMD_EXEC_PID",
            "MANAGERPID",
            "NOTIFY_SOCKET",
            "MEMORY_PRESSURE_WATCH",
            "MEMORY_PRESSURE_WRITE",
        ] {
            c.env_remove(name);
        }
        c
    }

    fn with(&self, flags: &[&str]) -> Command {
        let (flag, value) = match &self.socket {
            TmuxSocket::Name(name) => ("-L", OsString::from(name)),
            TmuxSocket::Path(path) => ("-S", path.clone().into_os_string()),
        };
        let mut c = Command::new("tmux");
        c.env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .args(flags)
            .arg(flag)
            .arg(value)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        if let Some(config) = &self.config {
            c.arg("-f").arg(config);
        }
        c
    }
}

/// A connection to one tmux server. Clones share it. When the last clone is dropped every
/// [`PaneStream`] ends and the control clients detach; sessions keep running.
#[derive(Clone)]
pub struct TmuxServer {
    target: TmuxTarget,
    opens: mpsc::Sender<core::Open>,
    tree: watch::Receiver<TmuxTree>,
}

impl TmuxServer {
    /// Fails only when the `tmux` program is missing or too old. A server that is not running yet is
    /// picked up when it appears.
    pub async fn start(target: TmuxTarget) -> anyhow::Result<Self> {
        if let TmuxSocket::Name(name) = &target.socket {
            ensure!(
                !name.is_empty() && !name.contains(['/', '\0']),
                "bad tmux socket name"
            );
        }
        let out = Command::new("tmux")
            .arg("-V")
            .output()
            .await
            .context("cannot run tmux")?;
        let version = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if let Some(v) = parse_version(&version)
            && v < (3, 4)
        {
            bail!("{version} is too old, 3.4 or later is needed");
        }
        let (opens, opens_rx) = mpsc::channel(16);
        let (tree_tx, tree) = watch::channel(TmuxTree::default());
        let spawner = client::Spawner::new().context("cannot start a thread")?;
        tokio::spawn(core::run(target.clone(), spawner, opens_rx, tree_tx));
        Ok(Self {
            target,
            opens,
            tree,
        })
    }

    /// The last known tree. Empty while no server is running.
    pub fn tree(&self) -> TmuxTree {
        self.tree.borrow().clone()
    }

    pub fn watch(&self) -> watch::Receiver<TmuxTree> {
        self.tree.clone()
    }

    /// The first event is a [`PaneEvent::Snapshot`](deskroost_proto::PaneEvent::Snapshot).
    ///
    /// Output is raw, so it includes questions to the terminal such as `ESC [ c`. tmux has already
    /// answered them. A viewer must not, or the program reads the answer as typed keys.
    pub async fn open_pane(&self, pane: PaneId) -> Result<PaneStream, ApiError> {
        // The id goes into tmux commands, so only `%` and digits may pass.
        let id = wire::id(b'%', pane.0.as_bytes())
            .ok_or_else(|| ApiError::BadRequest("pane id".into()))?;
        let (reply, result) = oneshot::channel();
        self.opens
            .send(core::Open { pane: id, reply })
            .await
            .map_err(|_| ApiError::Internal)?;
        result.await.map_err(|_| ApiError::Internal)?
    }

    /// A window at the first free number, in `folder` or the one `beside` is in now. Attached terminals keep
    /// showing what they show.
    pub async fn new_window(
        &self,
        session: &TmuxSessionId,
        beside: &PaneId,
        folder: Option<&str>,
    ) -> Result<PaneId, ApiError> {
        let id = wire::id(b'$', session.0.as_bytes())
            .ok_or_else(|| ApiError::BadRequest("session id".into()))?;
        self.create(&["new-window", "-t", &format!("${id}:")], beside, folder)
            .await
    }

    /// A session of its own, which nobody is attached to. tmux names it with the next free number.
    /// A server is started when none runs.
    pub async fn new_session(&self, folder: &str) -> Result<PaneId, ApiError> {
        let folder = literal(folder);
        let args = ["new-session", "-d", "-P", "-F", "#{pane_id}", "-c", &folder];
        let made = Self::output(self.target.starting(), &args).await?;
        wire::id(b'%', made.as_bytes()).ok_or(ApiError::Internal)?;
        Ok(PaneId(made))
    }

    /// A pane below or to the right of `pane`, in the folder that pane is in now. The active pane
    /// stays active.
    pub async fn split_pane(&self, pane: &PaneId, below: bool) -> Result<PaneId, ApiError> {
        let side = if below { "-v" } else { "-h" };
        self.create(&["split-window", side, "-t", &pane.0], pane, None)
            .await
    }

    /// Right before or after another window of the same session. Attached terminals keep showing
    /// what they show.
    pub async fn move_window(
        &self,
        window: &WindowId,
        beside: &WindowId,
        after: bool,
    ) -> Result<(), ApiError> {
        let (session, active) = self.place_of(window).await?;
        let (other, _) = self.place_of(beside).await?;
        if session != other {
            return Err(ApiError::BadRequest("not in the same session".into()));
        }
        if window == beside {
            return Ok(());
        }
        let source = format!("{session}:{}", window.0);
        let target = format!("{session}:{}", beside.0);
        let side = if after { "-a" } else { "-b" };
        let mut args = vec!["move-window", side, "-s", &source, "-t", &target];
        // Without it tmux shows the moved window, which is right only for the one in view.
        if !active {
            args.push("-d");
        }
        self.once(&args).await.map(drop)
    }

    /// The session of a window, and whether it is the one in view there.
    async fn place_of(&self, window: &WindowId) -> Result<(String, bool), ApiError> {
        wire::id(b'@', window.0.as_bytes())
            .ok_or_else(|| ApiError::BadRequest("window id".into()))?;
        let format = "#{window_id} #{session_id} #{window_active}";
        let found = self
            .once(&["display-message", "-p", "-t", &window.0, format])
            .await?;
        let mut parts = found.split(' ');
        match (parts.next(), parts.next(), parts.next()) {
            (Some(id), Some(session), Some(active)) if id == window.0 => {
                Ok((session.to_owned(), active == "1"))
            }
            _ => Err(ApiError::NotFound(format!("window {}", window.0))),
        }
    }

    /// Ends every program in the window. With its last window a session ends, and tmux detaches the
    /// terminals attached to it unless `detach-on-destroy` says otherwise. The server ends with its
    /// last session.
    pub async fn close_window(&self, window: &WindowId) -> Result<(), ApiError> {
        wire::id(b'@', window.0.as_bytes())
            .ok_or_else(|| ApiError::BadRequest("window id".into()))?;
        self.close("kill-window", &window.0).await
    }

    /// The visible part of a pane, with colour codes.
    pub async fn screen(&self, pane: &PaneId) -> Result<String, ApiError> {
        wire::id(b'%', pane.0.as_bytes()).ok_or_else(|| ApiError::BadRequest("pane id".into()))?;
        self.once(&["capture-pane", "-e", "-p", "-t", &pane.0])
            .await
    }

    /// With its last pane a window closes, as in [`close_window`](Self::close_window).
    pub async fn close_pane(&self, pane: &PaneId) -> Result<(), ApiError> {
        wire::id(b'%', pane.0.as_bytes()).ok_or_else(|| ApiError::BadRequest("pane id".into()))?;
        self.close("kill-pane", &pane.0).await
    }

    async fn close(&self, command: &str, target: &str) -> Result<(), ApiError> {
        match self.once(&[command, "-t", target]).await {
            Ok(_) => Ok(()),
            // Everything on a server ends with it.
            Err(ApiError::Unavailable(why)) if why.starts_with("no server running") => {
                Err(ApiError::NotFound(why))
            }
            Err(e) => Err(e),
        }
    }

    /// tmux-continuum saves the tabs from the status line, which tmux draws only for ordinary
    /// terminals. Without one this runs its command, which looks itself whether it is time to save.
    pub async fn save_layout(&self) -> Result<(), ApiError> {
        let clients = self
            .once(&["list-clients", "-F", "#{client_control_mode}"])
            .await?;
        if clients.lines().any(|control| control == "0") {
            return Ok(());
        }
        let status = self.once(&["show-options", "-gqv", "status-right"]).await?;
        let Some(command) = continuum(&status) else {
            return Ok(());
        };
        // Whatever it says or returns, tmux would show over a pane.
        let quiet = format!("{{ {command}; }} >/dev/null 2>&1; exit 0");
        self.once(&["run-shell", "-b", &quiet]).await.map(drop)
    }

    /// Tells one run of the server from another. After a restart of the PC its ids start again.
    pub async fn run_of_server(&self) -> Result<String, ApiError> {
        self.once(&["display-message", "-p", "#{pid} #{start_time}"])
            .await
    }

    /// The program that a pane was opened with. `None` when there is no such pane.
    pub async fn program_in(&self, pane: &PaneId) -> Result<Option<u32>, ApiError> {
        let all = self
            .once(&["list-panes", "-a", "-F", "#{pane_id} #{pane_pid}"])
            .await?;
        let mut all = all.lines().filter_map(|l| l.split_once(' '));
        let found = all.find(|(id, _)| *id == pane.0);
        Ok(found.and_then(|(_, pid)| pid.parse().ok()))
    }

    /// The panes that ordinary terminals show right now.
    pub async fn in_view(&self) -> Vec<PaneId> {
        let format = "#{client_control_mode} #{pane_id}";
        let all = self.once(&["list-clients", "-F", format]).await;
        let all = all.unwrap_or_default();
        let shown = all.lines().filter_map(|l| l.strip_prefix("0 "));
        shown.map(|id| PaneId(id.to_owned())).collect()
    }

    /// Makes the windows of these panes as high as tmux makes a new one. A window keeps the size of who
    /// looked at it last, and in a low one Claude Code leaves out what the chat view reads from it.
    /// Those that somebody looks at keep their size.
    pub async fn make_room(&self, panes: &[PaneId]) {
        const ROWS: u16 = 24;
        let tree = self.tree();
        let in_terminals: Vec<&WindowId> = tree
            .sessions
            .iter()
            .filter(|s| s.other_clients > 0)
            .flat_map(|s| s.windows.iter().map(|w| &w.id))
            .collect();
        let low = tree.sessions.iter().flat_map(|s| &s.windows).filter(|w| {
            w.rows < ROWS
                && w.panes.iter().any(|p| panes.contains(&p.id))
                && !in_terminals.contains(&&w.id)
        });
        for w in low {
            let id = &w.id.0;
            // tmux itself checks it, because the list of windows may be a moment old.
            let free = "#{?#{@deskroost-size},0,#{!=:#{window-size},manual}}";
            let grow =
                format!("resize-window -t {id} -y {ROWS} ; set-option -wqu -t {id} window-size");
            if let Err(e) = self.once(&["if-shell", "-F", "-t", id, free, &grow]).await {
                tracing::debug!("a low window stays low: {e:?}");
            }
        }
    }

    /// These are rare, so a `tmux` of their own is fine, and no command line has to be quoted.
    async fn create(
        &self,
        command: &[&str],
        beside: &PaneId,
        chosen: Option<&str>,
    ) -> Result<PaneId, ApiError> {
        wire::id(b'%', beside.0.as_bytes())
            .ok_or_else(|| ApiError::BadRequest("pane id".into()))?;
        // tmux would expand `-c '#{pane_current_path}'` for the active pane, which can be another.
        let folder = ["#{pane_id}", "#{pane_current_path}"].join(" ");
        let found = self
            .once(&["display-message", "-p", "-t", &beside.0, &folder])
            .await?;
        let folder = found
            .strip_prefix(&format!("{} ", beside.0))
            .ok_or_else(|| ApiError::NotFound(format!("pane {}", beside.0)))?;
        let folder = literal(chosen.unwrap_or(folder));
        let mut args = command.to_vec();
        args.extend(["-d", "-P", "-F", "#{pane_id}"]);
        if !folder.is_empty() {
            args.extend(["-c", &folder]);
        }
        let made = self.once(&args).await?;
        wire::id(b'%', made.as_bytes()).ok_or(ApiError::Internal)?;
        Ok(PaneId(made))
    }

    async fn once(&self, args: &[&str]) -> Result<String, ApiError> {
        Self::output(self.target.command(), args).await
    }

    async fn output(mut command: Command, args: &[&str]) -> Result<String, ApiError> {
        command.args(args).stderr(Stdio::piped());
        let out = tokio::time::timeout(Duration::from_secs(5), command.output())
            .await
            .map_err(|_| ApiError::Unavailable("tmux does not answer".into()))?
            .map_err(|e| ApiError::Unavailable(format!("cannot run tmux: {e}")))?;
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            return Ok(text.strip_suffix('\n').unwrap_or(&text).to_owned());
        }
        let why = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        Err(if why.starts_with("can't find") {
            ApiError::NotFound(why)
        } else {
            ApiError::Unavailable(why)
        })
    }
}

/// A folder as a tmux argument. tmux expands formats in it, `#(command)` included, and takes a last
/// `;` for the end of the command.
fn literal(folder: &str) -> String {
    let mut s = folder.replace('#', "##");
    if s.ends_with(';') {
        s.insert(s.len() - 1, '\\');
    }
    s
}

/// What tmux-continuum put in the status line. It does so only when it wants to save.
fn continuum(status: &str) -> Option<&str> {
    status
        .split("#(")
        .skip(1)
        .filter_map(|s| Some(s.split_once(')')?.0))
        .find(|c| c.ends_with("/continuum_save.sh"))
}

/// `tmux 3.6a`, `tmux next-3.8`. `None` for anything else, such as OpenBSD's own numbering.
fn parse_version(text: &str) -> Option<(u32, u32)> {
    let v = text.strip_prefix("tmux ")?;
    let v = v.strip_prefix("next-").unwrap_or(v);
    let (major, minor) = v.split_once('.')?;
    let minor = minor.split(|c: char| !c.is_ascii_digit()).next()?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::{continuum, parse_version};

    #[test]
    fn the_command_that_saves() {
        let save = "/home/a/.tmux/plugins/tmux-continuum/scripts/continuum_save.sh";
        let status = format!("#(date) #({save})#[fg=red] %H:%M #(uptime)");
        assert_eq!(continuum(&status), Some(save));
        assert_eq!(continuum("#(date) /continuum_save.sh %H:%M"), None);
        assert_eq!(continuum(""), None);
    }

    #[test]
    fn versions() {
        assert_eq!(parse_version("tmux 3.6"), Some((3, 6)));
        assert_eq!(parse_version("tmux 3.8a"), Some((3, 8)));
        assert_eq!(parse_version("tmux next-3.9"), Some((3, 9)));
        assert_eq!(parse_version("tmux openbsd-7.8"), None);
    }
}
