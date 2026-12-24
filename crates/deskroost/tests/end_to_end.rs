//! The real program against its own tmux server and an empty home folder.
#![allow(clippy::unwrap_used)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use bytes::Bytes;
use deskroost_proto::*;
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const PASSWORD: &str = "a long test password";
const WAIT: Duration = Duration::from_secs(15);

struct Pc {
    dir: tempfile::TempDir,
    tmux: String,
    port: u16,
    program: Option<Child>,
    /// Only read, and only when a measurement asks for it.
    real_home: Option<PathBuf>,
}

impl Pc {
    fn new(name: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for d in ["run", "config/deskroost"] {
            std::fs::create_dir_all(dir.path().join(d)).unwrap();
        }
        let private = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(dir.path().join("run"), private).unwrap();
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let tmux = format!("deskroost-e2e-{name}-{}", std::process::id());
        std::fs::write(
            dir.path().join("config/deskroost/config.toml"),
            format!(
                "[hub]\norigins = [\"http://127.0.0.1:{port}\"]\ntcp = \"127.0.0.1:{port}\"\n\
                 [agent]\ntmux = \"{tmux}\"\n"
            ),
        )
        .unwrap();
        let pc = Self {
            dir,
            tmux,
            port,
            program: None,
            real_home: None,
        };
        pc.tmux(&[
            "new-session",
            "-d",
            "-s",
            "work",
            "-x",
            "100",
            "-y",
            "30",
            "sh",
        ]);
        pc.tmux(&["new-window", "-t", "work:", "sh"]);
        pc
    }

    fn env(&self, c: &mut Command) {
        let at = |p: &str| self.dir.path().join(p);
        c.env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", self.dir.path())
            .env("XDG_RUNTIME_DIR", at("run"))
            .env("XDG_CONFIG_HOME", at("config"))
            .env("XDG_DATA_HOME", at("data"))
            .env("XDG_STATE_HOME", at("state"))
            .env("PS1", "$ ")
            .env("LANG", "C.UTF-8");
    }

    fn tmux(&self, args: &[&str]) -> String {
        let mut c = Command::new("tmux");
        self.env(&mut c);
        let out = c
            .args(["-L", &self.tmux, "-f", "/dev/null"])
            .args(args)
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn deskroost(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_deskroost"));
        self.env(&mut c);
        c.args(args);
        c
    }

    fn log(&self) -> PathBuf {
        self.dir.path().join("log")
    }

    fn serve(&mut self) {
        let log = std::fs::File::options()
            .create(true)
            .append(true)
            .open(self.log())
            .unwrap();
        let mut serve = self.deskroost(&["serve"]);
        if let Some(home) = &self.real_home {
            serve.env("HOME", home);
        }
        let child = serve.stderr(log).spawn().unwrap();
        self.program = Some(child);
        let start = Instant::now();
        while TcpStream::connect(("127.0.0.1", self.port)).is_err() {
            assert!(start.elapsed() < WAIT, "{}", self.read_log());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn read_log(&self) -> String {
        std::fs::read_to_string(self.log()).unwrap_or_default()
    }

    fn kill(&mut self) {
        let mut child = self.program.take().unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
    }

    /// Status, session cookie.
    fn post(&self, path: &str, body: &str) -> (u16, Option<String>) {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(WAIT)).unwrap();
        let host = format!("127.0.0.1:{}", self.port);
        write!(
            s,
            "POST {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).unwrap();
        let status = answer.split(' ').nth(1).unwrap().parse().unwrap();
        let cookie = answer.lines().find_map(|l| {
            let (name, value) = l.split_once(": ")?;
            name.eq_ignore_ascii_case("set-cookie")
                .then(|| value.split(';').next().unwrap().to_owned())
        });
        (status, cookie)
    }

    async fn connect(&self, cookie: Option<&str>, origin: &str) -> Result<Viewer, u16> {
        let url = format!("ws://127.0.0.1:{}/ws", self.port);
        let mut request = url.into_client_request().unwrap();
        let headers = request.headers_mut();
        headers.insert("origin", origin.parse().unwrap());
        if let Some(cookie) = cookie {
            headers.insert("cookie", cookie.parse().unwrap());
        }
        match tokio_tungstenite::connect_async(request).await {
            Ok((socket, _)) => Ok(Viewer { socket }),
            Err(Error::Http(answer)) => Err(answer.status().as_u16()),
            Err(e) => panic!("{e}\n{}", self.read_log()),
        }
    }

    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    async fn viewer(&self, cookie: &str) -> Viewer {
        self.connect(Some(cookie), &self.origin()).await.unwrap()
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        if self.program.is_some() {
            self.kill();
        }
        self.tmux(&["kill-server"]);
    }
}

struct Viewer {
    socket: WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>,
}

enum Got {
    Json(HubToViewer),
    Frame(Frame),
}

impl Viewer {
    async fn next(&mut self) -> Got {
        loop {
            let message = tokio::time::timeout(WAIT, self.socket.next())
                .await
                .expect("silence")
                .expect("closed")
                .unwrap();
            match message {
                Message::Text(t) => return Got::Json(serde_json::from_str(&t).unwrap()),
                Message::Binary(b) => return Got::Frame(Frame::decode(b).unwrap()),
                _ => {}
            }
        }
    }

    async fn say(&mut self, message: ViewerToHub) {
        let text = serde_json::to_string(&message).unwrap();
        self.socket.send(Message::Text(text.into())).await.unwrap();
    }

    async fn frame(&mut self, stream: u32, body: FrameBody) {
        let raw = Frame { stream, body }.encode();
        self.socket.send(Message::Binary(raw)).await.unwrap();
    }

    async fn online_pc(&mut self) -> PcId {
        loop {
            if let Got::Json(HubToViewer::Pcs { pcs }) = self.next().await
                && let Some(pc) = pcs.into_iter().find(|p| p.online)
            {
                return pc.id;
            }
        }
    }

    async fn ask(&mut self, pc: &PcId, req: AgentReq) -> AgentReply {
        let pc = pc.clone();
        self.say(ViewerToHub::Request { id: 7, pc, req }).await;
        loop {
            if let Got::Json(HubToViewer::Reply { id: 7, result }) = self.next().await {
                return result.unwrap();
            }
        }
    }

    async fn panes(&mut self, pc: &PcId) -> Vec<PaneId> {
        loop {
            let AgentReply::Tmux(tree) = self.ask(pc, AgentReq::Tmux).await else {
                panic!("wrong answer");
            };
            let panes: Vec<_> = tree
                .sessions
                .into_iter()
                .flat_map(|s| s.windows)
                .flat_map(|w| w.panes)
                .map(|p| p.id)
                .collect();
            if panes.len() == 2 {
                return panes;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn open(&mut self, pc: &PcId, stream: u32, pane: &PaneId) {
        let (pc, pane) = (pc.clone(), pane.clone());
        self.say(ViewerToHub::Open { stream, pc, pane }).await;
    }

    /// Everything shown until `text` appears in `stream`: what each stream got.
    async fn until(&mut self, stream: u32, text: &str) -> [String; 2] {
        let mut seen = [String::new(), String::new()];
        while !seen[stream as usize - 1].contains(text) {
            if let Got::Frame(f) = self.next().await {
                let (FrameBody::Output(data) | FrameBody::Snapshot { data, .. }) = f.body else {
                    panic!("{:?}", f.body);
                };
                seen[f.stream as usize - 1].push_str(&String::from_utf8_lossy(&data));
            }
        }
        seen
    }
}

fn typed(text: &str) -> FrameBody {
    FrameBody::Input(Bytes::copy_from_slice(text.as_bytes()))
}

fn set_up(pc: &Pc) -> String {
    let out = pc.deskroost(&["setup-code"]).output().unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    let code = out
        .lines()
        .find_map(|l| l.strip_prefix("One-time code: "))
        .unwrap();
    let body = serde_json::json!({"code": code, "password": PASSWORD}).to_string();
    let (status, cookie) = pc.post("/api/setup", &body);
    assert!(status < 300, "{status}");
    cookie.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_day_in_the_life() {
    let mut pc = Pc::new("day");
    pc.serve();
    let origin = pc.origin();

    // Nobody gets in before the password exists, without a login or from another site.
    assert!(pc.connect(None, &origin).await.is_err());
    let cookie = set_up(&pc);
    assert_eq!(pc.connect(None, &origin).await.err(), Some(401));
    assert_eq!(
        pc.connect(Some(&cookie), "https://evil.example")
            .await
            .err(),
        Some(403)
    );

    // Two windows stream separately and typing reaches the right one.
    let mut v = pc.viewer(&cookie).await;
    let id = v.online_pc().await;
    v.say(ViewerToHub::Watch {
        pc: Some(id.clone()),
    })
    .await;
    let panes = v.panes(&id).await;
    v.open(&id, 1, &panes[0]).await;
    v.open(&id, 2, &panes[1]).await;
    v.frame(1, typed("echo first-$((40+2))\r")).await;
    let one = v.until(1, "first-42").await;
    v.frame(2, typed("echo second-$((50+2))\r")).await;
    let two = v.until(2, "second-52").await;
    assert!(!one[1].contains("first") && !two[0].contains("second"));

    // A paste arrives as text.
    for (data, last) in [("echo pasted", false), ("-$((60+2))\n", true)] {
        let data = Bytes::from_static(data.as_bytes());
        v.frame(1, FrameBody::Paste { data, last }).await;
    }
    // Shells such as bash wait for Enter after a paste, whatever is in it.
    v.frame(1, typed("\r")).await;
    v.until(1, "pasted-62").await;

    // Every kind of question is answered.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as Millis;
    let (from, to) = (now - 60_000, now + 60_000);
    for req in [
        AgentReq::Chats,
        AgentReq::Limits,
        AgentReq::Usage { from, to },
        AgentReq::History { from, to },
        AgentReq::ProcessesAt { at: now },
    ] {
        v.ask(&id, req).await;
    }
    let AgentReply::Sample(sample) = v.ask(&id, AgentReq::Sample).await else {
        panic!("wrong answer");
    };
    assert!(sample.mem_total > 0);
    let AgentReply::Processes(list) = v.ask(&id, AgentReq::Processes).await else {
        panic!("wrong answer");
    };
    assert!(list.iter().any(|p| p.pid == std::process::id()));

    // Readings arrive unasked while watched.
    while !matches!(
        v.next().await,
        Got::Json(HubToViewer::Event {
            event: AgentEvent::Sample(_),
            ..
        })
    ) {}

    // Leaving and coming back shows the same screen.
    drop(v);
    let mut v = pc.viewer(&cookie).await;
    let id = v.online_pc().await;
    v.open(&id, 1, &panes[0]).await;
    v.until(1, "first-42").await;

    // Nothing in tmux ends with DeskRoost, not even when it is killed.
    let list = [
        "list-panes",
        "-a",
        "-F",
        "#{pane_id} #{pane_pid} #{window_width}",
    ];
    let before = pc.tmux(&list);
    pc.kill();
    assert_eq!(pc.tmux(&list), before);
    pc.serve();
    let (status, cookie) = pc.post(
        "/api/login",
        &serde_json::json!({ "password": PASSWORD }).to_string(),
    );
    assert!(status < 300, "{status}");
    let mut v = pc.viewer(&cookie.unwrap()).await;
    let id = v.online_pc().await;
    v.open(&id, 1, &panes[0]).await;
    v.until(1, "first-42").await;
    assert_eq!(pc.tmux(&list), before);

    let log = pc.read_log();
    for secret in [PASSWORD, "first-", "pasted", "ERROR"] {
        assert!(!log.contains(secret), "{log}");
    }
}

async fn log_in(pc: &Pc) -> Viewer {
    let body = serde_json::json!({ "password": PASSWORD }).to_string();
    let (status, cookie) = pc.post("/api/login", &body);
    assert!(status < 300, "{status}");
    pc.viewer(&cookie.unwrap()).await
}

#[tokio::test(flavor = "multi_thread")]
async fn two_hubs_show_the_same_pc() {
    let mut second = Pc::new("second");
    second.serve();
    let mut there = second.viewer(&set_up(&second)).await;
    let own = there.online_pc().await;

    let mut first = Pc::new("first");
    let config = first.dir.path().join("config/deskroost/config.toml");
    let socket = second.dir.path().join("run/deskroost/hub.sock");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text += &format!("more_hubs = [\"{}\"]\n", socket.display());
    std::fs::write(&config, text).unwrap();
    first.serve();

    let start = Instant::now();
    let code = loop {
        assert!(start.elapsed() < WAIT, "{}", first.read_log());
        let out = second.deskroost(&["pcs"]).output().unwrap();
        let out = String::from_utf8(out.stdout).unwrap();
        if let Some((_, code)) = out.split_once("  code ") {
            break code.trim().to_owned();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let out = second.deskroost(&["approve", &code]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let there_id = loop {
        if let Got::Json(HubToViewer::Pcs { pcs }) = there.next().await
            && let Some(pc) = pcs.into_iter().find(|p| p.online && p.id != own)
        {
            break pc.id;
        }
    };
    let mut here = first.viewer(&set_up(&first)).await;
    let here_id = here.online_pc().await;

    // Whoever comes second is told everything too, and leaving at one hub does not stop the other.
    let watch = |pc: &PcId| ViewerToHub::Watch {
        pc: Some(pc.clone()),
    };
    here.say(watch(&here_id)).await;
    let panes = here.panes(&here_id).await;
    there.say(watch(&there_id)).await;
    assert_eq!(there.panes(&there_id).await, panes);
    here.say(ViewerToHub::Watch { pc: None }).await;
    first.tmux(&["new-window", "-t", "work:", "sh"]);
    let told = async {
        loop {
            if let Got::Json(HubToViewer::Event { event, .. }) = there.next().await
                && let AgentEvent::Tmux(tree) = event
                && tree.sessions.iter().map(|s| s.windows.len()).sum::<usize>() == 3
            {
                break;
            }
        }
    };
    tokio::time::timeout(WAIT, told).await.unwrap();

    // The same terminal through both, and one hub may end without the other.
    here.open(&here_id, 1, &panes[0]).await;
    there.open(&there_id, 1, &panes[0]).await;
    here.frame(1, typed("echo both-$((40+2))\r")).await;
    here.until(1, "both-42").await;
    there.until(1, "both-42").await;
    second.kill();
    here.frame(1, typed("echo alone-$((50+2))\r")).await;
    here.until(1, "alone-52").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_hub_outlives_the_removal_of_its_own_pc() {
    let mut pc = Pc::new("revoke");
    pc.serve();
    let mut v = pc.viewer(&set_up(&pc)).await;
    let id = v.online_pc().await;
    let out = pc.deskroost(&["revoke", &id.0]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let start = Instant::now();
    while !pc.read_log().contains("no longer shown") {
        assert!(start.elapsed() < WAIT, "{}", pc.read_log());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    log_in(&pc).await;
    pc.kill();
    pc.serve();
    tokio::time::sleep(Duration::from_secs(1)).await;
    log_in(&pc).await;
}

#[test]
fn a_polite_stop_is_quick_and_leaves_tmux_alone() {
    let mut pc = Pc::new("stop");
    pc.serve();
    let list = ["list-panes", "-a", "-F", "#{pane_pid}"];
    let before = pc.tmux(&list);
    let mut child = pc.program.take().unwrap();
    let start = Instant::now();
    let sent = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status();
    assert!(sent.unwrap().success());
    assert!(child.wait().unwrap().success(), "{}", pc.read_log());
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(pc.tmux(&list), before);
}

/// A copied shell called `claude` stands in for the chat and runs the hook commands itself.
#[tokio::test(flavor = "multi_thread")]
async fn hooks_and_the_status_line_reach_the_viewer() {
    let mut pc = Pc::new("claude");
    let home = pc.dir.path().to_owned();
    std::fs::copy("/bin/bash", home.join("claude")).unwrap();
    std::fs::create_dir(home.join(".claude")).unwrap();
    let chat = "11111111-2222-4333-8444-555555555555";
    let json = |name: &str, value: serde_json::Value| {
        std::fs::write(home.join(name), value.to_string()).unwrap();
    };
    let event = |name: &str| {
        serde_json::json!({
            "session_id": chat, "cwd": home, "hook_event_name": name,
            "transcript_path": home.join(".claude/projects/-x").join(format!("{chat}.jsonl")),
            "tool_name": "Bash", "source": "startup",
        })
    };
    json("start", event("SessionStart"));
    json("prompt", event("UserPromptSubmit"));
    json("ask", event("PermissionRequest"));
    let soon = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600;
    json(
        "status",
        serde_json::json!({
            "session_id": chat, "cwd": home, "model": {"id": "claude-test", "display_name": "Test"},
            "rate_limits": {"five_hour": {"used_percentage": 42.5, "resets_at": soon}},
        }),
    );
    pc.serve();
    let mut v = pc.viewer(&set_up(&pc)).await;
    let id = v.online_pc().await;
    let pane = v.panes(&id).await[1].clone();
    v.open(&id, 1, &pane).await;
    v.frame(
        1,
        typed("cd; unset XDG_RUNTIME_DIR; ./claude --norc --noprofile\r"),
    )
    .await;
    let run = |args: &str| format!("{} {args}\r", env!("CARGO_BIN_EXE_deskroost"));
    for (file, want) in [
        ("start", ChatState::Idle),
        ("prompt", ChatState::Running),
        ("ask", ChatState::Waiting),
    ] {
        v.frame(1, typed(&run(&format!("hook < {file}")))).await;
        let start = Instant::now();
        loop {
            let AgentReply::Chats(chats) = v.ask(&id, AgentReq::Chats).await else {
                panic!("wrong answer");
            };
            if let [c] = &chats[..]
                && c.state == want
            {
                assert_eq!(c.id, Some(ChatId(chat.into())));
                assert_eq!(c.pane, Some(pane.clone()));
                break;
            }
            assert!(
                start.elapsed() < WAIT,
                "{file}: {chats:?}\n{}",
                pc.read_log()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    v.frame(
        1,
        typed(&run("statusline -- cat < status > shown; echo shown-$?")),
    )
    .await;
    v.until(1, "shown-0").await;
    let read = |name: &str| std::fs::read(home.join(name)).unwrap();
    assert_eq!(read("shown"), read("status"));
    let start = Instant::now();
    loop {
        let AgentReply::Limits(limits) = v.ask(&id, AgentReq::Limits).await else {
            panic!("wrong answer");
        };
        if let [l] = &limits[..] {
            let five = l.five_hour.unwrap();
            assert_eq!(
                (five.used_percent, five.resets_at),
                (42.5, soon as i64 * 1000)
            );
            break;
        }
        assert!(start.elapsed() < WAIT, "{limits:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[test]
fn a_second_program_stops_instead_of_talking_to_the_first() {
    let mut pc = Pc::new("second");
    pc.serve();
    let mut second = pc
        .deskroost(&["serve"])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(status) = second.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > WAIT {
            second.kill().unwrap();
            second.wait().unwrap();
            panic!("still running");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(!status.success());
}

/// CPU ticks used so far and resident memory in KiB.
fn cost(pid: u32) -> (u64, u64) {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let f: Vec<&str> = stat
        .rsplit_once(')')
        .unwrap()
        .1
        .split_whitespace()
        .collect();
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let rss = status.lines().find(|l| l.starts_with("VmRSS")).unwrap();
    let ticks = f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap();
    (
        ticks,
        rss.split_whitespace().nth(1).unwrap().parse().unwrap(),
    )
}

async fn echo_times(v: &mut Viewer, what: &str) {
    let mut ms = Vec::new();
    for n in 0..400u32 {
        let key = char::from(b'a' + (n % 26) as u8).to_string();
        let start = Instant::now();
        v.frame(1, typed(&key)).await;
        v.until(1, &key).await;
        ms.push(start.elapsed().as_secs_f64() * 1000.0);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    ms.sort_by(f64::total_cmp);
    println!("{what}: median {:.2} ms, p95 {:.2} ms", ms[200], ms[380]);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement, run in release mode"]
async fn measure() {
    let mut pc = Pc::new("measure");
    pc.real_home = std::env::var_os("MEASURE_HOME").map(PathBuf::from);
    pc.serve();
    let cookie = set_up(&pc);
    let pid = pc.program.as_ref().unwrap().id();
    tokio::time::sleep(Duration::from_secs(5)).await;
    let (before, _) = cost(pid);
    tokio::time::sleep(Duration::from_secs(20)).await;
    let (after, rss) = cost(pid);
    // 100 ticks a second, so ticks over 20 s divided by 20 is a percentage.
    println!(
        "idle: {:.2}% of a core, {rss} KiB",
        (after - before) as f64 / 20.0
    );

    let mut v = pc.viewer(&cookie).await;
    let id = v.online_pc().await;
    let month = AgentReq::Usage {
        from: 0,
        to: Millis::MAX,
    };
    let usage = v.ask(&id, month).await;
    let size = serde_json::to_string(&usage).unwrap().len();
    if let (AgentReply::Usage(rows), AgentReply::Chats(chats)) =
        (usage, v.ask(&id, AgentReq::Chats).await)
    {
        println!(
            "{} chats, all usage: {} rows, {size} bytes",
            chats.len(),
            rows.len()
        );
    }
    let panes = v.panes(&id).await;
    v.open(&id, 1, &panes[0]).await;
    v.frame(1, typed("stty raw -echo; echo ready-$((1+1)); exec cat\r"))
        .await;
    v.until(1, "ready-2").await;
    echo_times(&mut v, "key to echo").await;
    v.open(&id, 2, &panes[1]).await;
    v.frame(2, typed("yes 0123456789012345678901234567890123456789\r"))
        .await;
    echo_times(&mut v, "key to echo beside a flood").await;
    println!("after the flood: {} KiB", cost(pid).1);
}
