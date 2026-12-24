//! One test or more for each way in that a review of the hub found open.

use std::{
    fmt::Write as _,
    os::unix::{
        fs::{FileTypeExt, PermissionsExt, symlink},
        net::UnixListener as StdListener,
    },
    path::Path,
    sync::Mutex,
};

use serde_json::json;
use tokio::net::{TcpStream, UnixListener};
use tracing::{Event, Metadata, Subscriber, field, span};

use super::{
    http::behind_proxy,
    sockets::{hello, raw_agent},
    *,
};
use crate::{
    lanes::{Lanes, Limits, Next, Wire},
    routing::Routing,
    secret::Digest32,
    socket::{self, own_uid},
};

fn set_mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

// ---------------------------------------------------------------- who can be at the other end

#[tokio::test]
async fn the_socket_is_private() {
    let hub = TestHub::start(Tuning::default()).await;
    let meta = |p: &Path| std::fs::symlink_metadata(p).unwrap();
    assert!(meta(&hub.socket).file_type().is_socket());
    assert_eq!(meta(&hub.socket).permissions().mode() & 0o777, 0o600);
    let folder = meta(hub.socket.parent().unwrap());
    assert_eq!(folder.permissions().mode() & 0o777, 0o700);
}

#[tokio::test]
async fn a_folder_that_others_could_change_is_refused() {
    let dir = TempDir::new().unwrap();
    let refused = async |path: &Path, own: u32| {
        let r = socket::bind(path, own).await;
        assert!(matches!(r, Err(HubError::Config(_))), "{path:?}: {r:?}");
    };
    let real = dir.path().join("real");
    std::fs::create_dir(&real).unwrap();
    for mode in [0o755, 0o770, 0o701] {
        set_mode(&real, mode);
        refused(&real.join("s"), own_uid()).await;
    }
    set_mode(&real, 0o700);
    refused(&real.join("s"), own_uid() + 1).await;
    symlink(&real, dir.path().join("link")).unwrap();
    refused(&dir.path().join("link/s"), own_uid()).await;
    refused(Path::new("s"), own_uid()).await;

    std::fs::write(real.join("s"), "not a socket").unwrap();
    refused(&real.join("s"), own_uid()).await;
    assert!(real.join("s").exists());
    std::fs::remove_file(real.join("s")).unwrap();
    socket::bind(&real.join("s"), own_uid()).await.unwrap();
}

#[tokio::test]
async fn only_a_dead_socket_is_replaced_and_only_by_one_hub() {
    let dir = TempDir::new().unwrap();
    let hub = Hub::open(config(&dir)).unwrap();
    let path = config(&dir).socket;
    drop(hub.bind().await.unwrap());
    assert!(path.exists(), "left behind, as after a crash");
    let (a, b) = tokio::join!(hub.bind(), hub.bind());
    let in_use = |r: &Result<_, HubError>| matches!(r, Err(HubError::SocketInUse(_)));
    assert!(a.is_ok() != b.is_ok() && (in_use(&a) || in_use(&b)));
    // Even when the running hub's socket is no longer in its place.
    std::fs::remove_file(&path).unwrap();
    assert!(in_use(&hub.bind().await));
    drop((a, b));

    // Something that answers but does not know about the lock.
    let _other = StdListener::bind(&path).unwrap();
    assert!(in_use(&hub.bind().await));
    std::os::unix::net::UnixStream::connect(&path).expect("it was not touched");
}

#[tokio::test]
async fn another_user_gets_no_answer_from_the_hub() {
    let dir = TempDir::new().unwrap();
    let mut bound = Hub::open(config(&dir)).unwrap().bind().await.unwrap();
    // As seen from a hub of someone else, this test is the stranger.
    bound.doors.allowed_uids = [own_uid() + 1, 0];
    let server = tokio::spawn(bound.serve(std::future::pending()));
    let mut s = UnixStream::connect(config(&dir).socket).await.unwrap();
    // Fails when the hub was faster to hang up.
    let _ = s
        .write_all(b"GET /api/session HTTP/1.1\r\nHost: hub.test\r\n\r\n")
        .await;
    let mut answer = vec![];
    // An error is fine too: a reset because the request was never read.
    let _ = timeout(WAIT, s.read_to_end(&mut answer)).await.unwrap();
    assert!(answer.is_empty(), "{}", String::from_utf8_lossy(&answer));
    server.abort();
}

#[tokio::test]
async fn the_agent_sends_nothing_to_another_users_socket() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("hub.sock");
    let squatter = UnixListener::bind(&path).unwrap();
    let (status, mut seen) = watch::channel(LinkStatus::Connecting);
    let cfg = LinkConfig {
        hub: HubTarget::Socket(path),
        key_path: dir.path().join("key"),
        status: Some(status),
    };
    let timing = LinkTiming {
        hub_uid: own_uid() + 1,
        ..LinkTiming::default()
    };
    let agent = link::run_timed(cfg, FakePc::new("a"), std::future::pending(), timing);
    let agent = tokio::spawn(agent);
    let (mut s, _) = squatter.accept().await.unwrap();
    let mut got = vec![];
    timeout(WAIT, s.read_to_end(&mut got))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got.len(), 0, "the key may be in there");
    let refused =
        |s: &LinkStatus| matches!(s, LinkStatus::Offline { reason } if reason.contains("belongs"));
    timeout(WAIT, seen.wait_for(refused))
        .await
        .unwrap()
        .unwrap();
    agent.abort();
}

#[tokio::test]
async fn tcp_is_off_unless_asked_for_and_then_loopback_only() {
    for bad in ["0.0.0.0:1", "[::]:1", "192.0.2.1:1", "[::ffff:192.0.2.1]:1"] {
        assert!(TcpListen::loopback(bad.parse().unwrap()).is_err(), "{bad}");
    }
    assert!(TcpListen::loopback("[::1]:1".parse().unwrap()).is_ok());
    let dir = TempDir::new().unwrap();
    let cfg = HubConfig {
        tcp: None,
        ..config(&dir)
    };
    let bound = Hub::open(cfg).unwrap().bind().await.unwrap();
    assert_eq!(bound.tcp_address(), None);
}

// ---------------------------------------------------------------- forged addresses

/// How many of these guesses, each with another forged address, had the password checked.
async fn guesses<S: socket::Io>(connect: impl AsyncFn() -> S) -> usize {
    let mut checked = 0;
    for i in 0..8 {
        let from = format!("100.64.1.{i}");
        let headers = [
            ("Host", HOST),
            ("Origin", ORIGIN),
            ("X-Forwarded-For", from.as_str()),
        ];
        let body = json!({ "password": "a wrong password" }).to_string();
        let res = exchange(connect().await, "POST", "/api/login", &headers, &body).await;
        checked += usize::from(res.status == 401);
    }
    checked
}

#[tokio::test]
async fn a_forwarded_address_counts_only_from_the_systems_proxy() {
    let (hub, _) = TestHub::ready(Tuning::default()).await;
    let tcp = hub.tcp.unwrap();
    let over_tcp = guesses(async || TcpStream::connect(tcp).await.unwrap()).await;
    assert_eq!(over_tcp, 5, "all count for the one real address");
    let own = guesses(async || UnixStream::connect(&hub.socket).await.unwrap()).await;
    assert_eq!(own, 5, "this user is not the proxy");
    // Neither of them has used up the tries of the hub's own user.
    hub.login().await;
}

#[tokio::test]
async fn an_agent_without_https_is_refused_over_tcp() {
    let (hub, _) = TestHub::ready(Tuning::default()).await;
    let key = format!("Bearer {}", "ab".repeat(32));
    let headers = [("Host", "localhost"), ("Authorization", key.as_str())];
    let tcp = TcpStream::connect(hub.tcp.unwrap()).await.unwrap();
    let res = exchange(tcp, "GET", "/ws/agent", &headers, "").await;
    assert_eq!(res.status, 421);
}

// ---------------------------------------------------------------- copied keys

/// Collects warnings of this thread.
#[derive(Clone, Default)]
struct Warnings(Arc<Mutex<String>>);

impl Subscriber for Warnings {
    fn enabled(&self, m: &Metadata<'_>) -> bool {
        *m.level() <= tracing::Level::WARN
    }
    fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }
    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut text = self.0.lock().unwrap();
        event.record(&mut |f: &field::Field, v: &dyn std::fmt::Debug| {
            write!(text, "{f}={v:?} ").unwrap();
        });
    }
    fn enter(&self, _: &span::Id) {}
    fn exit(&self, _: &span::Id) {}
}

#[tokio::test]
async fn a_replaced_link_is_logged_and_shown_with_both_addresses() {
    let warnings = Warnings::default();
    let _guard = tracing::subscriber::set_default(warnings.clone());
    let (mut hub, cookie) = TestHub::ready(behind_proxy()).await;
    let mut pc = hub.pc("alpha").await;
    let shown = async |hub: &TestHub| {
        let res = hub.get("/api/pcs/replacements", Some(&cookie)).await;
        serde_json::from_str::<serde_json::Value>(&res.body).unwrap()
    };
    assert_eq!(shown(&hub).await, json!([]));

    let key = std::fs::read_to_string(&pc.key).unwrap();
    let bearer = format!("Bearer {}", key.trim());
    let headers = [
        ("Host", HOST),
        ("Authorization", bearer.as_str()),
        ("X-Forwarded-For", "198.51.100.7"),
    ];
    let before = hub.hub.0.clock.now();
    let mut thief = View::new(hub.try_ws("/ws/agent", &headers).await.unwrap());
    hello(&mut thief, PROTOCOL, "alpha").await;
    assert!(matches!(pc.end().await, Err(LinkError::Replaced)));

    until("it is shown", async || shown(&hub).await != json!([])).await;
    let all = shown(&hub).await;
    let at = all[0]["at"].as_i64().unwrap();
    assert!(at >= before && at <= hub.hub.0.clock.now());
    let expected = json!([{ "pc": pc.id, "at": at,
        "old_address": "this PC", "new_address": "198.51.100.7" }]);
    assert_eq!(all, expected);
    let log = warnings.0.lock().unwrap().clone();
    assert!(
        log.contains(r#"old_address="this PC""#) && log.contains(r#"new_address="198.51.100.7""#),
        "{log}"
    );
    hub.stop().await;
    hub.restart().await;
    assert_eq!(shown(&hub).await, expected, "after a restart");
}

// ---------------------------------------------------------------- names

/// Approves a PC that calls itself `name`.
async fn named(hub: &TestHub, key: &str, name: &str) -> PcInfo {
    let mut ws = raw_agent(hub, key).await.unwrap();
    hello(&mut ws, PROTOCOL, name).await;
    let code = sockets::closed(&mut ws).await.1;
    hub.hub.approve_pc(&code).await.unwrap()
}

#[tokio::test]
async fn an_older_agent_gets_no_question_that_it_cannot_read() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let key = "aa".repeat(32);
    let pc = named(&hub, &key, "alpha").await.id;
    let mut ws = raw_agent(&hub, &key).await.unwrap();
    // As agents wrote it before there was `knows`.
    let old = r#"{"type":"hello","protocol":1,"version":"0.1.0","hostname":"alpha","os":"x"}"#;
    ws.ws.send(Message::text(old)).await.unwrap();
    until("online", async || hub.hub.pcs().await.unwrap()[0].online).await;
    let mut v = hub.viewer(&cookie).await;
    let folder = "/".to_owned();
    let req = AgentReq::Git(deskroost_proto::git::Req::State { folder });
    let answer = v.ask(1, &pc, req).await;
    assert!(matches!(answer, Err(ApiError::Unavailable(m)) if m.contains("too old")));
    // Nothing but the greeting of the hub went out.
    while let Ok(Some(Ok(m))) = timeout(Duration::from_millis(300), ws.ws.next()).await {
        assert!(!m.to_text().unwrap_or("").contains("git"));
    }
    assert!(hub.hub.pcs().await.unwrap()[0].online);
}

#[tokio::test]
async fn a_pc_cannot_change_its_name() {
    let (hub, _) = TestHub::ready(Tuning::default()).await;
    let key = "aa".repeat(32);
    assert_eq!(named(&hub, &key, "alpha").await.name, "alpha");
    let mut ws = raw_agent(&hub, &key).await.unwrap();
    hello(&mut ws, PROTOCOL, "beta").await;
    until("online", async || hub.hub.pcs().await.unwrap()[0].online).await;
    assert_eq!(hub.hub.pcs().await.unwrap()[0].name, "alpha");
    assert_eq!(hub.hub.0.routing.pcs()[0].name, "alpha");
}

#[tokio::test]
async fn names_are_unique_and_only_the_owner_changes_them() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let first = named(&hub, &"aa".repeat(32), "Ärger").await;
    let second = named(&hub, &"bb".repeat(32), "äRGER").await;
    assert_eq!(second.name, "äRGER 2");
    let long = "x".repeat(64);
    let third = named(&hub, &"cc".repeat(32), &long).await;
    let fourth = named(&hub, &"dd".repeat(32), &long).await;
    assert!(fourth.name != third.name && fourth.name.chars().count() <= 64);

    let mut v = hub.viewer(&cookie).await;
    v.pcs().await;
    let rename = async |pc: &PcId, name: &str| {
        let body = json!({ "pc": pc, "name": name });
        hub.post("/api/pcs/rename", Some(&cookie), body).await
    };
    for bad in ["", "  ", &"x".repeat(65), "a\nb", "a\u{202e}b", "a\x1b[2J"] {
        assert_eq!(rename(&second.id, bad).await.status, 400, "{bad:?}");
    }
    let taken = rename(&second.id, " ärger ").await;
    assert_eq!(
        (taken.status, taken.body.contains("name_taken")),
        (409, true)
    );
    let nobody = PcId("nobody".into());
    assert_eq!(rename(&nobody, "desk").await.status, 404);
    assert_eq!(rename(&first.id, "ÄRGER").await.status, 204, "its own name");
    assert_eq!(rename(&second.id, " Desk 1 ").await.status, 204);
    let name_of = |pcs: Vec<PcInfo>| pcs.into_iter().find(|p| p.id == second.id).unwrap().name;
    let mut name = name_of(v.pcs().await);
    while name != "Desk 1" {
        name = name_of(v.pcs().await);
    }
    assert_eq!(name_of(hub.hub.pcs().await.unwrap()), "Desk 1");

    // From the command line, in another process.
    let command = Hub::open(config(&hub.dir)).unwrap();
    command.rename_pc(&second.id, "Sofa").await.unwrap();
    while name_of(v.pcs().await) != "Sofa" {}
}

// ---------------------------------------------------------------- approval codes

#[tokio::test]
async fn wrong_approval_codes_are_limited() {
    let (hub, cookie) = TestHub::ready(Tuning::default()).await;
    let approve = async |code: &str| {
        let body = json!({ "code": code });
        hub.post("/api/pcs/approve", Some(&cookie), body).await
    };
    let code = async |key: &str| {
        let mut ws = raw_agent(&hub, key).await.unwrap();
        hello(&mut ws, PROTOCOL, "pc").await;
        sockets::closed(&mut ws).await.1
    };
    for i in 0..7 {
        let right = code(&format!("{i:064}")).await;
        assert_eq!(approve(&right).await.status, 200, "right ones are free");
    }
    let right = code(&"ab".repeat(32)).await;
    for _ in 0..5 {
        assert_eq!(approve("0000-0000").await.status, 404);
    }
    let res = approve(&right).await;
    assert_eq!(res.status, 429);
    assert!(res.headers["retry-after"].parse::<u64>().unwrap() <= 20);
    hub.login().await;
    hub.hub.0.clock.advance(20_000);
    assert_eq!(approve(&right).await.status, 200);
}

// ---------------------------------------------------------------- logout

const SESSION: Digest32 = Digest32([0; 32]);

/// A link nobody reads yet, and a viewer with an open stream on it.
fn typing() -> (Arc<Routing>, Arc<Lanes>, u64, u32) {
    let id = PcId("a".into());
    let info = PcInfo {
        id: id.clone(),
        name: "a".into(),
        os: String::new(),
        online: false,
        last_seen: None,
    };
    let lanes = || {
        Arc::new(Lanes::new(Limits {
            stream: 1000,
            terminal: usize::MAX,
            json: 1 << 20,
        }))
    };
    let routing = Arc::new(Routing::new(vec![info], Arc::new(Tuning::default())));
    let link = lanes();
    routing
        .link_up(&id, String::new(), "x".into(), 0, 0, link.clone())
        .unwrap();
    let viewer = routing.viewer_up(SESSION, lanes(), Arc::default()).unwrap();
    routing.open(viewer, 1, &id, PaneId("%1".into())).unwrap();
    let (_, stream) = routing.stream_target(viewer, 1).unwrap();
    (routing, link, viewer, stream)
}

/// What the agent would act on: input that comes before `Close`.
async fn input_before_close(link: &Lanes) -> usize {
    let mut input = 0;
    loop {
        let next = timeout(WAIT, link.next()).await.expect("no Close came");
        match next {
            Next::Send(Wire::Text(t)) if t.windows(7).any(|w| w == b"\"close\"") => return input,
            Next::Send(Wire::Binary(_)) => input += 1,
            _ => {}
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn input_that_waits_for_room_does_not_slip_through_a_logout() {
    for _ in 0..2000 {
        let (routing, link, _, stream) = typing();
        let full = FrameBody::Input(Bytes::from(vec![b'x'; 800]));
        link.push_when_room(stream, full).await.unwrap();
        let (l, late) = (link.clone(), Bytes::from(vec![b'y'; 200]));
        let waiter = tokio::spawn(async move {
            let _ = l.push_when_room(stream, FrameBody::Input(late)).await;
        });
        tokio::time::sleep(Duration::from_micros(200)).await;
        let logout = tokio::task::spawn_blocking(move || routing.end_sessions(|_, _| true));
        logout.await.unwrap();
        waiter.await.unwrap();
        assert_eq!(input_before_close(&link).await, 0);
    }
}

#[tokio::test]
async fn a_logout_also_stops_input_of_viewers_and_streams_that_closed_before() {
    let data = Bytes::from_static(b"typed");
    let last = true;
    let inputs = [
        FrameBody::Input(data.clone()),
        FrameBody::Paste { last, data },
    ];
    for (body, close_stream, logout) in inputs.iter().flat_map(|body| {
        [(true, true), (true, false), (false, true), (false, false)].map(|(c, l)| (body, c, l))
    }) {
        let (routing, link, viewer, stream) = typing();
        link.push_when_room(stream, body.clone()).await.unwrap();
        if close_stream {
            routing.close_stream(viewer, 1);
        } else {
            routing.viewer_down(viewer);
        }
        routing.end_sessions(|s, _| logout && *s == SESSION);
        let expected = usize::from(!logout);
        assert_eq!(input_before_close(&link).await, expected, "{body:?}");
    }
}

// ---------------------------------------------------------------- slow headers

#[tokio::test]
async fn a_request_header_that_trickles_in_is_cut_off() {
    let (hub, cookie) = TestHub::ready(Tuning {
        head_within: Duration::from_millis(400),
        ..Tuning::default()
    })
    .await;
    let mut viewer = hub.viewer(&cookie).await;
    let pc = hub.pc("alpha").await;
    let started = std::time::Instant::now();
    let mut s = UnixStream::connect(&hub.socket).await.unwrap();
    s.write_all(b"GET / HTTP/1.1\r\nHost: hub.test\r\nX: ")
        .await
        .unwrap();
    let (mut read, mut write) = s.into_split();
    let trickle = tokio::spawn(async move {
        while write.write_all(b"a").await.is_ok() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    let mut rest = vec![];
    let _ = timeout(Duration::from_secs(5), read.read_to_end(&mut rest))
        .await
        .expect("still open");
    assert!(started.elapsed() >= Duration::from_millis(400));
    trickle.await.unwrap();
    // Connections that asked in time live on.
    assert!(viewer.ask(1, &pc.id, AgentReq::Tmux).await.is_ok());
}

// ---------------------------------------------------------------- password reset

#[tokio::test]
async fn a_password_reset_ends_sessions_and_keeps_pcs() {
    for other_process in [false, true] {
        let (hub, cookie) = TestHub::ready(Tuning {
            address_burst: 100.0,
            ..Tuning::default()
        })
        .await;
        let mut pc = hub.pc("alpha").await;
        let mut v = hub.viewer(&cookie).await;
        v.pcs().await;
        let owner = if other_process {
            Hub::open(config(&hub.dir)).unwrap()
        } else {
            hub.hub.clone()
        };
        let setup = async |code: &str, password: &str| {
            let body = json!({ "code": code, "password": password });
            hub.post("/api/setup", None, body).await.status
        };
        let burnt = owner.reset_password().await.unwrap().code;
        assert_eq!(v.close_code().await, 4005);
        let state = hub.get("/api/session", Some(&cookie)).await.body;
        assert_eq!(state, r#"{"state":"setup"}"#);
        let old = json!({ "password": PASSWORD });
        assert_eq!(hub.post("/api/login", None, old.clone()).await.status, 403);
        for _ in 0..5 {
            assert_eq!(setup("0000-0000-0000", "a brand new password").await, 403);
        }
        assert_eq!(setup(&burnt, "a brand new password").await, 403);

        let code = owner.reset_password().await.unwrap();
        let life = code.expires_at - hub.hub.0.clock.now();
        assert!(life > 14 * 60_000 && life <= 15 * 60_000);
        assert_eq!(setup(&code.code, "a brand new password").await, 200);
        assert_eq!(setup(&code.code, "yet another password").await, 403);
        assert_eq!(hub.post("/api/login", None, old).await.status, 401);
        let old_session = hub.get("/api/pcs/pending", Some(&cookie)).await;
        assert_eq!(old_session.status, 401);
        pc.stop().await;
        let mut again = TestPc::start(hub.target(), pc.key.clone(), FakePc::new("alpha"));
        again.online().await;
        assert_eq!(hub.hub.pcs().await.unwrap()[0].id, pc.id);
    }
}
