//! Ends real processes, all of them started here.
#![allow(clippy::unwrap_used)]

use std::io::{BufRead, BufReader};
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use deskroost_metrics::{Metrics, MetricsConfig, end_process};
use deskroost_proto::ApiError;

struct Program(Child);

impl Program {
    /// Returns once the script has printed a line.
    fn start(script: &str) -> Self {
        let mut c = Command::new("bash");
        let mut child = c
            .args(["-c", script])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        let out = child.stdout.take().unwrap();
        BufReader::new(out).read_line(&mut line).unwrap();
        Self(child)
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }

    fn signal(&mut self) -> Option<i32> {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                return status.signal();
            }
            assert!(Instant::now() < end, "still running");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_ticks(pid: u32) -> u64 {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let after_name = stat.rsplit_once(')').unwrap().1;
    after_name
        .split_whitespace()
        .nth(19)
        .unwrap()
        .parse()
        .unwrap()
}

fn refused(r: Result<(), ApiError>, why: &str) {
    match r {
        Err(ApiError::Unavailable(text)) => assert!(text.contains(why), "{text}"),
        other => panic!("{why}: {other:?}"),
    }
}

#[test]
fn a_program_is_asked_first() {
    let mut p = Program::start("echo; exec sleep 100");
    end_process(p.pid(), start_ticks(p.pid()), false, &[]).unwrap();
    assert_eq!(p.signal(), Some(libc::SIGTERM));
}

#[test]
fn one_that_ignores_the_request_needs_force() {
    let mut p = Program::start("trap '' TERM; echo; while :; do sleep 0.05; done");
    let start = start_ticks(p.pid());
    end_process(p.pid(), start, false, &[]).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(p.0.try_wait().unwrap().is_none());
    end_process(p.pid(), start, true, &[]).unwrap();
    assert_eq!(p.signal(), Some(libc::SIGKILL));
}

#[test]
fn a_wrong_start_time_or_an_ended_program_is_not_found() {
    let mut p = Program::start("echo; exec sleep 100");
    let (pid, start) = (p.pid(), start_ticks(p.pid()));
    for wrong in [start + 1, start - 1, 0] {
        let r = end_process(pid, wrong, true, &[]);
        assert!(matches!(r, Err(ApiError::NotFound(_))), "{r:?}");
    }
    assert!(p.0.try_wait().unwrap().is_none());

    // Ended, but not yet collected by its parent, which is this test.
    let dir = tempfile::tempdir().unwrap();
    let m = Metrics::start(MetricsConfig::new(dir.path().join("m.db"))).unwrap();
    let listed = |m: &Metrics| m.processes().unwrap().iter().any(|x| x.pid == pid);
    assert!(listed(&m));
    p.0.kill().unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while listed(&m) {
        assert!(Instant::now() < end, "an ended program stays in the list");
    }
    let r = end_process(pid, start, false, &[]);
    assert!(matches!(r, Err(ApiError::NotFound(_))), "{r:?}");
    p.0.wait().unwrap();
    let r = end_process(pid, start, false, &[]);
    assert!(matches!(r, Err(ApiError::NotFound(_))), "{r:?}");
}

#[test]
fn what_dev_needs_is_refused() {
    let me = std::process::id();
    refused(end_process(1, start_ticks(1), true, &[]), "first process");
    refused(
        end_process(me, start_ticks(me), true, &[]),
        "DeskRoost itself",
    );
    let parent = std::os::unix::process::parent_id();
    refused(
        end_process(parent, start_ticks(parent), true, &[]),
        "started by this",
    );
    // Process 2 starts all kernel threads.
    refused(end_process(2, start_ticks(2), true, &[]), "kernel");
    for bad in [0, u32::MAX] {
        let r = end_process(bad, 1, true, &[]);
        assert!(matches!(r, Err(ApiError::BadRequest(_))), "{r:?}");
    }
}

#[test]
fn the_parent_of_a_pane_and_other_users_are_refused() {
    let mut server = Program::start("sleep 100 & echo; wait");
    let children = format!("/proc/{0}/task/{0}/children", server.pid());
    let pane: u32 = std::fs::read_to_string(children)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let start = start_ticks(server.pid());
    refused(
        end_process(server.pid(), start, true, &[pane]),
        "tmux server",
    );
    assert!(server.0.try_wait().unwrap().is_none());
    end_process(pane, start_ticks(pane), true, &[pane]).unwrap();
    server.signal();

    let others = std::fs::read_dir("/proc").unwrap().find_map(|e| {
        let pid: u32 = e.ok()?.file_name().to_str()?.parse().ok()?;
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        let root = status.contains("\nUid:\t0\t0\t0\t0\n");
        // Only a program of its own: kernel threads have no memory.
        (pid > 2 && root && status.contains("VmRSS:")).then_some(pid)
    });
    // A container can lack one.
    if let Some(pid) = others {
        refused(
            end_process(pid, start_ticks(pid), false, &[]),
            "another user",
        );
    }
}
