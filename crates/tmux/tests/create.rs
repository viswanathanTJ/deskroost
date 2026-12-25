//! New windows and splits, made for a viewer without moving anybody else's terminal.
#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use deskroost_proto::{ApiError, PaneId, TmuxSessionId, WindowId};
use deskroost_tmux::TmuxServer;

/// What the ordinary terminals show: window number and active pane. Not our own control client.
fn shown(t: &Tmux) -> String {
    let format = "#{client_control_mode} #{window_index} #{pane_id}";
    let all = t.run(&["list-clients", "-F", format]);
    let ordinary: Vec<_> = all.lines().filter(|l| l.starts_with("0 ")).collect();
    ordinary.join("\n")
}

/// Until the shell runs, tmux names the folder of its own server.
async fn opens_in(t: &Tmux, pane: &PaneId, folder: &str) {
    wait_async(folder, || {
        (t.format(&pane.0, "#{pane_current_path}") == folder).then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn new_ones_open_in_the_folder_and_leave_other_terminals_alone() {
    let t = Tmux::with_session(120, 40, "exec cat");
    // tmux would run the command, end the command line, or fill in the active pane's folder.
    let odd = "a #(touch ran) #{pane_id} %H 'x' \"y\" ü;";
    let dir = t.path(odd);
    std::fs::create_dir(&dir).unwrap();
    let dir = dir.to_str().unwrap();
    // The shell finds it by its first letter, so the name needs no quoting here.
    let program = format!("cd '{}'/a*/ && exec cat", t.dir.path().display());
    let split = ["split-window", "-d", "-P", "-F", "#{pane_id}", &program];
    let side = pane(&t.run(&split));
    wait_for("odd folder", || {
        (t.format(&side.0, "#{pane_current_path}") == dir).then_some(())
    });
    let _terminal = Terminal::attach(&t, "main", 120, 40);
    let before = shown(&t);
    assert_eq!(before, "0 0 %0");
    let server = t.connect().await;
    let session = TmuxSessionId(t.format("%0", "#{session_id}"));

    let window = server.new_window(&session, &side, None).await.unwrap();
    let below = server.split_pane(&side, true).await.unwrap();
    let right = server.split_pane(&side, false).await.unwrap();
    let chosen = server
        .new_window(&session, &pane("%0"), Some(dir))
        .await
        .unwrap();
    for made in [&window, &below, &right, &chosen] {
        opens_in(&t, made, dir).await;
    }
    assert_eq!(t.format(&window.0, "#{window_index}"), "1");
    assert_eq!(t.format(&below.0, "#{window_index}"), "0");
    assert_eq!(shown(&t), before, "an attached terminal moved");
    assert!(!t.path("ran").exists() && !std::path::Path::new(dir).join("ran").exists());
    let mut tree = server.watch();
    tokio::time::timeout(
        DEADLINE,
        tree.wait_for(|t| {
            let s = &t.sessions[0];
            s.windows.len() == 3 && s.windows[0].panes.len() == 4
        }),
    )
    .await
    .unwrap()
    .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_targets_are_refused() {
    let t = Tmux::with_session(80, 24, "exec cat");
    let server = t.connect().await;
    let (main, first) = (TmuxSessionId("$0".into()), pane("%0"));
    for bad in ["", "%", "0", "%0;kill-server", "%0\nkill-server", "main"] {
        let bad_session = TmuxSessionId(bad.into());
        for r in [
            server.split_pane(&pane(bad), true).await,
            server.new_window(&main, &pane(bad), None).await,
            server.new_window(&bad_session, &first, None).await,
        ] {
            assert!(matches!(r, Err(ApiError::BadRequest(_))), "{bad:?}: {r:?}");
        }
    }
    for r in [
        server.split_pane(&pane("%77"), true).await,
        server.new_window(&main, &pane("%77"), None).await,
        server
            .new_window(&TmuxSessionId("$77".into()), &first, None)
            .await,
    ] {
        assert!(matches!(r, Err(ApiError::NotFound(_))), "{r:?}");
    }
    // A pane too small to split.
    let small = pane(&t.session("small", 2, 2, "exec cat"));
    let r = server.split_pane(&small, false).await;
    assert!(matches!(r, Err(ApiError::Unavailable(_))), "{r:?}");
    assert_eq!(t.run(&["list-panes", "-a"]).lines().count(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_session_opens_in_the_folder_and_moves_nobody() {
    let t = Tmux::with_session(120, 40, "exec cat");
    let dir = t.path("a #{pane_id};");
    std::fs::create_dir(&dir).unwrap();
    let _terminal = Terminal::attach(&t, "main", 120, 40);
    let before = shown(&t);
    let server = t.connect().await;
    let made = server.new_session(dir.to_str().unwrap()).await.unwrap();
    opens_in(&t, &made, dir.to_str().unwrap()).await;
    assert_ne!(
        t.format(&made.0, "#{session_id}"),
        t.format("%0", "#{session_id}")
    );
    assert_eq!(shown(&t), before, "an attached terminal moved");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_session_starts_the_server() {
    let t = Tmux::new();
    let server = TmuxServer::start(t.target()).await.unwrap();
    assert!(server.tree().sessions.is_empty());
    let made = server
        .new_session(t.dir.path().to_str().unwrap())
        .await
        .unwrap();
    let mut tree = server.watch();
    let there = tree.wait_for(|t| {
        let mut windows = t.sessions.iter().flat_map(|s| &s.windows);
        windows.any(|w| w.panes.iter().any(|p| p.id == made))
    });
    tokio::time::timeout(DEADLINE, there)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_moved_window_changes_the_order_and_nothing_in_view() {
    let t = Tmux::with_session(80, 24, "exec cat");
    for _ in 0..3 {
        t.run(&["new-window", "-d", "-t", "main", "exec cat"]);
    }
    let other = pane(&t.session("other", 80, 24, "exec cat"));
    let elsewhere = WindowId(t.format(&other.0, "#{window_id}"));
    let _terminal = Terminal::attach(&t, "main", 80, 24);
    let server = t.connect().await;
    let mut tree = server.watch();
    let w = |n: u32| WindowId(format!("@{n}"));
    let in_view = || t.run(&["display-message", "-p", "-t", "main:", "#{window_id}"]);
    // For both settings, and for a window in view as well as another.
    for renumber in ["off", "on"] {
        t.run(&["set-option", "-g", "renumber-windows", renumber]);
        for (window, beside, after, order) in [
            (3, 0, false, "@3 @0 @1 @2"),
            (3, 2, true, "@0 @1 @2 @3"),
            (0, 1, true, "@1 @0 @2 @3"),
            (0, 1, false, "@0 @1 @2 @3"),
            (0, 3, true, "@1 @2 @3 @0"),
            (0, 0, true, "@1 @2 @3 @0"),
            (0, 1, false, "@0 @1 @2 @3"),
        ] {
            server
                .move_window(&w(window), &w(beside), after)
                .await
                .unwrap();
            let now = t.run(&["list-windows", "-t", "main", "-F", "#{window_id}"]);
            assert_eq!(now.split_whitespace().collect::<Vec<_>>().join(" "), order);
            assert_eq!(in_view(), "@0", "another window came into view");
            let seen = tree.wait_for(|t| {
                let main = t.sessions.iter().find(|s| s.name == "main").unwrap();
                let ids: Vec<_> = main.windows.iter().map(|w| w.id.0.as_str()).collect();
                ids.join(" ") == order
            });
            tokio::time::timeout(DEADLINE, seen)
                .await
                .expect(order)
                .unwrap();
        }
    }
    let r = server.move_window(&w(1), &elsewhere, true).await;
    assert!(matches!(r, Err(ApiError::BadRequest(_))), "{r:?}");
    let r = server.move_window(&w(1), &w(77), true).await;
    assert!(matches!(r, Err(ApiError::NotFound(_))), "{r:?}");
    for bad in ["", "@", "0", "@0;kill-server", "main"] {
        let r = server.move_window(&WindowId(bad.into()), &w(1), true).await;
        assert!(matches!(r, Err(ApiError::BadRequest(_))), "{bad:?}: {r:?}");
    }
}

/// tmux itself does it as long as an ordinary terminal shows the status line.
#[tokio::test(flavor = "multi_thread")]
async fn the_layout_is_saved_while_no_terminal_is_attached() {
    use std::os::unix::fs::PermissionsExt;
    let t = Tmux::with_session(120, 40, "exec cat");
    let (script, saved) = (t.path("continuum_save.sh"), t.path("saved"));
    let text = format!(
        "#!/bin/sh\necho \"$TMUX\" >> {}\necho noise\nexit 1\n",
        saved.display()
    );
    std::fs::write(&script, text).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let server = t.connect().await;
    server.save_layout().await.unwrap();
    // No status line is drawn before the second minute, so only this program can run it.
    t.run(&["set", "-g", "status-interval", "0"]);
    let status = format!("#({}) %H:%M", script.display());
    t.run(&["set", "-g", "status-right", &status]);
    server.save_layout().await.unwrap();
    let text = wait_async("the script", || {
        std::fs::read_to_string(&saved)
            .ok()
            .filter(|s| s.ends_with('\n'))
    })
    .await;
    // The plugin finds its server by this.
    assert!(text.contains(&t.name), "{text}");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(
        t.format("%0", "#{pane_in_mode}"),
        "0",
        "a message covers the pane"
    );

    t.run(&["set", "-g", "status-right", ""]);
    let _terminal = Terminal::attach(&t, "main", 120, 40);
    t.run(&["set", "-g", "status", "off"]);
    t.run(&["set", "-g", "status-right", &status]);
    std::fs::remove_file(&saved).unwrap();
    server.save_layout().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!saved.exists(), "a terminal is attached");
}
