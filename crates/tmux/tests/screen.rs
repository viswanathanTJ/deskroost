//! First screen, then live output.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use deskroost_proto::PaneInput;

/// Screens that are easy to get wrong, each with bytes that arrive after the pane was opened.
fn scenes() -> Vec<(&'static str, Vec<u8>, &'static [u8])> {
    let mut long = Vec::new();
    for n in 0..300 {
        let line = format!("\x1b[{}mrow {n}\x1b[4{}m tail\r\n", 30 + n % 8, n % 8);
        long.extend_from_slice(line.as_bytes());
    }
    vec![
        ("plain", b"one\r\ntwo".to_vec(), b" more\r\nthree"),
        ("history with colours that run on", long, b"\x1b[0mend"),
        (
            "coloured blank space",
            b"\x1b[44m\x1b[2J\x1b[H\x1b[1;31mred\x1b[K\r\n\x1b[42mgreen  \x1b[0m x".to_vec(),
            b"y",
        ),
        (
            "wide, combining and rgb",
            "\x1b[38;2;1;2;3m漢字 é e\u{301} 👍\x1b[4:3;58;5;9mcurly\x1b[0m"
                .as_bytes()
                .to_vec(),
            b".",
        ),
        (
            "line drawing",
            b"\x1b(0lqqk\x1b(B ok \x1b)0\x0ex\x0f".to_vec(),
            b"plain q",
        ),
        (
            "link",
            b"\x1b]8;;https://example.test/\x1b\\link\x1b]8;;\x1b\\ after".to_vec(),
            b"!",
        ),
        (
            "cursor past the last column",
            [b"x\r\n".as_slice(), &[b'w'; 40]].concat(),
            b"next",
        ),
        (
            "coloured row, cursor past the last column",
            [b"\x1b[45m".as_slice(), &[b'w'; 40]].concat(),
            b"\x1b[mnext",
        ),
        (
            "wide character at the edge",
            ["a".repeat(39).as_bytes(), "漢".as_bytes()].concat(),
            b"b",
        ),
        (
            "full last row",
            [b"\x1b[10;1H".as_slice(), &[b'z'; 40]].concat(),
            b"scrolls",
        ),
        (
            "tabs",
            b"a\tb\tc\r\n\x1b[3g\x1b[5G\x1bH\x1b[12G\x1bH\rq\tr\ts".to_vec(),
            b"\r\n1\t2\t3",
        ),
        (
            "alternate screen",
            [
                b"shell $ vi\r\nabc\x1b[?1049h\x1b[2J\x1b[H\x1b[7mEDITOR\x1b[0m\x1b[5;7Htext"
                    .as_slice(),
            ]
            .concat(),
            b"\x1b[?1049lback",
        ),
        (
            "alternate screen after history",
            ["line\r\n".repeat(50).as_bytes(), b"$ \x1b[?1049h\x1b[Halt"].concat(),
            b"\x1b[?1049lback\r\n",
        ),
        (
            "keys and mouse",
            b"\x1b[?1h\x1b=\x1b[?1002h\x1b[?1006h\x1b[?25l\x1b[4 q\x1b[>4;1m".to_vec(),
            b"\x1b[?25h",
        ),
        (
            "any motion mouse",
            b"\x1b[?1003h\x1b[?1005h".to_vec(),
            b"\x1b[?1003l",
        ),
        ("plain mouse", b"\x1b[?1000h".to_vec(), b"x"),
        (
            "region and origin",
            b"top\x1b[3;7r\x1b[?6h\x1b[2;3Hin".to_vec(),
            b"\r\n\n\n\n\n\nbottom",
        ),
        (
            "region and cursor outside",
            b"\x1b[3;7r\x1b[9;5Hout".to_vec(),
            b"\x1b[7;1H\n\n!",
        ),
        (
            "insert, no wrap",
            [b"abc\x1b[4h\x1b[?7l\x1b[1;1H".as_slice()].concat(),
            b"ZZ",
        ),
        ("half an escape sequence", b"abc\x1b[3".to_vec(), b"1mred"),
        ("half a title", b"abc\x1b]2;tit".to_vec(), b"le\x07def"),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_viewer_ends_up_with_the_same_terminal() {
    let t = Tmux::with_session(40, 10, "exec sleep 1000");
    let mut viewer = Viewer::new();
    let server = t.connect().await;
    let mut wrong = Vec::new();
    for (n, (name, before, after)) in scenes().into_iter().enumerate() {
        let mut painter = Painter::new(&t, &format!("scene{n}"), 40, 10);
        painter.paint(&t, &before, &format!("mark{n}"));
        let mut stream = server.open_pane(pane(&painter.pane)).await.unwrap();
        let mut seen = Seen::default();
        seen.until(&mut stream, "snapshot", |s| s.snapshots == 1)
            .await;
        if !name.starts_with("half") {
            let copy = viewer.show(&seen);
            let (want, got) = (
                describe(&t, &painter.pane, "-"),
                describe(&viewer.tmux, &copy, "-"),
            );
            if want != got {
                wrong.push(format!("{name}, first screen\nWANT\n{want}\nGOT\n{got}"));
            }
            viewer.discard();
        }
        painter.write(after);
        painter.write(b"\x1b[5n"); // Something to wait for that shows nothing.
        seen.until(&mut stream, "live output", |s| s.has("\x1b[5n"))
            .await;
        assert_eq!(seen.snapshots, 1);
        let copy = viewer.show(&seen);
        let (want, got) = (
            describe(&t, &painter.pane, "-"),
            describe(&viewer.tmux, &copy, "-"),
        );
        if want != got {
            wrong.push(format!("{name}, then live\nWANT\n{want}\nGOT\n{got}"));
        }
        viewer.discard();
    }
    assert!(
        wrong.is_empty(),
        "{} differ\n{}",
        wrong.len(),
        wrong
            .join("\n=====\n")
            .escape_debug()
            .to_string()
            .replace("\\n", "\n")
    );
}

const FLOODS: &[&str] = &[
    "exec yes",
    "exec yes 0123456789012345678901234567890123456789",
    "exec yes 0123456789012345678901234567890123456789",
];

/// Numbered lines of every length around the width, with colour and multibyte characters, written in
/// pieces that cut through lines, escape sequences and characters.
const NUMBERS: &str = r#"exec perl -e '
    $| = 1; my ($i, $out) = (0, "");
    while (1) {
        while (length($out) < 400) {
            $i++;
            $out .= sprintf("\e[3%dm%d:\e[0m%s\xc3\xa9\xe2\x9c\x93\r\n", $i % 8, $i, "x" x ($i % 90));
        }
        my $n = 1 + int(rand(200));
        syswrite(STDOUT, substr($out, 0, $n, ""));
        select(undef, undef, undef, 0.0003);
    }'"#;

/// Checks that the rows are every line from the first to the last number, each intact.
fn check_numbers(text: &str) -> usize {
    let mut rows: Vec<&str> = text.trim_end().split('\n').map(str::trim_end).collect();
    rows.pop(); // The newest is still being written.
    // The oldest may have lost its beginning.
    let Some(start) = rows.iter().skip(1).position(|r| r.contains(':')) else {
        return 0;
    };
    let rows = &rows[start + 1..];
    let first: usize = rows[0].split(':').next().unwrap().parse().unwrap();
    let mut want = Vec::new();
    for n in first.. {
        let line: Vec<char> = format!("{n}:{}é✓", "x".repeat(n % 90)).chars().collect();
        want.extend(line.chunks(80).map(String::from_iter));
        if want.len() >= rows.len() {
            break;
        }
    }
    for (n, (row, want)) in rows.iter().zip(&want).enumerate() {
        assert_eq!(row, want, "after {n} good rows");
    }
    rows.len()
}

async fn open_many_times(numbers: &str, neighbours: &[&str], terminal: bool, opens: usize) {
    let t = Tmux::new();
    let id = t.session("main", 80, 24, &format!("stty raw; {numbers}"));
    for program in neighbours {
        t.run(&["split-window", "-d", "-t", "main", program]);
    }
    let _terminal = terminal.then(|| Terminal::attach(&t, "main", 80, 100));
    let server = t.connect().await;
    // The neighbours only get in the way when somebody looks at them.
    let mut busy = Vec::new();
    for other in t
        .run(&["list-panes", "-t", "main", "-F", "#{pane_id}"])
        .lines()
        .filter(|p| *p != id)
    {
        let mut stream = server.open_pane(pane(other)).await.unwrap();
        busy.push(tokio::spawn(async move {
            while stream.events.recv().await.is_some() {}
        }));
    }
    let mut viewer = Viewer::new();
    let mut check = |seen: &Seen| {
        let copy = viewer.show(seen);
        let text = viewer
            .tmux
            .run(&["capture-pane", "-p", "-S", "-", "-t", &copy]);
        viewer.discard();
        check_numbers(&text)
    };
    let (mut checked, mut redrawn) = (0, 0);
    for _ in 0..opens / 5 {
        // A viewer that stays and keeps up makes later opens take the path that spares it.
        let mut stream = server.open_pane(pane(&id)).await.unwrap();
        let stays = Arc::new(Mutex::new(Seen::default()));
        let seen = stays.clone();
        let reader = tokio::spawn(async move {
            while let Some(event) = stream.events.recv().await {
                let mut seen = seen.lock().unwrap();
                seen.add(event);
                // Enough to check. Reading on is what matters.
                seen.data.truncate(4 << 20);
            }
        });
        wait_async("snapshot", || {
            (stays.lock().unwrap().snapshots > 0).then_some(())
        })
        .await;
        for _ in 0..5 {
            let mut stream = server.open_pane(pane(&id)).await.unwrap();
            let mut seen = Seen::default();
            seen.until(&mut stream, "snapshot", |s| s.snapshots > 0)
                .await;
            seen.during(&mut stream, Duration::from_millis(15)).await;
            drop(stream);
            checked += check(&seen);
        }
        reader.abort();
        let seen = stays.lock().unwrap().clone();
        checked += check(&seen);
        redrawn += seen.snapshots - 1;
    }
    eprintln!("{opens} opens, {checked} rows checked, staying viewer redrawn {redrawn} times");
    assert!(checked > opens * 100);
}

#[tokio::test(flavor = "multi_thread")]
async fn no_gap_and_no_repeat() {
    open_many_times(NUMBERS, &[], false, 100).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn no_gap_and_no_repeat_beside_flooding_panes() {
    open_many_times(NUMBERS, FLOODS, false, 60).await;
}

/// The hard case. An ordinary client makes tmux read every pane at full speed, and this process is
/// slow to read, so tmux still has output of the neighbours queued while it answers. New numbers then
/// overtake the capture that was made before them.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn no_gap_and_no_repeat_on_a_busy_pc() {
    let hog = tokio::spawn(async {
        loop {
            std::thread::sleep(Duration::from_millis(3));
            tokio::time::sleep(Duration::from_micros(300)).await;
        }
    });
    open_many_times(NUMBERS, FLOODS, true, 15).await;
    let numbers = NUMBERS.replace("select(undef, undef, undef, 0.0003);", "");
    assert_ne!(numbers, NUMBERS);
    open_many_times(&numbers, FLOODS, true, 15).await;
    hog.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_character_cut_by_the_first_screen_is_not_lost() {
    let t = Tmux::with_session(40, 10, "exec sleep 1000");
    let mut painter = Painter::new(&t, "cut", 40, 10);
    painter.paint(&t, b"before \xe2\x9c", "cut");
    let server = t.connect().await;
    let mut stream = server.open_pane(pane(&painter.pane)).await.unwrap();
    let mut seen = Seen::default();
    seen.until(&mut stream, "snapshot", |s| s.snapshots == 1)
        .await;
    painter.write(b"\x93 after");
    seen.until(&mut stream, "both halves", |s| s.has("✓ after"))
        .await;

    // Now the first half is known, because it was seen going by.
    painter.write(b" \xe2\x9c");
    seen.until(&mut stream, "first half", |s| s.data.ends_with(b"\xe2\x9c"))
        .await;
    let shown = seen.snapshots;
    stream.input.send(PaneInput::Resync).await.unwrap();
    seen.until(&mut stream, "resync", |s| s.snapshots == shown + 1)
        .await;
    painter.write(b"\x93!");
    seen.until(&mut stream, "second half", |s| {
        s.has("✓!") || s.snapshots > shown + 1
    })
    .await;
    seen.until(&mut stream, "whole", |s| s.has("✓!")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bracketed_paste_and_focus_survive_a_new_screen() {
    let t = Tmux::with_session(40, 10, "exec sleep 1000");
    let mut painter = Painter::new(&t, "modes", 40, 10);
    let server = t.connect().await;
    let mut stream = server.open_pane(pane(&painter.pane)).await.unwrap();
    let mut seen = Seen::default();
    seen.until(&mut stream, "snapshot", |s| s.snapshots == 1)
        .await;
    painter.write(b"\x1b[?2004h\x1b[?1004hX");
    seen.until(&mut stream, "modes", |s| s.has("X")).await;
    stream.input.send(PaneInput::Resync).await.unwrap();
    seen.until(&mut stream, "resync", |s| s.snapshots == 2)
        .await;
    assert!(seen.has("\x1b[?2004h") && seen.has("\x1b[?1004h"));
}

#[tokio::test(flavor = "multi_thread")]
async fn pane_text_that_looks_like_the_protocol_is_only_text() {
    let t = Tmux::with_session(60, 20, "exec sleep 1000");
    let mut painter = Painter::new(&t, "fake", 60, 20);
    let mut text = String::new();
    for n in 0..15 {
        text += &format!(
            "%end 1 {n} 1\r\n%error 1 {n} 1\r\n%output %0 x\r\n%exit\r\n%begin 1 {n} 1\r\n"
        );
    }
    painter.paint(&t, text.as_bytes(), "fake");
    let server = t.connect().await;
    let mut stream = server.open_pane(pane(&painter.pane)).await.unwrap();
    let mut seen = Seen::default();
    seen.until(&mut stream, "snapshot", |s| s.snapshots == 1)
        .await;
    let mut viewer = Viewer::new();
    let copy = viewer.show(&seen);
    assert_eq!(
        describe(&viewer.tmux, &copy, "-"),
        describe(&t, &painter.pane, "-")
    );
    painter.write(b"alive");
    seen.until(&mut stream, "live", |s| s.has("alive")).await;
}
