//! One `tmux -C attach` process.

use std::io;
use std::os::unix::process::CommandExt;
use std::process::Stdio;
use std::sync::mpsc as blocking;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;

use crate::TmuxTarget;
use crate::core::Msg;
use crate::wire::Parser;

pub struct Handle {
    /// Command lines. Dropping it detaches the client.
    pub lines: mpsc::Sender<String>,
    pub pid: u32,
}

/// Starts processes that die with this one.
///
/// When a control client's reader is gone while output is queued, tmux waits for that output to
/// drain before it drops the client, which is forever. Until then it also stops reading the pane, so
/// the user's program would hang because DeskRoost was killed. If the client process itself ends, tmux
/// drops it at once.
///
/// The kernel sends the signal when the thread that started the process ends, so one thread does
/// all of it and lives as long as this value.
pub struct Spawner(blocking::Sender<Job>);

type Job = (Command, blocking::Sender<io::Result<Child>>);

impl Spawner {
    /// Must be called inside a tokio runtime.
    pub fn new() -> io::Result<Self> {
        let (jobs, queue) = blocking::channel::<Job>();
        let runtime = tokio::runtime::Handle::current();
        std::thread::Builder::new()
            .name("tmux-clients".into())
            .spawn(move || {
                let _runtime = runtime.enter();
                for (mut command, reply) in queue {
                    // Fails only when the core has ended.
                    let _ = reply.send(command.spawn());
                }
            })?;
        Ok(Self(jobs))
    }

    fn spawn(&self, mut command: Command) -> io::Result<Child> {
        let parent = std::process::id();
        // SAFETY: only system calls between fork and exec.
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    return Err(io::Error::last_os_error());
                }
                // The parent may have died before the call above.
                if u32::try_from(libc::getppid()) != Ok(parent) {
                    return Err(io::ErrorKind::BrokenPipe.into());
                }
                Ok(())
            });
        }
        let (reply, child) = blocking::channel();
        let ended = || io::Error::other("the client thread ended");
        self.0.send((command, reply)).map_err(|_| ended())?;
        child.recv().map_err(|_| ended())?
    }
}

/// Gives marked windows back to the other terminals once the returned pipe is closed, which also
/// happens when this process is killed. So nobody is left with a window that ignores their screen.
pub fn undo_sizes(target: &TmuxTarget) -> io::Result<std::process::ChildStdin> {
    const SCRIPT: &str = r##"trap '' TERM INT HUP; cat >/dev/null
"$@" list-windows -a -F '#{?#{@deskroost-size},#{window_id},}' | while read -r w; do
    [ -n "$w" ] && "$@" set-option -wqu -t "$w" @deskroost-size \; set-option -wqu -t "$w" window-size
done"##;
    let tmux = target.command();
    let tmux = tmux.as_std();
    let mut command = std::process::Command::new("sh");
    command
        .args(["-c", SCRIPT, "sh"])
        .arg(tmux.get_program())
        .args(tmux.get_args())
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let mut child = command.spawn()?;
    let pipe = child.stdin.take();
    std::thread::spawn(move || child.wait());
    pipe.ok_or_else(|| io::Error::other("no pipe to sh"))
}

/// Starts a client. Everything tmux says arrives as [`Msg::Client`], and [`Msg::ClientGone`] last.
pub fn spawn(
    spawner: &Spawner,
    target: &TmuxTarget,
    session: u32,
    id: u64,
    core: mpsc::Sender<Msg>,
) -> io::Result<Handle> {
    let mut command = target.command();
    command
        // -E keeps the session environment. pause-after bounds what tmux stores for us, in seconds.
        .args(["-C", "attach-session", "-E", "-f"])
        .args(["ignore-size,pause-after=1", "-t", &format!("${session}")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut child = spawner.spawn(command)?;
    let pid = child.id().unwrap_or(0);
    let missing = || io::Error::other("no pipe to tmux");
    let mut stdin = child.stdin.take().ok_or_else(missing)?;
    let mut stdout = child.stdout.take().ok_or_else(missing)?;

    // Bounded by what the core allows in flight. Full means tmux stopped reading commands.
    let (lines, mut queue) = mpsc::channel::<String>(256);
    tokio::spawn(async move {
        while let Some(mut line) = queue.recv().await {
            line.push('\n');
            if stdin.write_all(line.as_bytes()).await.is_err() {
                break;
            }
        }
    });
    tokio::spawn(async move {
        let mut parser = Parser::default();
        let mut buf = vec![0; 64 * 1024];
        while let Ok(n @ 1..) = stdout.read(&mut buf).await {
            let events = parser.feed(&buf[..n]);
            if !events.is_empty() && core.send(Msg::Client { id, events }).await.is_err() {
                break;
            }
        }
        // Fails only when the core has ended.
        let _ = core.send(Msg::ClientGone { id }).await;
        drop(stdout);
        if tokio::time::timeout(Duration::from_secs(2), child.wait())
            .await
            .is_err()
        {
            // This is only our own client. The server and its sessions are separate processes.
            let _ = child.kill().await;
        }
    });
    Ok(Handle { lines, pid })
}
