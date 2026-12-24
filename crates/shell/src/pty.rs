//! One shell on a pseudo terminal of its own.

use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// Set by systemd for the service itself, or by a terminal around it.
const NOT_FOR_SHELLS: [&str; 14] = [
    "TMUX",
    "TMUX_PANE",
    "INVOCATION_ID",
    "JOURNAL_STREAM",
    "SYSTEMD_EXEC_PID",
    "MANAGERPID",
    "NOTIFY_SOCKET",
    "LISTEN_FDS",
    "LISTEN_PID",
    "LISTEN_FDNAMES",
    "MEMORY_PRESSURE_WATCH",
    "MEMORY_PRESSURE_WRITE",
    "RUST_LOG",
    "COLUMNS",
];

fn ok(result: libc::c_int) -> io::Result<()> {
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Both ends. Neither is passed on to programs that are started meanwhile.
fn pair() -> io::Result<(File, OwnedFd)> {
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    // SAFETY: a plain call. The result is checked and then owned here alone.
    let master = unsafe { libc::posix_openpt(flags) };
    ok(master)?;
    // SAFETY: `master` is open and nobody else has it.
    let master = unsafe { File::from_raw_fd(master) };
    let mut name = [0; 128];
    // SAFETY: `master` is open, and `name` is as long as said.
    unsafe {
        ok(libc::grantpt(master.as_raw_fd()))?;
        ok(libc::unlockpt(master.as_raw_fd()))?;
        let e = libc::ptsname_r(master.as_raw_fd(), name.as_mut_ptr(), name.len());
        if e != 0 {
            return Err(io::Error::from_raw_os_error(e));
        }
    }
    // SAFETY: `ptsname_r` has written a C string.
    let slave = unsafe { libc::open(name.as_ptr(), flags) };
    ok(slave)?;
    // SAFETY: `slave` is open and nobody else has it.
    Ok((master, unsafe { OwnedFd::from_raw_fd(slave) }))
}

pub(crate) fn resize(master: &File, cols: u16, rows: u16) -> io::Result<()> {
    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: the fd is open and `size` lives through the call.
    ok(unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ, &raw const size) })
}

/// The user's own shell.
pub(crate) fn usual() -> PathBuf {
    std::env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|s| s.is_absolute() && s.is_file())
        .unwrap_or_else(|| "/bin/sh".into())
}

pub(crate) fn start(
    shell: &Path,
    folder: &Path,
    cols: u16,
    rows: u16,
) -> io::Result<(File, Child)> {
    let (master, slave) = pair()?;
    resize(&master, cols, rows)?;
    let mut command = Command::new(shell);
    // A login shell, as in tmux: it reads the files that set PATH.
    command
        .arg("-l")
        .current_dir(folder)
        .env("PWD", folder)
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .env("TERM_PROGRAM", "DeskRoost")
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave));
    for name in NOT_FOR_SHELLS {
        command.env_remove(name);
    }
    // SAFETY: only calls that are allowed between fork and exec.
    unsafe {
        command.pre_exec(|| {
            ok(libc::setsid())?;
            ok(libc::ioctl(0, libc::TIOCSCTTY, 0))?;
            // Threads of this program block some signals, and a shell would inherit that.
            let mut none = std::mem::zeroed();
            libc::sigemptyset(&raw mut none);
            ok(libc::sigprocmask(
                libc::SIG_SETMASK,
                &raw const none,
                std::ptr::null_mut(),
            ))
        });
    }
    Ok((master, command.spawn()?))
}

/// The process group that has the terminal now.
pub(crate) fn front(master: &File) -> Option<i32> {
    // SAFETY: the fd is open.
    let group = unsafe { libc::tcgetpgrp(master.as_raw_fd()) };
    (group > 0).then_some(group)
}

/// What the kernel does when a terminal window closes.
pub(crate) fn hang_up(group: i32) {
    if group > 1 {
        // SAFETY: plain calls. A group that is gone is no problem.
        unsafe {
            libc::kill(-group, libc::SIGHUP);
            libc::kill(-group, libc::SIGCONT);
        }
    }
}
