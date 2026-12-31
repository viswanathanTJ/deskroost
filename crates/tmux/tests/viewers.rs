//! Several viewers, slow viewers, and panes that change or end.
#![allow(clippy::unwrap_used)]

mod common;

use std::time::{Duration, Instant};

use common::*;
use deskroost_proto::{ApiError, PaneEvent, PaneInput, PaneStream};
use deskroost_tmux::TmuxServer;

async fn open(server: &TmuxServer, id: &str) -> (PaneStream, Seen) {
    let mut stream = server.open_pane(pane(id)).await.unwrap();
    let mut seen = Seen::default();
    seen.until(&mut stream, "snapshot", |s| s.snapshots == 1)
        .await;
    (stream, seen)
}

#[tokio::test(flavor = "multi_thread")]
async fn two_viewers_share_a_pane_and_leave_separately() {
    let t = Tmux::with_session(80, 24, "exec cat");
    let server = t.connect().await;
    let (mut a, mut seen_a) = open(&server, "%0").await;
    let (mut b, mut seen_b) = open(&server, "%0").await;
    send(&a, b"hello\n").await;
    seen_a
        .until(&mut a, "echo", |s| s.has("hello\r\nhello"))
        .await;
    seen_b
        .until(&mut b, "echo", |s| s.has("hello\r\nhello"))
        .await;
    drop(b);
    send(&a, b"again\n").await;
    seen_a
        .until(&mut a, "echo", |s| s.has("again\r\nagain"))
        .await;
    assert_eq!(
        seen_a.snapshots, 1,
        "the second viewer must not redraw the first"
    );
    drop(a);
    assert_eq!(t.format("%0", "#{pane_dead}"), "0");
    let (mut c, mut seen_c) = open(&server, "%0").await;
    assert!(seen_c.has("again"));
    send(&c, b"third\n").await;
    seen_c
        .until(&mut c, "echo", |s| s.has("third\r\nthird"))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resync_redraws_only_the_viewer_that_asked() {
    let t = Tmux::with_session(80, 24, "exec cat");
    let server = t.connect().await;
    let (mut a, mut seen_a) = open(&server, "%0").await;
    let (mut b, mut seen_b) = open(&server, "%0").await;
    b.input.send(PaneInput::Resync).await.unwrap();
    seen_b.until(&mut b, "resync", |s| s.snapshots == 2).await;
    send(&b, b"x\n").await;
    seen_a.until(&mut a, "echo", |s| s.has("x\r\nx")).await;
    assert_eq!(seen_a.snapshots, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_end_of_the_program_closes_every_viewer() {
    let t = Tmux::with_session(80, 24, "exec sleep 1000");
    let id = t.session("short", 80, 24, "read x; echo bye");
    let server = t.connect().await;
    let (mut a, mut seen_a) = open(&server, &id).await;
    let (mut b, mut seen_b) = open(&server, &id).await;
    send(&a, b"\n").await;
    for (stream, seen) in [(&mut a, &mut seen_a), (&mut b, &mut seen_b)] {
        seen.until(stream, "closed", |s| s.closed).await;
        assert!(
            stream.events.recv().await.is_none(),
            "nothing follows Closed"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ordinary_client_that_resizes_gives_a_new_screen() {
    let t = Tmux::with_session(80, 24, "exec cat");
    let terminal = Terminal::attach(&t, "main", 90, 30);
    let server = t.connect().await;
    let (mut stream, mut seen) = open(&server, "%0").await;
    assert_eq!(seen.size, (90, 29));
    send(&stream, b"kept\n").await;
    seen.until(&mut stream, "echo", |s| s.has("kept\r\nkept"))
        .await;
    let at = Instant::now();
    terminal.resize(70, 20);
    seen.until(&mut stream, "resize", |s| s.size == (70, 19))
        .await;
    eprintln!("new screen {:?} after the resize", at.elapsed());
    assert!(seen.has("kept"));
    send(&stream, b"after\n").await;
    seen.until(&mut stream, "echo", |s| s.has("after\r\nafter"))
        .await;
    // A split changes the size of the pane without changing the window.
    t.run(&["split-window", "-d", "-h", "-t", "main", "exec sleep 1000"]);
    seen.until(&mut stream, "split", |s| s.size.0 < 40).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_viewer_that_stops_reading_costs_little_and_catches_up() {
    let t = Tmux::with_session(80, 24, "exec cat");
    let flood = t.run(&["split-window", "-d", "-P", "-F", "#{pane_id}", "-t", "main",
        "i=0; while :; do i=$((i+1)); echo line-$i-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa; done"]);
    // With an ordinary client attached tmux reads the flood at full speed.
    let terminal = Terminal::attach(&t, "main", 100, 40);
    let server = t.connect().await;
    let (mut quiet, mut quiet_seen) = open(&server, "%0").await;
    let (mut stalled, _) = open(&server, &flood).await;
    let (mut reader, mut reader_seen) = open(&server, &flood).await;
    let mut before = 0;
    let mut slowest = Duration::ZERO;
    for n in 0..200 {
        if n == 100 {
            // By now every queue is full. From here on memory must stay where it is.
            before = rss_kib(std::process::id(), "VmRSS");
        }
        let at = Instant::now();
        send(&quiet, format!("k{n}\n").as_bytes()).await;
        let want = format!("k{n}\r\nk{n}");
        while !quiet_seen.has(&want) {
            tokio::select! {
                e = quiet.events.recv() => quiet_seen.add(e.unwrap()),
                e = reader.events.recv() => reader_seen.add(e.unwrap()),
            }
        }
        slowest = slowest.max(at.elapsed());
        reader_seen
            .during(&mut reader, Duration::from_millis(20))
            .await;
        // The memory of this test must not count.
        reader_seen.data = Vec::new();
        *terminal.drawn.lock().unwrap() = Vec::new();
    }
    let grown = rss_kib(std::process::id(), "VmRSS").saturating_sub(before);
    eprintln!(
        "slowest echo {slowest:?}, memory grew {grown} KiB, reader redrawn {} times",
        reader_seen.snapshots
    );
    assert!(slowest < Duration::from_millis(500));
    assert!(grown < 10_000, "{grown} KiB");

    // The stalled viewer finds a bounded queue, then a fresh screen that is close to now.
    let number = |s: &Seen| {
        let text = String::from_utf8_lossy(&s.data).into_owned();
        text.rsplit("line-")
            .nth(1)
            .and_then(|l| l.split('-').next()?.parse::<u64>().ok())
            .unwrap()
    };
    let now = t.run(&["capture-pane", "-p", "-t", &flood]);
    let now = now
        .split("line-")
        .nth(1)
        .unwrap()
        .split('-')
        .next()
        .unwrap()
        .parse::<u64>()
        .unwrap();
    let mut queued = 0;
    let mut seen = Seen {
        snapshots: 1,
        ..Seen::default()
    };
    while seen.snapshots == 1 {
        let event = next(&mut stalled).await;
        if let PaneEvent::Output(data) = &event {
            queued += data.len();
        }
        seen.add(event);
    }
    assert!(queued <= 1 << 20, "{queued} bytes were queued");
    assert!(number(&seen) > now, "{} is older than {now}", number(&seen));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pane_that_moves_to_another_session_stays_open() {
    let t = Tmux::with_session(80, 24, "exec sleep 1000");
    t.session("other", 80, 24, "exec sleep 1000");
    let id = t.run(&[
        "new-window",
        "-d",
        "-P",
        "-F",
        "#{pane_id}",
        "-t",
        "main",
        "exec cat",
    ]);
    let server = t.connect().await;
    let (mut stream, mut seen) = open(&server, &id).await;
    let window = t.format(&id, "#{window_id}");
    t.run(&["move-window", "-d", "-s", &window, "-t", "other:"]);
    seen.until(&mut stream, "screen from the other session", |s| {
        s.snapshots == 2
    })
    .await;
    send(&stream, b"moved\n").await;
    seen.until(&mut stream, "echo", |s| s.has("moved\r\nmoved"))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_respawned_pane_shows_the_new_program() {
    let t = Tmux::with_session(80, 24, "echo old; exec sleep 1000");
    let server = t.connect().await;
    let (mut stream, mut seen) = open(&server, "%0").await;
    seen.until(&mut stream, "old", |s| s.has("old")).await;
    t.run(&["respawn-pane", "-k", "-t", "%0", "exec cat"]);
    send(&stream, b"new\n").await;
    seen.until(&mut stream, "new", |s| s.has("new") && !s.has("old"))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_real_panes_open() {
    let t = Tmux::with_session(80, 24, "exec cat");
    let server = t.connect().await;
    let error = |id: &str| {
        let (server, id) = (server.clone(), pane(id));
        async move { server.open_pane(id).await.err() }
    };
    assert!(matches!(error("%99").await, Some(ApiError::NotFound(_))));
    for bad in [
        "",
        "%",
        "0",
        "%0;kill-server",
        "%0 ",
        "main",
        "%-1",
        "%99999999999",
    ] {
        assert!(
            matches!(error(bad).await, Some(ApiError::BadRequest(_))),
            "{bad}"
        );
    }
    // A pane made a moment ago, which no listing has seen.
    let id = t.run(&[
        "split-window",
        "-d",
        "-P",
        "-F",
        "#{pane_id}",
        "-t",
        "main",
        "exec cat",
    ]);
    open(&server, &id).await;
}

fn window(t: &Tmux, target: &str) -> String {
    t.format(target, "#{window_width}x#{window_height}")
}
async fn becomes(t: &Tmux, target: &str, size: &str) {
    wait_async(&format!("{target} to be {size}"), || {
        (window(t, target) == size).then_some(())
    })
    .await;
}
async fn fit(stream: &PaneStream, size: Option<(u16, u16)>) {
    stream.input.send(PaneInput::Size(size)).await.unwrap();
}

/// The window in view follows the screen it is looked at on, and nothing else changes.
#[tokio::test(flavor = "multi_thread")]
async fn a_window_takes_the_size_of_the_viewer_and_gives_it_back() {
    let t = Tmux::with_session(80, 24, "exec cat");
    t.run(&["new-window", "-d", "-t", "main", "exec cat"]);
    let terminal = Terminal::attach(&t, "main", 100, 31);
    becomes(&t, "main:0", "100x30").await;
    let server = t.connect().await;
    let (mut stream, mut seen) = open(&server, "%0").await;
    let other = window(&t, "main:1");

    fit(&stream, Some((47, 38))).await;
    seen.until(&mut stream, "the new size", |s| s.size == (47, 38))
        .await;
    assert_eq!(window(&t, "main:1"), other);
    t.run(&["new-window", "-d", "-t", "main", "exec cat"]);
    assert_eq!(window(&t, "main:2"), "100x30", "a new window");

    // The other windows still follow the terminal.
    terminal.resize(90, 28);
    t.run(&["select-window", "-t", "main:1"]);
    becomes(&t, "main:1", "90x27").await;
    t.run(&["select-window", "-t", "main:0"]);
    assert_eq!(window(&t, "main:0"), "47x38");

    // A second screen: the one used last decides, and the first gets its size back.
    let (phone, _) = open(&server, "%0").await;
    fit(&phone, Some((40, 20))).await;
    becomes(&t, "main:0", "40x20").await;
    send(&stream, b"x").await;
    becomes(&t, "main:0", "47x38").await;
    drop(stream);
    becomes(&t, "main:0", "40x20").await;
    fit(&phone, None).await;
    becomes(&t, "main:0", "90x27").await;
    fit(&phone, Some((40, 20))).await;
    becomes(&t, "main:0", "40x20").await;
    drop(server);
    drop(phone);
    becomes(&t, "main:0", "90x27").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn typing_in_an_ordinary_terminal_takes_the_size_back() {
    let t = Tmux::with_session(80, 24, "exec cat");
    let mut terminal = Terminal::attach(&t, "main", 100, 31);
    let server = t.connect().await;
    let (stream, _) = open(&server, "%0").await;
    fit(&stream, Some((47, 38))).await;
    becomes(&t, "main", "47x38").await;
    // tmux counts whole seconds.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    terminal.write(b"k");
    becomes(&t, "main", "100x30").await;
    send(&stream, b"x").await;
    becomes(&t, "main", "47x38").await;
}

/// tmux would give them 80x24 otherwise.
#[tokio::test(flavor = "multi_thread")]
async fn without_other_terminals_every_other_window_keeps_its_size() {
    let t = Tmux::with_session(133, 41, "exec cat");
    t.run(&["new-window", "-d", "-t", "main", "exec cat"]);
    t.run(&["new-window", "-d", "-t", "main", "exec cat"]);
    t.run(&["resize-window", "-t", "main:2", "-x", "70", "-y", "30"]);
    t.run(&["set-option", "-wu", "-t", "main:2", "window-size"]);
    let odd = window(&t, "main:2");
    let server = t.connect().await;
    let (stream, _) = open(&server, "%0").await;
    let same = |what: &str| {
        assert_eq!(window(&t, "main:1"), "133x41", "{what}");
        assert_eq!(window(&t, "main:2"), odd, "{what}");
    };
    fit(&stream, Some((47, 38))).await;
    becomes(&t, "main:0", "47x38").await;
    same("first size");
    let (other, _) = open(&server, "%1").await;
    fit(&stream, None).await;
    fit(&other, Some((50, 20))).await;
    becomes(&t, "main:1", "50x20").await;
    assert_eq!(
        window(&t, "main:0"),
        "47x38",
        "nobody else has a size for it"
    );
    t.run(&["new-window", "-d", "-t", "main", "exec cat"]);
    assert_eq!(window(&t, "main:2"), odd);

    // A terminal comes and decides about all of them, then leaves again.
    let terminal = Terminal::attach(&t, "main", 100, 31);
    becomes(&t, "main:0", "100x30").await;
    drop(terminal);
    drop(stream);
    drop(other);
    drop(server);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(window(&t, "main:0"), "100x30");
}

/// Only `latest` means that the size follows the user.
#[tokio::test(flavor = "multi_thread")]
async fn another_size_policy_is_respected() {
    let t = Tmux::with_session(80, 24, "exec cat");
    t.run(&["set-option", "-g", "window-size", "largest"]);
    let _terminal = Terminal::attach(&t, "main", 100, 31);
    becomes(&t, "main", "100x30").await;
    let server = t.connect().await;
    let (stream, _) = open(&server, "%0").await;
    fit(&stream, Some((47, 38))).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(window(&t, "main"), "100x30");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_window_that_was_left_low_gets_room_again() {
    let t = Tmux::with_session(80, 24, "exec cat");
    let other = t.session("other", 80, 24, "exec cat");
    let server = t.connect().await;
    let size = |id: &str| t.format(id, "#{window_width}x#{window_height} #{@deskroost-size}");
    let (a, _) = open(&server, "%0").await;
    let (b, _) = open(&server, &other).await;
    for low in [&a, &b] {
        let wanted = PaneInput::Size(Some((60, 9)));
        low.input.send(wanted).await.unwrap();
    }
    let known = |id: &str, rows: u16| {
        let tree = server.tree();
        let mut windows = tree.sessions.iter().flat_map(|s| &s.windows);
        windows.any(|w| w.rows == rows && w.panes.iter().any(|p| p.id.0 == id))
    };
    wait_async("the low windows", || {
        (known("%0", 9) && known(&other, 9)).then_some(())
    })
    .await;

    server.make_room(&[pane("%0")]).await;
    assert_eq!(size("%0"), "60x9 1", "somebody looks at it");

    drop((a, b));
    wait_async("nobody to look", || {
        (size("%0") == "60x9 " && size(&other) == "60x9 ").then_some(())
    })
    .await;
    server.make_room(&[pane("%0")]).await;
    assert_eq!(size("%0"), "60x24 ");
    assert_eq!(size(&other), "60x9 ", "it was not asked for");

    // The next viewer decides again.
    let (c, _) = open(&server, "%0").await;
    let wanted = PaneInput::Size(Some((70, 12)));
    c.input.send(wanted).await.unwrap();
    wait_async("the size of the next viewer", || {
        (size("%0") == "70x12 1").then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_low_terminal_of_the_user_keeps_its_size() {
    let t = Tmux::with_session(80, 24, "exec cat");
    let _terminal = Terminal::attach(&t, "main", 100, 11);
    let size = || t.format("%0", "#{window_width}x#{window_height}");
    wait_for("the size of the terminal", || {
        (size() == "100x10").then_some(())
    });
    let server = t.connect().await;
    wait_async("the terminal to be known", || {
        let tree = server.tree();
        let s = tree.sessions.first()?;
        (s.other_clients == 1 && s.windows[0].rows == 10).then_some(())
    })
    .await;
    server.make_room(&[pane("%0")]).await;
    assert_eq!(size(), "100x10");
}
