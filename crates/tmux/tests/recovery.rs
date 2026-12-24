//! Lost clients, lost servers, and the death of this process.
#![allow(clippy::unwrap_used)]

mod common;

use std::process::{Command, Stdio};

use common::*;
use deskroost_tmux::{TmuxServer, TmuxSocket, TmuxTarget};

fn control_pids(t: &Tmux) -> Vec<String> {
    let all = t.run(&["list-clients", "-F", "#{client_control_mode} #{client_pid}"]);
    all.lines()
        .filter_map(|l| l.strip_prefix("1 "))
        .map(str::to_owned)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_killed_client_is_replaced() {
    let t = Tmux::with_session(80, 24, "exec cat");
    let server = t.connect().await;
    let mut stream = server.open_pane(pane("%0")).await.unwrap();
    let mut seen = Seen::default();
    seen.until(&mut stream, "snapshot", |s| s.snapshots == 1)
        .await;
    for round in 2..5 {
        let old = control_pids(&t);
        // Only the clients of this test's own server.
        assert!(
            Command::new("kill")
                .arg("-9")
                .args(&old)
                .status()
                .unwrap()
                .success()
        );
        seen.until(&mut stream, "new screen", |s| s.snapshots == round)
            .await;
        assert!(!seen.closed);
        send(&stream, format!("round{round}\n").as_bytes()).await;
        let want = format!("round{round}\r\nround{round}");
        seen.until(&mut stream, "echo", |s| s.has(&want)).await;
    }
}

/// `tmux attach -d` throws out every other client, ours included.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_detached_by_the_user_comes_back() {
    let t = Tmux::with_session(80, 24, "exec cat");
    let server = t.connect().await;
    let mut stream = server.open_pane(pane("%0")).await.unwrap();
    let mut seen = Seen::default();
    seen.until(&mut stream, "snapshot", |s| s.snapshots == 1)
        .await;
    t.run(&["detach-client", "-s", "main"]);
    seen.until(&mut stream, "new screen", |s| s.snapshots == 2)
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn panes_of_a_restarted_server_are_other_panes() {
    let t = Tmux::with_session(80, 24, "exec cat");
    let server = t.connect().await;
    let mut stream = server.open_pane(pane("%0")).await.unwrap();
    let mut seen = Seen::default();
    seen.until(&mut stream, "snapshot", |s| s.snapshots == 1)
        .await;
    // Restarted at once, so that the same id exists again.
    t.run(&["kill-server"]);
    wait_for("the socket to be free", || {
        let args = ["new-session", "-d", "-s", "main", "-x", "70", "-y", "20"];
        let program = "echo second; exec cat";
        t.run(&[&args[..], &[program]].concat())
            .is_empty()
            .then_some(())
    });
    seen.until(&mut stream, "closed", |s| s.closed).await;
    assert!(!seen.has("second"));
    let mut stream = server.open_pane(pane("%0")).await.unwrap();
    let mut seen = Seen::default();
    seen.until(&mut stream, "new server", |s| s.has("second"))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_ends_closes_its_panes() {
    let t = Tmux::with_session(80, 24, "exec cat");
    let server = t.connect().await;
    let mut stream = server.open_pane(pane("%0")).await.unwrap();
    t.run(&["kill-server"]);
    Seen::default()
        .until(&mut stream, "closed", |s| s.closed)
        .await;
    let mut tree = server.watch();
    tree.wait_for(|t| t.sessions.is_empty()).await.unwrap();
}

/// Not a test: the process that the next one kills.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "helper"]
async fn victim() {
    let name = std::env::var("DESKROOST_TMUX_TEST_SOCKET").unwrap();
    let target = TmuxTarget {
        socket: TmuxSocket::Name(name),
        config: None,
    };
    let server = TmuxServer::start(target).await.unwrap();
    let mut a = server.open_pane(pane("%0")).await.unwrap();
    let mut b = server.open_pane(pane("%1")).await.unwrap();
    next(&mut a).await;
    next(&mut b).await;
    let size = deskroost_proto::PaneInput::Size(Some((47, 38)));
    a.input.send(size).await.unwrap();
    send(&a, b"from the victim\n").await;
    loop {
        next(&mut b).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn killing_this_process_leaves_everything_running() {
    let t = Tmux::with_session(80, 24, "exec cat");
    let count = t.path("count");
    let busy = format!(
        "while :; do yes | head -c 200000; printf x >> '{}'; done",
        count.display()
    );
    t.session("busy", 80, 24, &busy);
    let panes = || {
        t.run(&[
            "list-panes",
            "-a",
            "-F",
            "#{session_name} #{pane_id} #{pane_pid} #{pane_dead}",
        ])
    };
    let before = panes();
    let size = || t.format("%0", "#{window_width}x#{window_height} #{@deskroost-size}");
    let _terminal = Terminal::attach(&t, "main", 100, 31);
    wait_for("the size of the terminal", || {
        (size() == "100x30 ").then_some(())
    });
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "victim", "--ignored"])
        .env("DESKROOST_TMUX_TEST_SOCKET", &t.name)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_async("victim at work", || {
        t.run(&["capture-pane", "-p", "-t", "%0"])
            .contains("from the victim")
            .then_some(())
    })
    .await;
    wait_async("the size of the viewer", || {
        (size() == "47x38 1").then_some(())
    })
    .await;
    assert_eq!(control_pids(&t).len(), 2);
    child.kill().unwrap(); // SIGKILL: no chance to clean up.
    child.wait().unwrap();
    wait_async("its clients to leave", || {
        control_pids(&t).is_empty().then_some(())
    })
    .await;
    assert_eq!(panes(), before);
    wait_async("the size to come back", || {
        (size() == "100x30 ").then_some(())
    })
    .await;
    let written = || std::fs::metadata(&count).map_or(0, |m| m.len());
    let now = written();
    wait_async("the flooding program to go on", || {
        (written() > now + 20).then_some(())
    })
    .await;
    t.run(&["send-keys", "-t", "%0", "still here", "Enter"]);
    wait_async("program", || {
        t.run(&["capture-pane", "-p", "-t", "%0"])
            .matches("still here")
            .nth(1)
            .map(|_| ())
    })
    .await;
}
