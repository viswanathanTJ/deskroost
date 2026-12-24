//! Ends a program that a person picked from the process list.

use std::fs;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use deskroost_proto::ApiError;

use crate::procs::{Stat, parse_stat};

/// Asks a process to end, or stops it at once with `force`. Returns when the signal is sent; the
/// process can take its time or ignore a request. `panes` are the first processes of the tmux
/// panes, whose parent is the tmux server.
pub fn end_process(pid: u32, start_ticks: u64, force: bool, panes: &[u32]) -> Result<(), ApiError> {
    let id = libc::pid_t::try_from(pid)
        .ok()
        .filter(|p| *p > 0)
        .ok_or_else(|| ApiError::BadRequest("process number".into()))?;
    if pid == 1 {
        return refuse("This is the first process of the PC. Everything else depends on it.");
    }
    // The descriptor stays with this process even if the number goes to another one later. So the
    // start time is compared after opening.
    let process = open(id)?;
    let raw = fs::read(format!("/proc/{pid}/stat")).map_err(|_| gone())?;
    let stat = parse_stat(&raw).ok_or(ApiError::Internal)?;
    if stat.start != start_ticks || stat.ended {
        return Err(gone());
    }
    allowed(pid, &stat, panes)?;
    let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
    // SAFETY: the descriptor is open, and without extra information the pointer may be null.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            process.as_raw_fd(),
            signal,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
    if sent == 0 { Ok(()) } else { Err(failed()) }
}

fn open(pid: libc::pid_t) -> Result<OwnedFd, ApiError> {
    // SAFETY: the call takes two integers.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    match i32::try_from(fd) {
        // SAFETY: the descriptor is new and nobody else has it.
        Ok(fd) if fd >= 0 => Ok(unsafe { OwnedFd::from_raw_fd(fd) }),
        _ => Err(failed()),
    }
}

fn allowed(pid: u32, stat: &Stat<'_>, panes: &[u32]) -> Result<(), ApiError> {
    if stat.kernel {
        return refuse("This is a part of the Linux kernel and cannot be ended.");
    }
    let me = std::process::id();
    if pid == me {
        return refuse("This is DeskRoost itself. Ending it here would cut you off.");
    }
    if ancestors(me).any(|p| p == pid) {
        return refuse("DeskRoost was started by this process and would end with it.");
    }
    // A server names itself. The panes also tell, should another build of tmux not do that.
    if stat.comm.starts_with(b"tmux: server") || panes.iter().any(|p| parent(*p) == Some(pid)) {
        return refuse("This is the tmux server. Every tab and chat would end with it.");
    }
    // SAFETY: getuid cannot fail and touches no memory.
    if owner(pid).ok_or_else(gone)? != unsafe { libc::getuid() } {
        return refuse("This belongs to another user of this PC, so DeskRoost may not end it.");
    }
    Ok(())
}

fn parent(pid: u32) -> Option<u32> {
    let raw = fs::read(format!("/proc/{pid}/stat")).ok()?;
    parse_stat(&raw).map(|s| s.ppid).filter(|p| *p > 0)
}

fn ancestors(pid: u32) -> impl Iterator<Item = u32> {
    std::iter::successors(parent(pid), |p| parent(*p))
}

/// The user who started it. The owner of the folder in `/proc` is root for programs that guard
/// their memory, whoever runs them.
fn owner(pid: u32) -> Option<u32> {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let ids = status.lines().find_map(|l| l.strip_prefix("Uid:"))?;
    ids.split_whitespace().next()?.parse().ok()
}

fn refuse(why: &str) -> Result<(), ApiError> {
    Err(ApiError::Unavailable(why.into()))
}

fn gone() -> ApiError {
    ApiError::NotFound("this program has already ended".into())
}

/// What the last system call reported.
fn failed() -> ApiError {
    let e = io::Error::last_os_error();
    match e.raw_os_error() {
        // EINVAL: the number belongs to a thread, not to a process.
        Some(libc::ESRCH | libc::EINVAL) => gone(),
        Some(libc::EPERM) => ApiError::Unavailable("Linux does not let DeskRoost end this.".into()),
        _ => ApiError::Unavailable(format!("This could not be ended: {e}")),
    }
}
