//! Watching leaves no mark on the tmux server.
#![allow(clippy::unwrap_used)]

mod common;

use common::*;

/// Everything a user could notice, except what attaching always changes.
fn state(t: &Tmux) -> String {
    let mut all = t.run(&["list-panes", "-a", "-F",
        "#{session_name} #{window_id} #{window_index} #{window_width}x#{window_height} #{window_layout} \
         #{window_active} #{pane_id} #{pane_active} #{pane_pid} #{pane_in_mode} #{pane_dead}"]);
    for session in t.run(&["list-sessions", "-F", "#{session_name}"]).lines() {
        all += &format!(
            "\n{session}\n{}",
            t.run(&["show-environment", "-t", session])
        );
        all += &t.run(&["show-options", "-t", session]);
    }
    all + &t.run(&["show-options", "-g"])
        + &t.run(&["show-options", "-s"])
        + &t.run(&["show-hooks", "-g"])
}

async fn view_everything(t: &Tmux) {
    let before = state(t);
    let server = t.connect().await;
    let ids = t.run(&["list-panes", "-a", "-F", "#{pane_id}"]);
    let mut open = Vec::new();
    for id in ids.lines() {
        let mut stream = server.open_pane(pane(id)).await.unwrap();
        next(&mut stream).await;
        open.push(stream);
        assert_eq!(state(t), before, "while {id} is open");
    }
    drop(open);
    wait_async("clients to leave", || {
        (control_clients(t) <= 1).then_some(())
    })
    .await;
    assert_eq!(state(t), before, "after closing");
    drop(server);
    wait_async("last client to leave", || {
        (control_clients(t) == 0).then_some(())
    })
    .await;
    assert_eq!(state(t), before, "after the end");
}

fn control_clients(t: &Tmux) -> usize {
    t.run(&["list-clients", "-F", "#{client_control_mode}"])
        .lines()
        .filter(|l| *l == "1")
        .count()
}

fn sample() -> Tmux {
    let t = Tmux::with_session(133, 41, "exec sleep 1000");
    t.run(&["split-window", "-h", "-t", "main", "exec sleep 1000"]);
    t.run(&["select-pane", "-t", "%0"]);
    t.run(&["new-window", "-d", "-t", "main", "exec sleep 1000"]);
    t.session("second", 77, 19, "exec sleep 1000");
    t.run(&["set-environment", "-t", "main", "DISPLAY", ":test"]);
    t.run(&["set-environment", "-t", "main", "SSH_AUTH_SOCK", "/test"]);
    t
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_changes_without_other_clients() {
    view_everything(&sample()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_changes_beside_an_ordinary_client() {
    let t = sample();
    let _terminal = Terminal::attach(&t, "main", 120, 35);
    view_everything(&t).await;
}

/// With `window-size latest` tmux follows the newest client, which is now ours.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_changes_beside_two_clients_of_different_sizes() {
    let t = sample();
    let big = Terminal::attach(&t, "main", 150, 45);
    let _small = Terminal::attach(&t, "main", 100, 30);
    view_everything(&t).await;
    // And the ordinary clients keep control of the size.
    let server = t.connect().await;
    let mut stream = server.open_pane(pane("%0")).await.unwrap();
    next(&mut stream).await;
    big.resize(140, 44);
    wait_async("resize", || {
        (t.format("main", "#{window_width}x#{window_height}") == "140x43").then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn every_size_policy_is_left_alone() {
    for policy in ["largest", "smallest", "manual", "latest"] {
        let t = sample();
        t.run(&["set-option", "-g", "window-size", policy]);
        t.run(&["set-option", "-g", "aggressive-resize", "on"]);
        view_everything(&t).await;
    }
}

/// A bare `tmux attach` goes to the most recent session, and must still do so.
#[tokio::test(flavor = "multi_thread")]
async fn waiting_for_changes_does_not_redirect_a_bare_attach() {
    let t = Tmux::with_session(80, 24, "exec sleep 1000");
    std::thread::sleep(std::time::Duration::from_millis(1100)); // Activity has whole seconds.
    t.session("recent", 80, 24, "exec sleep 1000");
    let _server = t.connect().await;
    wait_async("watching", || (control_clients(&t) == 1).then_some(())).await;
    let on = t.run(&["list-clients", "-F", "#{session_name}"]);
    assert_eq!(
        on, "main",
        "the watcher sits on the session the user would not get"
    );
    let _terminal = Terminal::attach(&t, "", 80, 24);
    assert!(
        t.run(&["list-clients", "-F", "#{session_name}"])
            .contains("recent")
    );
}

/// Pausing must not become blocking: with only control clients attached, tmux stops reading panes
/// that are switched off or not drained.
#[tokio::test(flavor = "multi_thread")]
async fn programs_nobody_looks_at_keep_running() {
    let t = Tmux::with_session(80, 24, "exec cat");
    let count = |n: u32| {
        std::fs::metadata(t.path(&format!("count{n}")))
            .map(|m| m.len())
            .unwrap_or(0)
    };
    for n in 0..2 {
        let file = t.path(&format!("count{n}"));
        let program = format!(
            "while :; do yes | head -c 200000; printf x >> '{}'; done",
            file.display()
        );
        t.run(&["split-window", "-d", "-t", "main", &program]);
    }
    let server = t.connect().await;
    let mut stream = server.open_pane(pane("%0")).await.unwrap();
    next(&mut stream).await;
    // One was never opened, the other was opened and closed.
    let mut other = server.open_pane(pane("%2")).await.unwrap();
    next(&mut other).await;
    drop(other);
    for n in 0..2 {
        let now = count(n);
        wait_async("program to go on", || (count(n) > now + 20).then_some(())).await;
    }
    // And one whose viewer stopped reading.
    let _stalled = server.open_pane(pane("%1")).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let now = count(0);
    wait_async("program of a stalled viewer", || {
        (count(0) > now + 20).then_some(())
    })
    .await;
}

/// What cannot be avoided: tmux counts our client as a focused terminal. A program that asked for
/// focus reports, in a session without other clients, is told that it has focus when it is opened
/// here. With `focus-events on`, a program in a session that has our client is also not told when the
/// ordinary terminal loses focus.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_gets_nothing_but_focus_reports() {
    for focus_events in ["off", "on"] {
        let t = Tmux::with_session(80, 24, "exec sleep 1000");
        t.run(&["set-option", "-g", "focus-events", focus_events]);
        let file = t.path("got");
        let id = t.session(
            "asks",
            80,
            24,
            &format!("printf '\\033[?1004h'; {}", recorder(&file)),
        );
        wait_async("recorder", || file.exists().then_some(())).await;
        let server = t.connect().await;
        let mut stream = server.open_pane(pane(&id)).await.unwrap();
        next(&mut stream).await;
        drop(stream);
        drop(server);
        wait_async("clients to leave", || {
            (control_clients(&t) == 0).then_some(())
        })
        .await;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let got = String::from_utf8_lossy(&std::fs::read(&file).unwrap()).into_owned();
        eprintln!("focus-events {focus_events}: the program received {got:?}");
        let rest = got.replace("\x1b[I", "").replace("\x1b[O", "");
        assert_eq!(rest, "");
    }
}

/// What attaching always changes: a session that was open here counts as the most recent one.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "shows a known limit"]
async fn limit_a_bare_attach_after_viewing_goes_to_the_viewed_session() {
    let t = Tmux::with_session(80, 24, "exec sleep 1000");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    t.session("recent", 80, 24, "exec sleep 1000");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let server = t.connect().await;
    next(&mut server.open_pane(pane("%0")).await.unwrap()).await;
    drop(server);
    wait_async("clients to leave", || {
        (control_clients(&t) == 0).then_some(())
    })
    .await;
    let _terminal = Terminal::attach(&t, "", 80, 24);
    let on = t.run(&["list-clients", "-F", "#{session_name}"]);
    println!("a bare attach goes to {on:?}, without this crate it goes to \"recent\"");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "shows a known limit"]
async fn limit_focus_loss_of_an_ordinary_terminal_is_hidden() {
    for ours in [false, true] {
        let t = Tmux::with_session(80, 24, "exec sleep 1000");
        t.run(&["set-option", "-g", "focus-events", "on"]);
        let file = t.path("got");
        t.session(
            "asks",
            80,
            24,
            &format!("printf '\\033[?1004h'; {}", recorder(&file)),
        );
        wait_async("recorder", || file.exists().then_some(())).await;
        let mut terminal = Terminal::attach(&t, "asks", 80, 24);
        // Running is enough: the client that waits for changes sits beside the ordinary one.
        let server = if ours { Some(t.connect().await) } else { None };
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        terminal.write(b"\x1b[O");
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let got = std::fs::read(&file).unwrap();
        println!(
            "this crate runs: {ours}, received {:?}",
            String::from_utf8_lossy(&got)
        );
        drop(server);
    }
}
