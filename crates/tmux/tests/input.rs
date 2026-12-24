//! What is typed arrives as it is.
#![allow(clippy::unwrap_used)]

mod common;

use bytes::Bytes;
use common::*;
use deskroost_proto::PaneInput;

async fn recorded(t: &Tmux, name: &str, sent: &[u8], pieces: &[&[u8]], copy_mode: bool) {
    let file = t.path(name);
    let id = t.session(name, 80, 24, &recorder(&file));
    let server = t.connect().await;
    wait_async("recorder", || {
        t.run(&["capture-pane", "-p", "-t", &id])
            .contains("ready")
            .then_some(())
    })
    .await;
    if copy_mode {
        t.run(&["copy-mode", "-t", &id]);
    }
    let stream = server.open_pane(pane(&id)).await.unwrap();
    for piece in pieces {
        send(&stream, piece).await;
    }
    let got = wait_async("bytes", || {
        let got = std::fs::read(&file).unwrap_or_default();
        (got.len() >= sent.len()).then_some(got)
    })
    .await;
    if let Some(at) = got.iter().zip(sent).position(|(a, b)| a != b) {
        let near = |b: &[u8]| format!("{:?}", &b[at..b.len().min(at + 20)]);
        panic!(
            "{name}: differs at {at}: got {}, want {}",
            near(&got),
            near(sent)
        );
    }
    assert_eq!(got.len(), sent.len(), "{name}: extra bytes");
    assert_eq!(
        t.format(&id, "#{pane_in_mode}"),
        if copy_mode { "1" } else { "0" }
    );
    assert_eq!(
        t.run(&["list-buffers"]),
        "",
        "typed text must not stay in a buffer"
    );
}

const TRICKY: &[&[u8]] = &[
    b"Enter",
    b"C-c",
    b"Escape",
    b"\x1b[A\x1b[1;5C\x1bOP",
    b"; kill-server\n",
    b"\n\nkill-session\n",
    b" ; ",
    b"\\;",
    b"-t %0 -X cancel",
    b"-",
    b"--",
    b"}",
    b"{",
    b"'\"$HOME~`#{pane_id}#(id)%1",
    b"\\033\\",
    b"\r",
    b"\t",
    b"\x7f",
    "é漢👍".as_bytes(),
    b"\xff\xfe\x80\xc3",
    b"\x1b[200~multi\nline\x1b[201~",
    b"\x1b[<0;5;5M\x1b[M !!",
    b"q",
    b":",
    b"0x41",
];

#[tokio::test(flavor = "multi_thread")]
async fn every_byte_and_every_tricky_text() {
    let t = Tmux::new();
    let mut pieces: Vec<Vec<u8>> = (0..=255u8).map(|b| vec![b]).collect();
    pieces.push((0..=255).collect());
    pieces.extend(TRICKY.iter().map(|p| p.to_vec()));
    let pieces: Vec<&[u8]> = pieces.iter().map(Vec::as_slice).collect();
    recorded(&t, "bytes", &pieces.concat(), &pieces, false).await;
}

/// `send-keys` would run key bindings here: `q` leaves copy mode, `:` asks for a line number.
#[tokio::test(flavor = "multi_thread")]
async fn typing_while_the_pane_is_in_copy_mode_reaches_the_program() {
    let t = Tmux::new();
    let mut pieces: Vec<Vec<u8>> = (1..=255u8).map(|b| vec![b]).collect();
    pieces.extend(TRICKY.iter().map(|p| p.to_vec()));
    let pieces: Vec<&[u8]> = pieces.iter().map(Vec::as_slice).collect();
    recorded(&t, "copy", &pieces.concat(), &pieces, true).await;
}

fn text(len: usize) -> Vec<u8> {
    let line = |n: usize| {
        format!(
            "{n}\tif (a < b) {{ print \"%d; é\"; }} # {}\r",
            "~".repeat(n % 60)
        )
    };
    (0..).flat_map(|n| line(n).into_bytes()).take(len).collect()
}

/// The same bytes on every run, with no pattern that could hide a swap.
fn noise(len: usize) -> Vec<u8> {
    let mut x = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 32) as u8
    };
    (0..len).map(|_| next()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_megabyte_in_one_paste() {
    for (name, data) in [("text", text(1 << 20)), ("noise", noise(1 << 20))] {
        let t = Tmux::new();
        let at = std::time::Instant::now();
        recorded(&t, name, &data, &[&data], false).await;
        eprintln!(
            "1 MiB of {name}, pane creation included: {:?}",
            at.elapsed()
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn order_is_kept_over_many_small_pieces() {
    let t = Tmux::new();
    let data = noise(20_000);
    let pieces: Vec<&[u8]> = data.chunks(3).collect();
    recorded(&t, "order", &data, &pieces, false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_sent_just_before_leaving_still_arrive() {
    let t = Tmux::new();
    let file = t.path("last");
    let id = t.session("last", 80, 24, &recorder(&file));
    let server = t.connect().await;
    wait_async("recorder", || file.exists().then_some(())).await;
    let stream = server.open_pane(pane(&id)).await.unwrap();
    send(&stream, b"first").await;
    send(&stream, b" last").await;
    drop(stream);
    wait_async("bytes", || {
        (std::fs::read(&file).unwrap() == b"first last").then_some(())
    })
    .await;
}

/// Starts a recorder that asks for paste markers or not, pastes in parts and returns what arrived.
async fn pasted(markers: bool, copy_mode: bool, parts: &[&[u8]], want: usize) -> Vec<u8> {
    let t = Tmux::new();
    let file = t.path("paste");
    let ask = if markers {
        "printf '\\033[?2004h'; "
    } else {
        ""
    };
    let id = t.session("paste", 80, 24, &format!("{ask}{}", recorder(&file)));
    let server = t.connect().await;
    wait_async("recorder", || file.exists().then_some(())).await;
    if copy_mode {
        t.run(&["copy-mode", "-t", &id]);
    }
    let stream = server.open_pane(pane(&id)).await.unwrap();
    for (n, part) in parts.iter().enumerate() {
        let input = PaneInput::Paste {
            data: Bytes::copy_from_slice(part),
            last: n + 1 == parts.len(),
        };
        stream.input.send(input).await.unwrap();
    }
    send(&stream, b"!").await;
    let got = wait_async("paste", || {
        let got = std::fs::read(&file).unwrap();
        (got.len() > want).then_some(got)
    })
    .await;
    assert_eq!(t.run(&["list-buffers"]), "", "a paste must not stay behind");
    got
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paste_is_marked_once_only_when_the_program_asked() {
    let parts: [&[u8]; 3] = [b"one\n", b"two \xc3", b"\xa9\r\nq; kill-server"];
    let plain = "one\rtwo é\rq; kill-server";
    let marked = format!("\x1b[200~{plain}\x1b[201~");
    for copy_mode in [false, true] {
        let got = pasted(false, copy_mode, &parts, plain.len()).await;
        assert_eq!(String::from_utf8(got).unwrap(), format!("{plain}!"));
        let got = pasted(true, copy_mode, &parts, marked.len()).await;
        assert_eq!(String::from_utf8(got).unwrap(), format!("{marked}!"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn pasted_text_cannot_end_the_paste_or_press_keys() {
    let want = "\x1b[200~a[201~rm\rb\x1b[201~";
    let got = pasted(true, false, &[b"a\x1b[201~rm\r\x03\x00b"], want.len()).await;
    assert_eq!(String::from_utf8(got).unwrap(), format!("{want}!"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_megabyte_is_still_one_paste() {
    let text = "0123456789 abc\n".repeat(70_000);
    let parts: Vec<&[u8]> = text.as_bytes().chunks(32 * 1024).collect();
    let got = pasted(true, false, &parts, text.len() + 12).await;
    let want = format!("\x1b[200~{}\x1b[201~!", text.replace('\n', "\r"));
    assert!(got == want.as_bytes());
}
