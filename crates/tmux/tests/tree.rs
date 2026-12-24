//! The tree follows the server.
#![allow(clippy::unwrap_used)]

mod common;

use std::time::Duration;

use common::*;
use deskroost_proto::{TmuxSession, TmuxTree};
use tokio::sync::watch::Receiver;

async fn until(
    tree: &mut Receiver<TmuxTree>,
    what: &str,
    limit: Duration,
    done: impl Fn(&TmuxTree) -> bool,
) {
    let at = std::time::Instant::now();
    if tokio::time::timeout(limit, tree.wait_for(|t| done(t)))
        .await
        .is_err()
    {
        panic!("no {what}: {:#?}", *tree.borrow());
    }
    eprintln!("{what}: {:?}", at.elapsed());
}

const SOON: Duration = Duration::from_secs(1);
/// For what tmux does not announce.
const LATER: Duration = Duration::from_secs(5);

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_starts_later_is_found_and_never_started() {
    let t = Tmux::new();
    let server = t.connect().await;
    let mut tree = server.watch();
    assert!(server.open_pane(pane("%0")).await.is_err());
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        t.run(&["list-sessions"]).contains("no server running")
            || t.run(&["list-sessions"]).contains("No such file")
    );
    t.session("late", 80, 24, "exec cat");
    until(&mut tree, "late server", LATER, |t| t.sessions.len() == 1).await;
    next(&mut server.open_pane(pane("%0")).await.unwrap()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_show_up() {
    let t = Tmux::with_session(80, 24, "exec cat");
    t.session("other", 60, 20, "exec cat");
    let server = t.connect().await;
    let mut tree = server.watch();
    until(&mut tree, "first tree", LATER, |t| {
        // The program may still be starting.
        let cat = |s: &TmuxSession| s.windows[0].panes[0].command == "cat";
        t.sessions.len() == 2 && t.sessions.iter().all(cat)
    })
    .await;
    let first = server.tree();
    let main = first.sessions.iter().find(|s| s.name == "main").unwrap();
    assert_eq!(main.other_clients, 0, "our own client does not count");
    let window = &main.windows[0];
    assert_eq!((window.cols, window.rows, window.active), (80, 24, true));
    let p = &window.panes[0];
    assert_eq!(
        (p.id.0.as_str(), p.command.as_str(), p.active),
        ("%0", "cat", true)
    );
    assert_eq!(p.pid.to_string(), t.format("%0", "#{pane_pid}"));

    // Let the notifications of the start pass.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let windows = |t: &TmuxTree, s: &str| {
        t.sessions
            .iter()
            .find(|x| x.name == s)
            .map_or(0, |s| s.windows.len())
    };
    for session in ["main", "other"] {
        t.run(&[
            "new-window",
            "-d",
            "-n",
            "extra",
            "-t",
            &format!("{session}:"),
            "exec cat",
        ]);
        until(&mut tree, "new window", SOON, |t| windows(t, session) == 2).await;
        t.run(&[
            "rename-window",
            "-t",
            &format!("{session}:extra"),
            "re named",
        ]);
        until(&mut tree, "new name", SOON, |t| {
            t.sessions
                .iter()
                .any(|s| s.name == session && s.windows.iter().any(|w| w.name == "re named"))
        })
        .await;
        t.run(&[
            "split-window",
            "-h",
            "-t",
            &format!("{session}:re named"),
            "exec cat",
        ]);
        until(&mut tree, "split", SOON, |t| {
            t.sessions.iter().any(|s| {
                s.name == session
                    && s.windows
                        .iter()
                        .any(|w| w.panes.len() == 2 && w.panes[1].left > 0)
            })
        })
        .await;
        t.run(&["kill-window", "-t", &format!("{session}:re named")]);
        until(&mut tree, "closed window", SOON, |t| {
            windows(t, session) == 1
        })
        .await;
    }
    t.run(&["rename-session", "-t", "other", "renamed"]);
    until(&mut tree, "session name", SOON, |t| {
        windows(t, "renamed") == 1
    })
    .await;
    t.session("third", 80, 24, "exec cat");
    until(&mut tree, "new session", SOON, |t| t.sessions.len() == 3).await;
    let terminal = Terminal::attach(&t, "third", 80, 24);
    until(&mut tree, "other client", SOON, |t| {
        t.sessions
            .iter()
            .any(|s| s.name == "third" && s.other_clients == 1)
    })
    .await;
    drop(terminal);
    until(&mut tree, "other client gone", SOON, |t| {
        t.sessions.iter().all(|s| s.other_clients == 0)
    })
    .await;
    t.run(&["kill-session", "-t", "third"]);
    until(&mut tree, "closed session", SOON, |t| t.sessions.len() == 2).await;
    t.run(&["kill-session", "-t", "main"]);
    until(&mut tree, "the watched session closed", SOON, |t| {
        t.sessions.len() == 1
    })
    .await;
    t.run(&["new-window", "-d", "-t", "renamed:", "exec cat"]);
    until(&mut tree, "still watching", LATER, |t| {
        windows(t, "renamed") == 2
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn names_chosen_by_programs_cannot_break_the_list() {
    let t = Tmux::new();
    let odd = t.path("a\nP\t1\t2\tb \"$HOME\" é");
    std::fs::create_dir(&odd).unwrap();
    let program = "printf '\\033]2;ti;tle \\042#{pid}\\042\\007'; cd a*; exec cat";
    t.session("main", 80, 24, program);
    let server = t.connect().await;
    let mut tree = server.watch();
    until(&mut tree, "odd names", LATER, |t| {
        t.sessions.first().is_some_and(|s| {
            let p = &s.windows[0].panes[0];
            p.cwd.ends_with("a P 1 2 b \"$HOME\" é") && p.title == "ti;tle \"#{pid}\""
        })
    })
    .await;
    assert_eq!(server.tree().sessions[0].windows[0].panes.len(), 1);
}
