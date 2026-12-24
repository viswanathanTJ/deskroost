//! Closing windows and splits for a viewer.
#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use deskroost_proto::{ApiError, WindowId};
use deskroost_tmux::TmuxServer;

fn window(id: &str) -> WindowId {
    WindowId(id.into())
}

async fn windows(server: &TmuxServer, what: &str, ids: &[&str]) {
    let mut tree = server.watch();
    let same = |t: &deskroost_proto::TmuxTree| {
        let all = t.sessions.iter().flat_map(|s| &s.windows);
        all.map(|w| w.id.0.as_str()).eq(ids.iter().copied())
    };
    let wait = tokio::time::timeout(DEADLINE, tree.wait_for(same)).await;
    assert!(wait.is_ok(), "{what}: {:?}", server.tree());
}

#[tokio::test(flavor = "multi_thread")]
async fn exactly_the_named_one_closes() {
    let t = Tmux::with_session(80, 24, "exec cat");
    for _ in 0..2 {
        t.run(&["new-window", "-d", "exec cat"]);
    }
    t.run(&["split-window", "-d", "-t", "%1", "exec cat"]);
    let server = t.connect().await;
    let mut kept = server.open_pane(pane("%1")).await.unwrap();
    let mut closed = server.open_pane(pane("%3")).await.unwrap();

    server.close_pane(&pane("%3")).await.unwrap();
    let mut seen = Seen::default();
    seen.until(&mut closed, "the viewer is told", |s| s.closed)
        .await;
    assert_eq!(
        t.run(&["list-panes", "-a", "-F", "#{pane_id}"]),
        "%0\n%1\n%2"
    );
    send(&kept, b"still here\r").await;
    let mut seen = Seen::default();
    seen.until(&mut kept, "typing", |s| s.has("still here"))
        .await;

    server.close_window(&window("@0")).await.unwrap();
    windows(&server, "first window", &["@1", "@2"]).await;
    // The last pane takes its window along.
    server.close_pane(&pane("%1")).await.unwrap();
    windows(&server, "last pane", &["@2"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_window_ends_the_session_and_detaches_its_terminals() {
    let t = Tmux::with_session(80, 24, "exec cat");
    t.session("other", 80, 24, "exec cat");
    let _here = Terminal::attach(&t, "main", 80, 24);
    let _there = Terminal::attach(&t, "other", 80, 24);
    let attached = || {
        let format = "#{client_control_mode} #{session_name}";
        let all = t.run(&["list-clients", "-F", format]);
        let ordinary = all.lines().filter_map(|l| l.strip_prefix("0 "));
        ordinary.map(str::to_owned).collect::<Vec<_>>()
    };
    let server = t.connect().await;
    windows(&server, "both sessions", &["@0", "@1"]).await;
    server.close_window(&window("@0")).await.unwrap();
    wait_async("detached", || (attached() == ["other"]).then_some(())).await;
    windows(&server, "the other session stays", &["@1"]).await;

    // The very last one: the server ends as well, which still counts as closed.
    server.close_pane(&pane("%1")).await.unwrap();
    windows(&server, "nothing left", &[]).await;
    let r = server.close_pane(&pane("%1")).await;
    assert!(matches!(r, Err(ApiError::NotFound(_))), "{r:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_and_missing_ones_close_nothing() {
    let t = Tmux::with_session(80, 24, "exec cat");
    let server = t.connect().await;
    for bad in ["", "@", "%", "0", "main", ":", "@0;kill-server", "%0 -a"] {
        let r = server.close_window(&window(bad)).await;
        assert!(matches!(r, Err(ApiError::BadRequest(_))), "{bad:?}: {r:?}");
        let r = server.close_pane(&pane(bad)).await;
        assert!(matches!(r, Err(ApiError::BadRequest(_))), "{bad:?}: {r:?}");
    }
    for r in [
        server.close_window(&window("%0")).await,
        server.close_pane(&pane("@0")).await,
    ] {
        assert!(matches!(r, Err(ApiError::BadRequest(_))), "{r:?}");
    }
    for r in [
        server.close_window(&window("@77")).await,
        server.close_pane(&pane("%77")).await,
    ] {
        assert!(matches!(r, Err(ApiError::NotFound(_))), "{r:?}");
    }
    assert_eq!(t.run(&["list-panes", "-a"]).lines().count(), 1);
}
