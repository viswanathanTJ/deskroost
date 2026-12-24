#![allow(clippy::unwrap_used)]
//! With a real `sh` on a real pseudo terminal.

use super::*;

struct View {
    stream: PaneStream,
    text: String,
    snapshots: usize,
}
impl View {
    fn open(shells: &Shells, pane: &PaneId) -> Self {
        Self {
            stream: shells.open(pane).unwrap(),
            text: String::new(),
            snapshots: 0,
        }
    }
    async fn until(&mut self, wanted: &str) {
        let wait = async {
            while !self.text.contains(wanted) {
                match self.stream.events.recv().await.unwrap() {
                    PaneEvent::Output(d) => self.text += &String::from_utf8_lossy(&d),
                    PaneEvent::Snapshot { data, .. } => {
                        self.snapshots += 1;
                        self.text = String::from_utf8_lossy(&data).into();
                    }
                    PaneEvent::Closed => self.text += "<closed>",
                }
            }
        };
        if tokio::time::timeout(Duration::from_secs(10), wait)
            .await
            .is_err()
        {
            panic!("no {wanted:?} in {:?}", self.text);
        }
    }
    async fn send(&self, input: PaneInput) {
        self.stream.input.send(input).await.unwrap();
    }
    async fn line(&self, text: &str) {
        self.send(PaneInput::Bytes(format!("{text}\r").into()))
            .await;
    }
}

async fn start() -> (Shells, tempfile::TempDir, PaneId) {
    let dir = tempfile::tempdir().unwrap();
    let shells = Shells::with("/bin/sh".into());
    let pane = shells.open_new(dir.path().into()).await.unwrap();
    (shells, dir, pane)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shell_runs_in_its_folder_without_tmux() {
    let (shells, dir, pane) = start().await;
    assert!(is_shell(&pane));
    let mut v = View::open(&shells, &pane);
    v.line("echo \"at=$(pwd) tmux=[$TMUX] $TERM $((40+2))\"")
        .await;
    let at = dir.path().canonicalize().unwrap();
    v.until(&format!("at={} tmux=[] xterm-256color 42", at.display()))
        .await;
    let session = shells.session().unwrap();
    assert_eq!(session.windows[0].panes[0].id, pane);
    assert_eq!(shells.folder(&pane).unwrap(), at);
}

#[tokio::test(flavor = "multi_thread")]
async fn it_goes_on_without_viewers_and_shows_all_to_the_next() {
    let (shells, _dir, pane) = start().await;
    let mut v = View::open(&shells, &pane);
    v.line("echo one$((1+1)); sleep 0.3; echo later$((2+2))")
        .await;
    v.until("one2").await;
    drop(v);
    tokio::time::sleep(Duration::from_millis(600)).await;
    let mut v = View::open(&shells, &pane);
    v.until("later4").await;
    assert!(v.text.contains("one2") && v.snapshots == 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_flood_reaches_a_slow_viewer_to_the_end() {
    let (shells, _dir, pane) = start().await;
    let mut v = View::open(&shells, &pane);
    v.line("seq 1 300000; echo end$((3+3))").await;
    // Not reading: the shell must not wait for it, and other viewers go on.
    let mut other = View::open(&shells, &pane);
    other.until("end6").await;
    v.until("end6").await;
    assert!(v.text.contains("299999\r\n300000"));
}

#[tokio::test(flavor = "multi_thread")]
async fn sizes_and_pastes_arrive() {
    let (shells, _dir, pane) = start().await;
    let mut v = View::open(&shells, &pane);
    v.send(PaneInput::Size(Some((101, 33)))).await;
    v.line("stty size").await;
    v.until("33 101").await;
    let mut list = shells.watch();
    let seen = list.wait_for(|w| w.first().is_some_and(|w| w.cols == 101));
    tokio::time::timeout(Duration::from_secs(3), seen)
        .await
        .unwrap()
        .unwrap();
    for (data, last) in [("echo pas", false), ("ted$((4+4))\n", true)] {
        let data = data.into();
        v.send(PaneInput::Paste { data, last }).await;
    }
    v.until("pasted8").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_ends_the_programs_and_exit_closes() {
    let (shells, dir, pane) = start().await;
    let mut v = View::open(&shells, &pane);
    v.line("sh -c 'echo $$ >pid; exec sleep 300'").await;
    let file = dir.path().join("pid");
    let pid = loop {
        match std::fs::read_to_string(&file) {
            Ok(s) if s.ends_with('\n') => break s.trim().to_owned(),
            _ => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    };
    shells.close(&pane.0).unwrap();
    v.until("<closed>").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let state = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    assert!(state.is_empty() || state.contains(") Z"), "{state}");
    assert!(shells.session().is_none());
    assert!(matches!(shells.close(&pane.0), Err(ApiError::NotFound(_))));

    let pane = shells.open_new(dir.path().into()).await.unwrap();
    let mut v = View::open(&shells, &pane);
    v.line("exit").await;
    v.until("<closed>").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_one_viewer_answers() {
    let (shells, _dir, pane) = start().await;
    let first = View::open(&shells, &pane);
    let mut second = View::open(&shells, &pane);
    second.line("stty -echo; cat -v").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    first.send(PaneInput::Bytes(b"\x1b[?1;2c"[..].into())).await;
    second
        .send(PaneInput::Bytes(b"\x1b[?62;22c"[..].into()))
        .await;
    second.line("over").await;
    second.until("over").await;
    second.until("^[[?62;22c").await;
    assert!(!second.text.contains("[?1;2c"));
}

#[test]
fn pasted_text_presses_no_keys() {
    assert_eq!(
        paste(b"a\r\nb\x1b[201~\tc\n", true),
        "\x1b[200~a\rb[201~\tc\r\x1b[201~"
    );
    assert_eq!(paste(b"a\x03b", false), "ab");
}

#[tokio::test(flavor = "multi_thread")]
async fn they_can_be_put_in_another_order() {
    let (shells, dir, a) = start().await;
    let b = shells.open_new(dir.path().into()).await.unwrap();
    let c = shells.open_new(dir.path().into()).await.unwrap();
    let mut seen = shells.watch();
    for (id, beside, after, order) in [
        (&a, &c, true, [&b, &c, &a]),
        (&a, &b, false, [&a, &b, &c]),
        (&b, &b, true, [&a, &b, &c]),
        (&c, &a, true, [&a, &c, &b]),
    ] {
        shells.move_beside(&id.0, &beside.0, after).unwrap();
        let there = seen.wait_for(|all| {
            all.len() == 3 && all.iter().zip(order).all(|(w, id)| w.panes[0].id == *id)
        });
        tokio::time::timeout(std::time::Duration::from_secs(10), there)
            .await
            .expect("the new order")
            .unwrap();
    }
    assert!(shells.move_beside(&a.0, "s99", true).is_err());
}
