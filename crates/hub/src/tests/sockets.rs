use std::os::unix::fs::PermissionsExt;

use tokio::net::{TcpListener, UnixListener};

use super::*;

fn pc_id(id: &str) -> PcId {
    PcId(id.into())
}

fn quick() -> Tuning {
    Tuning {
        ping_every: Duration::from_millis(100),
        dead_after: Duration::from_millis(600),
        ..Tuning::default()
    }
}

/// An agent written by hand, for what a correct one never does.
pub async fn raw_agent(hub: &TestHub, key: &str) -> Result<View, u16> {
    let bearer = format!("Bearer {key}");
    let headers = [("Host", "localhost"), ("Authorization", bearer.as_str())];
    hub.try_ws("/ws/agent", &headers).await.map(View::new)
}

pub async fn hello(ws: &mut View, protocol: u32, hostname: &str) {
    let m = AgentToHub::Hello {
        protocol,
        version: "1".into(),
        hostname: hostname.into(),
        os: "Test OS".into(),
        knows: 0,
    };
    let text = serde_json::to_string(&m).unwrap();
    ws.ws.send(Message::text(text)).await.unwrap();
}

pub async fn closed(ws: &mut View) -> (u16, String) {
    let next = timeout(WAIT, async {
        loop {
            match ws.ws.next().await {
                Some(Ok(Message::Close(Some(c)))) => return (c.code.into(), c.reason.to_string()),
                Some(Ok(_)) => {}
                other => panic!("{other:?}"),
            }
        }
    });
    next.await.expect("not closed")
}

// ---------------------------------------------------------------- enrolment

#[tokio::test]
async fn a_new_pc_waits_for_approval_with_the_same_code_on_both_sides() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let mut pc = hub.unapproved("alpha");
    let code = pc.code().await;
    let listed = hub.get("/api/pcs/pending", Some(&cookie)).await;
    assert_eq!(listed.status, 200);
    assert!(!listed.body.contains(&code), "the web app must ask for it");
    assert!(!listed.body.contains("code"), "{}", listed.body);
    assert_eq!(hub.hub.pending_pcs().await.unwrap().len(), 1);
    let mut v = hub.viewer(&cookie).await;
    assert_eq!(v.pcs().await, []);

    let wrong = serde_json::json!({ "code": "0000-0000" });
    let res = hub.post("/api/pcs/approve", Some(&cookie), wrong).await;
    assert_eq!(res.status, 404);
    let right = serde_json::json!({ "code": code });
    let res = hub.post("/api/pcs/approve", Some(&cookie), right).await;
    assert_eq!(res.status, 200);
    pc.online().await;
    v.find(|g| match g {
        Got::Json(HubToViewer::Pcs { pcs }) => pcs.first().filter(|p| p.online).map(drop),
        _ => None,
    })
    .await;
    assert!(hub.hub.pending_pcs().await.unwrap().is_empty());
}

#[tokio::test]
async fn the_agent_endpoint_refuses_browsers_bad_keys_and_other_protocols() {
    let (hub, _) = TestHub::ready(Tuning::default()).await;
    let key = format!("Bearer {}", "ab".repeat(32));
    let k = key.as_str();
    for origin in [ORIGIN, "null", "http://127.0.0.1"] {
        let h = [("Host", HOST), ("Authorization", k), ("Origin", origin)];
        assert_eq!(hub.try_ws("/ws/agent", &h).await.unwrap_err(), 403);
    }
    let h = [("Host", "evil.test"), ("Authorization", k)];
    assert_eq!(hub.try_ws("/ws/agent", &h).await.unwrap_err(), 421);
    for bad in ["", "Bearer ", "Bearer abc", "Basic abc"] {
        let h = [("Host", HOST), ("Authorization", bad)];
        assert_eq!(hub.try_ws("/ws/agent", &h).await.unwrap_err(), 401);
    }

    let mut other = raw_agent(&hub, &"ab".repeat(32)).await.unwrap();
    hello(&mut other, PROTOCOL + 1, "x").await;
    let (code, reason) = closed(&mut other).await;
    assert_eq!(code, 4002);
    assert!(
        reason.contains("protocol 1") && reason.contains('2'),
        "{reason}"
    );
    assert!(hub.hub.pending_pcs().await.unwrap().is_empty());

    let mut rude = raw_agent(&hub, &"ab".repeat(32)).await.unwrap();
    rude.ws.send(Message::text("{}")).await.unwrap();
    assert_eq!(closed(&mut rude).await.0, 4007);
}

#[tokio::test]
async fn waiting_pcs_are_limited_cleaned_and_expire() {
    let (hub, _) = TestHub::ready(Tuning::default()).await;
    for i in 0..6 {
        let mut ws = raw_agent(&hub, &format!("{i:064}")).await.unwrap();
        hello(&mut ws, PROTOCOL, "evil\x1b[2J\u{202e}name").await;
        let code = closed(&mut ws).await.0;
        assert_eq!(code, if i < 4 { 4001 } else { 4008 }, "PC {i}");
    }
    let pending = hub.hub.pending_pcs().await.unwrap();
    assert_eq!(pending.len(), 4);
    assert_eq!(pending[0].name, "evil[2Jname");
    hub.hub.0.clock.advance(10 * 60_000);
    let late = hub.hub.approve_pc(&pending[0].code).await;
    assert!(matches!(late, Err(HubError::NoSuchCode)));
    assert!(hub.hub.pending_pcs().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_pc_approved_while_it_connects_does_not_wait_a_second_time() {
    let (hub, _) = TestHub::ready(Tuning::default()).await;
    let key = "ab".repeat(32);
    let mut first = raw_agent(&hub, &key).await.unwrap();
    let mut second = raw_agent(&hub, &key).await.unwrap();
    hello(&mut first, PROTOCOL, "alpha").await;
    let code = closed(&mut first).await.1;
    hub.hub.approve_pc(&code).await.unwrap();
    hello(&mut second, PROTOCOL, "alpha").await;
    assert_eq!(closed(&mut second).await.0, 1001);
    assert!(hub.hub.pending_pcs().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_revoked_pc_is_cut_off_at_once_and_stays_out() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let mut pc = hub.pc("alpha").await;
    let mut v = hub.viewer(&cookie).await;
    v.open(1, &pc.id, "%echo").await.unwrap();
    let body = serde_json::json!({ "pc": pc.id });
    let res = hub.post("/api/pcs/revoke", Some(&cookie), body).await;
    assert_eq!(res.status, 204);
    v.find(|g| match g {
        Got::Frame(f) if f.body == FrameBody::Closed => Some(()),
        _ => None,
    })
    .await;
    assert_eq!(v.pcs().await, []);
    assert!(matches!(pc.end().await, Err(LinkError::Revoked)));

    let mut again = TestPc::start(hub.target(), pc.key.clone(), FakePc::new("alpha"));
    assert!(matches!(again.end().await, Err(LinkError::Revoked)));
    assert!(hub.hub.pending_pcs().await.unwrap().is_empty());
}

#[tokio::test]
async fn commands_in_another_process_reach_the_running_hub() {
    let (hub, _) = TestHub::ready(Tuning::default()).await;
    let command = Hub::open(config(&hub.dir)).unwrap();
    let mut pc = hub.unapproved("alpha");
    let code = pc.code().await;
    assert_eq!(command.pending_pcs().await.unwrap()[0].code, code);
    let id = command.approve_pc(&code).await.unwrap().id;
    pc.online().await;
    command.revoke_pc(&id).await.unwrap();
    assert!(matches!(pc.end().await, Err(LinkError::Revoked)));
}

#[tokio::test]
async fn the_newest_link_of_a_pc_wins() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let mut old = hub.pc("alpha").await;
    let mut v = hub.viewer(&cookie).await;
    v.open(1, &old.id, "%echo").await.unwrap();
    let mut new = TestPc::start(hub.target(), old.key.clone(), FakePc::new("alpha-new"));
    new.online().await;
    assert!(matches!(old.end().await, Err(LinkError::Replaced)));
    while v.frame_on(1).await != FrameBody::Closed {}
    match v.ask(1, &old.id, AgentReq::Tmux).await.unwrap() {
        AgentReply::Tmux(t) => assert_eq!(t, FakePc::tree("alpha-new")),
        other => panic!("{other:?}"),
    }
    let pcs = hub.hub.pcs().await.unwrap();
    assert!(pcs.len() == 1 && pcs[0].online, "{pcs:?}");
}

// ---------------------------------------------------------------- routing

#[tokio::test]
async fn pcs_come_first_and_requests_find_their_answers() {
    let (hub, cookie) = TestHub::ready(Tuning {
        request_timeout: Duration::from_millis(300),
        ..Tuning::default()
    })
    .await;
    let (a, b) = (hub.pc("alpha").await, hub.pc("beta").await);
    let mut v = hub.viewer(&cookie).await;
    match v.next().await {
        Got::Json(HubToViewer::Pcs { pcs }) => {
            assert_eq!(pcs.len(), 2);
            assert!(pcs.iter().all(|p| p.online && p.last_seen.is_some()));
        }
        other => panic!("{other:?} came first"),
    }
    // The same id at both PCs, and one that is never answered in between.
    for (id, pc, req) in [
        (7, &a.id, AgentReq::Processes),
        (8, &a.id, AgentReq::Tmux),
        (9, &b.id, AgentReq::Tmux),
        (10, &b.id, AgentReq::Limits),
        (11, &pc_id("nobody"), AgentReq::Tmux),
    ] {
        let pc = pc.clone();
        v.send(ViewerToHub::Request { id, pc, req }).await;
    }
    let mut answers = HashMap::new();
    while answers.len() < 5 {
        let (id, result) = v
            .find(|g| match g {
                Got::Json(HubToViewer::Reply { id, result }) => Some((id, result)),
                _ => None,
            })
            .await;
        answers.insert(id, result);
    }
    assert_eq!(answers[&8], Ok(AgentReply::Tmux(FakePc::tree("alpha"))));
    assert_eq!(answers[&9], Ok(AgentReply::Tmux(FakePc::tree("beta"))));
    let no_limits = ApiError::Unavailable("no limits".into());
    assert_eq!(answers[&10], Err(no_limits));
    assert!(matches!(answers[&11], Err(ApiError::NotFound(_))));
    assert!(matches!(&answers[&7], Err(ApiError::Unavailable(m)) if m.contains("in time")));
}

#[tokio::test]
async fn requests_in_flight_are_limited() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let pc = hub.pc("alpha").await;
    let mut v = hub.viewer(&cookie).await;
    for id in 0..33 {
        let (pc, req) = (pc.id.clone(), AgentReq::Processes);
        v.send(ViewerToHub::Request { id, pc, req }).await;
    }
    let refused = v
        .find(|g| match g {
            Got::Json(HubToViewer::Reply { id, result }) => Some((id, result)),
            _ => None,
        })
        .await;
    assert!(matches!(refused, (32, Err(ApiError::Unavailable(_)))));
    for stream in 0..32 {
        v.open(stream, &pc.id, "%echo").await.unwrap();
    }
    let more = v.open(32, &pc.id, "%echo").await;
    assert!(matches!(more, Err(ApiError::Unavailable(_))));
    let twice = v.open(3, &pc.id, "%echo");
    assert!(matches!(twice.await, Err(ApiError::BadRequest(_))));
}

#[tokio::test]
async fn events_reach_only_those_who_watch_that_pc() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let (mut a, b) = (hub.pc("alpha").await, hub.pc("beta").await);
    let mut on_a = hub.viewer(&cookie).await;
    let mut on_b = hub.viewer(&cookie).await;
    let watch = |pc: &TestPc| ViewerToHub::Watch {
        pc: Some(pc.id.clone()),
    };
    on_a.send(watch(&a)).await;
    on_b.send(watch(&b)).await;
    a.fake.is_watched(true).await;
    b.fake.is_watched(true).await;
    let event = |name: &str| AgentEvent::Tmux(FakePc::tree(name));
    a.fake.events.send(event("a1")).unwrap();
    b.fake.events.send(event("b1")).unwrap();
    let next_event = async |v: &mut View| {
        v.find(|g| match g {
            Got::Json(HubToViewer::Event { pc, event }) => Some((pc, event)),
            _ => None,
        })
        .await
    };
    assert_eq!(next_event(&mut on_a).await, (a.id.clone(), event("a1")));
    assert_eq!(next_event(&mut on_b).await, (b.id.clone(), event("b1")));

    // A second watcher changes nothing for the PC; the last one leaving does.
    on_b.send(watch(&a)).await;
    b.fake.is_watched(false).await;
    drop(on_a);
    a.fake.events.send(event("a2")).unwrap();
    assert_eq!(next_event(&mut on_b).await, (a.id.clone(), event("a2")));
    assert!(*a.fake.watched.borrow());

    // The agent slows down without a link and is told again after a reconnect.
    a.stop().await;
    a.fake.is_watched(false).await;
    let mut again = TestPc::start(hub.target(), a.key.clone(), a.fake.clone());
    again.online().await;
    a.fake.is_watched(true).await;
    drop(on_b);
    a.fake.is_watched(false).await;
}

#[tokio::test]
async fn two_viewers_cannot_touch_each_others_streams() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let pc = hub.pc("alpha").await;
    let mut one = hub.viewer(&cookie).await;
    let mut two = hub.viewer(&cookie).await;
    // The same number on both, and different panes.
    one.open(1, &pc.id, "%echo").await.unwrap();
    two.open(1, &pc.id, "%log").await.unwrap();
    two.open(2, &pc.id, "%echo").await.unwrap();

    one.type_in(1, "mine").await;
    assert_eq!(one.output(1, 4).await, "mine");
    // Streams 2 to 5 exist on the link or at the other viewer, not here.
    for stream in 2..6 {
        one.type_in(stream, "intruder").await;
        assert_eq!(one.frame_on(stream).await, FrameBody::Closed);
        one.frame(stream, FrameBody::Resync).await;
        assert_eq!(one.frame_on(stream).await, FrameBody::Closed);
        one.send(ViewerToHub::Close { stream }).await;
    }
    two.type_in(2, "still here").await;
    assert_eq!(two.output(2, 10).await, "still here");
    two.type_in(1, "logged").await;
    let mut log = pc.fake.log.lock().await;
    assert_eq!(log.recv().await.unwrap(), "logged");
    assert!(log.try_recv().is_err());
    assert_eq!(pc.fake.resyncs.load(Ordering::SeqCst), 0);

    one.send(ViewerToHub::Close { stream: 1 }).await;
    until("one view closes", async || {
        pc.fake.views.load(Ordering::SeqCst) == 2
    })
    .await;
    drop(two);
    until("a viewer that leaves closes its views", async || {
        pc.fake.views.load(Ordering::SeqCst) == 0
    })
    .await;
}

#[tokio::test]
async fn opening_reports_failures_and_the_end_of_a_pane() {
    let (hub, cookie) = TestHub::ready(Tuning {
        request_timeout: Duration::from_millis(300),
        ..Tuning::default()
    })
    .await;
    let pc = hub.pc("alpha").await;
    let mut v = hub.viewer(&cookie).await;
    let none = v.open(1, &pc.id, "%none").await;
    assert!(matches!(none, Err(ApiError::NotFound(_))));
    let nobody = v.open(1, &pc_id("nobody"), "%echo").await;
    assert!(matches!(nobody, Err(ApiError::NotFound(_))));
    let never = v.open(1, &pc.id, "%never").await;
    assert!(matches!(never, Err(ApiError::Unavailable(_))));

    v.open(1, &pc.id, "%echo").await.unwrap();
    assert!(matches!(v.frame_on(1).await, FrameBody::Snapshot { .. }));
    v.type_in(1, "exit").await;
    assert_eq!(v.frame_on(1).await, FrameBody::Closed);
    v.open(1, &pc.id, "%echo").await.expect("the id is free");
}

#[tokio::test]
async fn a_long_paste_arrives_complete_and_in_order() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let pc = hub.pc("alpha").await;
    let mut v = hub.viewer(&cookie).await;
    v.open(1, &pc.id, "%log").await.unwrap();
    let text: String = (0..100_000).map(|n| format!("{n:09}\n")).collect();
    for part in text.as_bytes().chunks(300_000) {
        v.type_in(1, std::str::from_utf8(part).unwrap()).await;
    }
    v.type_in(1, "end").await;
    let mut got = String::new();
    let mut log = pc.fake.log.lock().await;
    while !got.ends_with("end") {
        got += &timeout(WAIT, log.recv()).await.unwrap().unwrap();
    }
    assert!(got == text + "end", "{} bytes came", got.len());
}

/// Pastes `parts`, the last one with `last`, and types a key after it.
async fn paste(v: &mut View, parts: Vec<Bytes>) {
    let count = parts.len();
    for (i, data) in parts.into_iter().enumerate() {
        let last = i + 1 == count;
        v.frame(1, FrameBody::Paste { last, data }).await;
    }
    v.type_in(1, "key").await;
}

#[tokio::test]
async fn a_paste_arrives_complete_with_one_end_and_never_mixes_with_another() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let pc = hub.pc("alpha").await;
    let text = |c: char| -> Bytes {
        let lines = (0..100_000).map(|n| format!("{c}{n:08}\n"));
        lines.collect::<String>().into()
    };
    let (a, b) = (text('a'), text('b'));
    assert_eq!(a.len(), 1_000_000);
    let mut one = hub.viewer(&cookie).await;
    let mut two = hub.viewer(&cookie).await;
    one.open(1, &pc.id, "%log").await.unwrap();
    two.open(1, &pc.id, "%log").await.unwrap();
    // In one frame, and in several with an empty final one.
    let in_parts = vec![b.slice(..300_000), b.slice(300_000..), Bytes::new()];
    tokio::join!(paste(&mut one, vec![a.clone()]), paste(&mut two, in_parts));

    let mut got = [vec![], vec![]];
    let mut ended = [false; 2];
    let mut pastes = pc.fake.pastes.lock().await;
    while ended != [true; 2] {
        let (view, data, last) = timeout(WAIT, pastes.recv()).await.unwrap().unwrap();
        assert!(!ended[view], "something came after the end");
        got[view].extend_from_slice(&data);
        ended[view] = last;
    }
    assert!(got[0] == a && got[1] == b, "incomplete or mixed");
    let mut log = pc.fake.log.lock().await;
    for _ in 0..2 {
        assert_eq!(timeout(WAIT, log.recv()).await.unwrap().unwrap(), "key");
    }
    assert!(pastes.try_recv().is_err());
}

#[tokio::test]
async fn a_paste_that_a_pane_does_not_read_closes_it() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let pc = hub.pc("alpha").await;
    let mut v = hub.viewer(&cookie).await;
    v.open(1, &pc.id, "%stuck").await.unwrap();
    let data = Bytes::from(vec![b'x'; 1 << 19]);
    for _ in 0..14 {
        let (last, data) = (false, data.clone());
        v.frame(1, FrameBody::Paste { last, data }).await;
    }
    let mut end = v.frame_on(1).await;
    while matches!(end, FrameBody::Snapshot { .. }) {
        end = v.frame_on(1).await;
    }
    assert_eq!(end, FrameBody::Closed, "a lost part must show");
}

#[tokio::test]
async fn a_pane_that_does_not_read_is_closed_and_holds_up_nobody() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let pc = hub.pc("alpha").await;
    let mut v = hub.viewer(&cookie).await;
    v.open(1, &pc.id, "%stuck").await.unwrap();
    v.open(2, &pc.id, "%echo").await.unwrap();
    let paste = "x".repeat(1 << 19);
    for _ in 0..5 {
        v.type_in(1, &paste).await;
    }
    v.type_in(2, "alive").await;
    assert_eq!(v.output(2, 5).await, "alive");
    // The pane's own channel takes 2 MB, the agent keeps 4 MB more.
    for _ in 0..9 {
        v.type_in(1, &paste).await;
    }
    let mut end = v.frame_on(1).await;
    while matches!(end, FrameBody::Snapshot { .. }) {
        end = v.frame_on(1).await;
    }
    assert_eq!(end, FrameBody::Closed, "lost input must show");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_slow_viewer_costs_others_nothing_and_recovers() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let pc = hub.pc("alpha").await;
    let mut slow = hub.viewer(&cookie).await;
    let mut fast = hub.viewer(&cookie).await;
    slow.open(1, &pc.id, "%flood").await.unwrap();
    fast.open(1, &pc.id, "%flood").await.unwrap();
    fast.open(2, &pc.id, "%echo").await.unwrap();
    let started = std::time::Instant::now();
    // `slow` is not read from here on. 30 MB is far more than all buffers on the way.
    let (mut lines, mut bytes) = (None, 0usize);
    let mut screens0 = 0;
    let t0 = std::time::Instant::now();
    while bytes < 30_000_000 {
        if screens0 % 10 == 0 {
            eprintln!(
                "{:?} {bytes} {screens0} {}",
                t0.elapsed(),
                pc.fake.resyncs.load(Ordering::SeqCst)
            );
        }
        match fast.frame_on(1).await {
            FrameBody::Snapshot { .. } => {
                lines = None;
                screens0 += 1;
            }
            FrameBody::Output(b) => {
                bytes += b.len();
                let text = std::str::from_utf8(&b).unwrap();
                for line in text.lines().filter(|l| l.len() == 9) {
                    lines = line.parse::<u64>().ok();
                }
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(lines.is_some());
    fast.type_in(2, "key").await;
    assert_eq!(fast.output(2, 3).await, "key");
    let asked = pc.fake.resyncs.load(Ordering::SeqCst);
    let most = 2 * (started.elapsed().as_millis() / 100 + 1);
    println!("{asked} new screens, at most {most} allowed");
    assert!(u128::from(asked) <= most, "{asked} screens, allowed {most}");

    // Reading again: old output, then one new screen that continues without a gap.
    let mut screens = 0;
    let mut at: Option<u64> = None;
    while screens < 2 {
        match slow.frame_on(1).await {
            FrameBody::Snapshot { data, .. } => {
                screens += 1;
                let text = String::from_utf8(data.to_vec()).unwrap();
                at = text.trim().parse().ok();
            }
            FrameBody::Output(_) => {}
            other => panic!("{other:?}"),
        }
    }
    let first = loop {
        if let FrameBody::Output(b) = slow.frame_on(1).await {
            break String::from_utf8(b.to_vec()).unwrap();
        }
    };
    let first: u64 = first.lines().next().unwrap().parse().unwrap();
    assert_eq!(Some(first), at);
}

/// The reader pauses after each frame, so it is always slower than the flood.
#[tokio::test]
async fn a_flood_shows_a_few_exact_screens_per_second() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let pc = hub.pc("alpha").await;
    let mut v = hub.viewer(&cookie).await;
    v.open(1, &pc.id, "%flood").await.unwrap();
    let started = std::time::Instant::now();
    let (mut screens, mut next_line) = (0, None);
    while started.elapsed() < Duration::from_secs(2) {
        tokio::time::sleep(Duration::from_millis(5)).await;
        match v.frame_on(1).await {
            FrameBody::Snapshot { data, .. } => {
                screens += 1;
                let text = String::from_utf8(data.to_vec()).unwrap();
                next_line = text.trim().parse::<u64>().ok();
            }
            FrameBody::Output(b) => {
                if let Some(expected) = next_line.take() {
                    let text = String::from_utf8(b.to_vec()).unwrap();
                    assert_eq!(text.lines().next().unwrap().parse(), Ok(expected));
                }
            }
            other => panic!("{other:?}"),
        }
    }
    let asked = u128::from(pc.fake.resyncs.load(Ordering::SeqCst));
    println!("{asked} asked, {screens} shown");
    assert!(asked > 0 && screens > 1, "{asked} asked, {screens} shown");
    assert!(asked <= started.elapsed().as_millis() / 100 + 1, "{asked}");
}

#[tokio::test]
async fn a_viewer_that_stays_stuck_is_closed() {
    let (hub, cookie) = TestHub::ready(Tuning {
        stall: Duration::from_millis(300),
        ..Tuning::default()
    })
    .await;
    let pc = hub.pc("alpha").await;
    let mut stuck = hub.viewer(&cookie).await;
    stuck.open(1, &pc.id, "%flood").await.unwrap();
    until("its view ends", async || {
        pc.fake.views.load(Ordering::SeqCst) == 0
    })
    .await;
}

#[tokio::test]
async fn malformed_messages_end_the_connection() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let long = "x".repeat(70_000);
    let output = Frame {
        stream: 1,
        body: FrameBody::Output(Bytes::new()),
    };
    for bad in [
        Message::text("{"),
        Message::text(r#"{"type":"run","command":"ls"}"#),
        Message::text(long),
        Message::binary(&b"\0\0"[..]),
        Message::Binary(output.encode()),
    ] {
        let mut v = hub.viewer(&cookie).await;
        v.ws.send(bad).await.unwrap();
        assert_eq!(v.close_code().await, 4007);
    }
}

// ---------------------------------------------------------------- broken links

#[tokio::test]
async fn when_one_pc_drops_the_other_goes_on() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let (mut a, b) = (hub.pc("alpha").await, hub.pc("beta").await);
    let mut v = hub.viewer(&cookie).await;
    v.open(1, &a.id, "%echo").await.unwrap();
    v.open(2, &b.id, "%echo").await.unwrap();
    let (pc, req) = (a.id.clone(), AgentReq::Processes);
    v.send(ViewerToHub::Request { id: 1, pc, req }).await;
    v.type_in(1, "x").await;
    assert_eq!(v.output(1, 1).await, "x");
    a.stop().await;

    let (mut closed, mut offline, mut listed) = (false, false, false);
    while !(closed && offline && listed) {
        match v.next().await {
            Got::Frame(f) => {
                closed |= f.stream == 1 && f.body == FrameBody::Closed;
                assert!(f.stream == 1 || matches!(f.body, FrameBody::Snapshot { .. }));
            }
            Got::Json(HubToViewer::Reply { id: 1, result }) => {
                assert_eq!(result, Err(ApiError::Offline));
                offline = true;
            }
            Got::Json(HubToViewer::Pcs { pcs }) => {
                listed |= pcs.iter().all(|p| p.online == (p.id == b.id));
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(
        v.ask(2, &a.id, AgentReq::Tmux).await,
        Err(ApiError::Offline)
    );
    assert_eq!(v.open(3, &a.id, "%echo").await, Err(ApiError::Offline));
    v.type_in(2, "fine").await;
    assert_eq!(v.output(2, 4).await, "fine");
}

#[tokio::test]
async fn agents_return_after_a_hub_restart() {
    let (mut hub, cookie) = TestHub::ready(Tuning::default()).await;
    let mut pc = hub.pc("alpha").await;
    let mut v = hub.viewer(&cookie).await;
    v.pcs().await;
    // Read meanwhile, as a browser does: an unanswered ping would hide the reason.
    let ((), code) = tokio::join!(hub.stop(), v.close_code());
    assert_eq!(code, 1001);
    let offline = |s: &LinkStatus| matches!(s, LinkStatus::Offline { .. });
    timeout(WAIT, pc.status.wait_for(offline))
        .await
        .unwrap()
        .unwrap();
    hub.restart().await;
    pc.online().await;
    let mut v = hub.viewer(&cookie).await;
    assert!(v.ask(1, &pc.id, AgentReq::Tmux).await.is_ok());
}

#[tokio::test]
async fn the_hub_drops_silent_agents_and_viewers() {
    let (hub, cookie) = TestHub::ready(quick()).await;
    let pc = hub.pc("alpha").await;
    let key = std::fs::read_to_string(&pc.key).unwrap();
    // A healthy link lives longer than the limit, thanks to the pings.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(hub.hub.pcs().await.unwrap()[0].online);

    let mut silent = raw_agent(&hub, &key).await.unwrap();
    hello(&mut silent, PROTOCOL, "alpha").await;
    let _frozen_viewer = hub.viewer(&cookie).await;
    // Neither socket is read any more, so no ping is answered.
    until("the agent counts as offline", async || {
        !hub.hub.pcs().await.unwrap()[0].online
    })
    .await;
    until("the viewer is gone", async || {
        hub.hub.0.routing.viewers() == 0
    })
    .await;
}

#[tokio::test]
async fn the_agent_notices_a_silent_hub() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("hub.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let (status, mut seen) = watch::channel(LinkStatus::Connecting);
    let cfg = LinkConfig {
        hub: HubTarget::Socket(path),
        key_path: dir.path().join("key"),
        status: Some(status),
    };
    let timing = LinkTiming {
        dead_after: Duration::from_millis(300),
        ..LinkTiming::default()
    };
    let agent = link::run_timed(cfg, FakePc::new("a"), std::future::pending(), timing);
    let agent = tokio::spawn(agent);
    let (socket, _) = listener.accept().await.unwrap();
    let _ws = tokio_tungstenite::accept_async(socket).await.unwrap();
    let silent =
        |s: &LinkStatus| matches!(s, LinkStatus::Offline { reason } if reason.contains("silent"));
    timeout(WAIT, seen.wait_for(silent)).await.unwrap().unwrap();
    agent.abort();
}

#[tokio::test]
async fn an_agent_that_is_dropped_does_not_stay_online() {
    let (hub, _) = TestHub::ready(Tuning::default()).await;
    let pc = hub.pc("alpha").await;
    pc.task.abort();
    until("the PC is offline", async || {
        !hub.hub.pcs().await.unwrap()[0].online
    })
    .await;
}

#[tokio::test]
async fn an_answer_that_would_block_the_link_is_refused() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let pc = hub.pc("alpha").await;
    let mut v = hub.viewer(&cookie).await;
    let history = AgentReq::History { from: 0, to: 1 };
    pc.fake.history_samples.store(5_000, Ordering::SeqCst);
    assert!(v.ask(1, &pc.id, history.clone()).await.is_ok());
    pc.fake.history_samples.store(20_000, Ordering::SeqCst);
    let refused = v.ask(2, &pc.id, history).await;
    assert!(matches!(refused, Err(ApiError::Unavailable(m)) if m.contains("too large")));
}

// ---------------------------------------------------------------- agent side

#[test]
fn a_hub_address_must_be_https() {
    for bad in [
        "http://hub.test",
        "http://localhost:7430",
        "http://127.0.0.1:7430",
        "ws://[::1]:7430",
        "ws://192.0.2.1:7430",
        "hub.test",
        "https://user@hub.test",
        "https://hub.test/path",
        "https://:443",
        "",
    ] {
        let r = HttpsUrl::parse(bad);
        assert!(matches!(r, Err(LinkError::BadUrl(_))), "{bad}: {r:?}");
    }
    for good in ["https://hub.test", "wss://hub.test:8443/", "https://[::1]"] {
        assert!(HttpsUrl::parse(good).is_ok(), "{good}");
    }
}

#[tokio::test]
async fn the_agent_checks_its_key_file() {
    let dir = TempDir::new().unwrap();
    let run = async |key: PathBuf| {
        let cfg = LinkConfig {
            hub: HubTarget::Socket(dir.path().join("no.sock")),
            key_path: key,
            status: None,
        };
        let never = std::future::pending();
        timeout(WAIT, link::run(cfg, FakePc::new("a"), never)).await
    };
    let key = dir.path().join("key");
    std::fs::write(&key, "ab".repeat(32)).unwrap();
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
    let r = run(key.clone()).await.unwrap();
    assert!(matches!(r, Err(LinkError::Key { .. })), "{r:?}");
    std::fs::write(&key, "short").unwrap();
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    let r = run(key).await.unwrap();
    assert!(matches!(r, Err(LinkError::Key { .. })), "{r:?}");
}

/// The program must carry a TLS provider: the agent keeps retrying instead of giving up with `NoTls`.
#[tokio::test]
async fn an_https_hub_that_does_not_speak_tls_is_retried() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let _ = s.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
        }
    });
    let dir = TempDir::new().unwrap();
    let (status, mut seen) = watch::channel(LinkStatus::Connecting);
    let cfg = LinkConfig {
        hub: HubTarget::Https(HttpsUrl::parse(&format!("https://{addr}")).unwrap()),
        key_path: dir.path().join("key"),
        status: Some(status),
    };
    let agent = link::run(cfg, FakePc::new("a"), std::future::pending());
    let offline = seen.wait_for(|s| matches!(s, LinkStatus::Offline { .. }));
    tokio::select! {
        r = agent => panic!("the agent gave up: {r:?}"),
        s = timeout(WAIT, offline) => { s.unwrap().unwrap(); }
    }
}
