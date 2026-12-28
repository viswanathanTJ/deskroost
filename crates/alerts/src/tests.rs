//! Whole flows against fake services on loopback. No real service is contacted.
#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};

use async_trait::async_trait;
use axum::body::{Body, Bytes, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, Uri};
use deskroost_proto::*;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tower::ServiceExt;

use super::*;

const TOKEN: &str = "123456:TOKENsecret_abcdefghijk";
const OTHER_TOKEN: &str = "123456:SECONDsecret_abcdefghijk";
const HOOK: &str = "HOOKsecret_abcdefghijklmnop";
const TOPIC: &str = "TOPICsecret-abcdefgh";
const PASSWORD: &str = "PASS\"secret\\ \n url = \"x";
const SIGNING: &str = "SIGN\"secret";
const URL_PART: &str = "URLsecret";
const SECRETS: [&str; 8] = [
    "PUSHsecret",
    "TOKENsecret",
    "SECONDsecret",
    "HOOKsecret",
    "TOPICsecret",
    "PASS\"secret",
    "SIGN\"secret",
    "URLsecret",
];
/// 12:00 UTC.
const NOON: Millis = 1_766_059_200_000;

// ------------------------------------------------------------ fakes

struct FakePcs(Mutex<Pc>);
#[derive(Clone)]
struct Pc {
    online: bool,
    /// Answers questions at all.
    answers: bool,
    sample: Sample,
    processes: Vec<Process>,
    chats: Vec<Chat>,
    limits: Vec<Limits>,
}
#[async_trait]
impl Pcs for FakePcs {
    fn pcs(&self) -> Vec<PcInfo> {
        vec![PcInfo {
            id: PcId("a".into()),
            name: "lark".into(),
            os: "Linux".into(),
            online: self.0.lock().unwrap().online,
            last_seen: Some(NOON),
        }]
    }
    async fn request(&self, _: &PcId, req: AgentReq) -> Result<AgentReply, ApiError> {
        let pc = self.0.lock().unwrap().clone();
        if !pc.answers {
            return Err(ApiError::Unavailable("busy".into()));
        }
        Ok(match req {
            AgentReq::Sample => AgentReply::Sample(pc.sample),
            AgentReq::Processes => AgentReply::Processes(pc.processes),
            AgentReq::Chats => AgentReply::Chats(pc.chats),
            AgentReq::Limits => AgentReply::Limits(pc.limits),
            _ => return Err(ApiError::Internal),
        })
    }
}
fn process(pid: u32, name: &str, gb: u64) -> Process {
    Process {
        pid,
        ppid: 1,
        start_ticks: 1,
        name: name.into(),
        app: name.into(),
        user: "me".into(),
        cpu_percent: 0.0,
        rss_bytes: gb << 30,
        read_bps: None,
        write_bps: None,
    }
}
fn chat(state: ChatState, since: Option<Millis>) -> Chat {
    Chat {
        name: None,
        id: None,
        profile: ProfileId("work".into()),
        pid: 7,
        pane: None,
        cwd: "/srv/private-folder".into(),
        state,
        background: false,
        running: 0,
        state_since: since,
        prompted_at: None,
        model: None,
        rss_bytes: 0,
        detached: false,
        was: None,
        sleep: None,
    }
}
fn drive(mount: &str, device: &str, percent: u64) -> DriveSample {
    DriveSample {
        mount: mount.into(),
        device: device.into(),
        fs: "ext4".into(),
        total: 100 << 30,
        available: (100 - percent) << 30,
        read_bps: None,
        write_bps: None,
    }
}

struct Fake {
    base: String,
    seen: Arc<Mutex<Vec<Seen>>>,
    /// Status and body for everything, or `None` for the usual answers.
    says: Arc<Mutex<Option<(u16, Value)>>>,
    hangs: Arc<Mutex<bool>>,
    updates: Arc<Mutex<Vec<Value>>>,
}
#[derive(Clone, Debug)]
struct Seen {
    path: String,
    headers: HeaderMap,
    text: String,
    body: Value,
}
impl Fake {
    async fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fake = Self {
            base: format!("http://{}", listener.local_addr().unwrap()),
            seen: Arc::default(),
            says: Arc::default(),
            hangs: Arc::default(),
            updates: Arc::default(),
        };
        let (seen, says, hangs, updates) = (
            fake.seen.clone(),
            fake.says.clone(),
            fake.hangs.clone(),
            fake.updates.clone(),
        );
        let app =
            axum::Router::new().fallback(async move |uri: Uri, headers: HeaderMap, body: Bytes| {
                let path = uri.path().to_owned();
                let text = String::from_utf8_lossy(&body).into_owned();
                let body: Value = serde_json::from_str(&text).unwrap_or_default();
                seen.lock().unwrap().push(Seen {
                    path: path.clone(),
                    headers,
                    text,
                    body: body.clone(),
                });
                if *hangs.lock().unwrap() {
                    std::future::pending::<()>().await;
                }
                let (status, answer) = if let Some(says) = says.lock().unwrap().clone() {
                    says
                } else if path.contains("/bot")
                    && !path.contains(TOKEN)
                    && !path.contains(OTHER_TOKEN)
                {
                    (
                        401,
                        json!({"ok": false, "description": format!("bad {path}")}),
                    )
                } else if path.ends_with("/getMe") {
                    (
                        200,
                        json!({"ok": true, "result": {"id": 123456, "username": "my_bot"}}),
                    )
                } else if path.ends_with("/getUpdates") {
                    let from = body["offset"].as_i64().unwrap();
                    let all = updates.lock().unwrap().clone();
                    let new: Vec<_> = all
                        .into_iter()
                        .filter(|u| u["update_id"].as_i64().unwrap() >= from)
                        .collect();
                    (200, json!({"ok": true, "result": new}))
                } else {
                    (
                        200,
                        json!({"ok": true, "result": {}, "name": "Alerts", "id": "1"}),
                    )
                };
                (StatusCode::from_u16(status).unwrap(), axum::Json(answer))
            });
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        fake
    }
    fn take(&self) -> Vec<Seen> {
        std::mem::take(&mut *self.seen.lock().unwrap())
    }
    fn say(&self, status: u16, body: Value) {
        *self.says.lock().unwrap() = Some((status, body));
    }
    fn as_usual(&self) {
        *self.says.lock().unwrap() = None;
    }
}
fn update(id: i64, from: i64, chat: i64, text: &str, at: Millis) -> Value {
    let kind = if chat > 0 { "private" } else { "group" };
    json!({"update_id": id, "message": {
        "date": at / 1000, "text": text, "from": {"id": from},
        "chat": {"id": chat, "type": kind, "first_name": "Sample", "last_name": "User"}}})
}

struct Rig {
    alerts: Arc<Alerts>,
    pcs: Arc<FakePcs>,
    now: Arc<AtomicI64>,
    round: u64,
    fake: Fake,
    dir: tempfile::TempDir,
}
impl Rig {
    async fn new() -> Self {
        listen_to_logs();
        let pcs = Arc::new(FakePcs(Mutex::new(Pc {
            online: true,
            answers: true,
            sample: Sample {
                mem_total: 16 << 30,
                mem_available: 8 << 30,
                ..Sample::default()
            },
            processes: vec![],
            chats: vec![],
            limits: vec![],
        })));
        let fake = Fake::new().await;
        let now = Arc::new(AtomicI64::new(NOON));
        let dir = tempfile::tempdir().unwrap();
        let alerts = open(dir.path(), pcs.clone(), &now, &fake.base).await;
        Self {
            alerts,
            pcs,
            now,
            round: 0,
            fake,
            dir,
        }
    }
    async fn restart(&mut self) {
        self.alerts = open(
            self.dir.path(),
            self.pcs.clone(),
            &self.now,
            &self.fake.base,
        )
        .await;
        self.round = 0;
    }
    fn pc(&self, change: impl FnOnce(&mut Pc)) {
        change(&mut self.pcs.0.lock().unwrap());
    }
    fn ram(&self, percent: u64) {
        self.pc(|p| p.sample.mem_available = ((100 - percent) * p.sample.mem_total) / 100);
    }
    /// Rounds every 15 seconds, each followed by sending what is due.
    async fn minutes(&mut self, minutes: i64) {
        for _ in 0..minutes * 4 {
            self.now.fetch_add(15_000, Ordering::SeqCst);
            self.alerts.look(self.round).await.unwrap();
            self.round += 1;
            self.send().await;
        }
    }
    async fn send(&self) {
        for kind in Kind::SENT {
            for _ in 0..50 {
                match self.alerts.deliver_one(kind).await.unwrap() {
                    Next::Nothing => break,
                    Next::NotBefore(at) if at > self.now.load(Ordering::SeqCst) => break,
                    _ => {}
                }
            }
        }
        for _ in 0..50 {
            if self.alerts.push_one().await.unwrap() != Next::Sent {
                break;
            }
        }
    }
    async fn ask(&self, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let method = if body.is_some() {
            Method::POST
        } else {
            Method::GET
        };
        let request = Request::builder()
            .method(method)
            .uri(format!("/api/alerts{path}"))
            .header("content-type", "application/json")
            .header("origin", "https://hub.example")
            .body(body.map_or(Body::empty(), |b| Body::from(b.to_string())))
            .unwrap();
        let r = self.alerts.routes().oneshot(request).await.unwrap();
        let status = r.status();
        let bytes = to_bytes(r.into_body(), 1 << 20).await.unwrap();
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        for secret in SECRETS {
            let escaped = serde_json::to_string(secret).unwrap();
            assert!(
                !text.contains(escaped.trim_matches('"')),
                "{path} shows a secret"
            );
        }
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }
    async fn ok(&self, path: &str, body: Value) -> Value {
        let (status, answer) = self.ask(path, Some(body)).await;
        assert_eq!(status, 200, "{path}: {answer}");
        answer
    }
    async fn refused(&self, path: &str, body: Value) -> String {
        let (status, answer) = self.ask(path, Some(body)).await;
        assert_eq!(status, 400, "{path}: {answer}");
        answer["message"].as_str().unwrap().into()
    }
    async fn get(&self, path: &str) -> Value {
        self.ask(path, None).await.1
    }
    async fn connect(&self, form: Value) {
        let kind = json!({"kind": form["kind"]});
        self.ok("/setup", form).await;
        self.ok("/setup/test", kind.clone()).await;
        self.ok("/setup/save", kind).await;
        self.fake.take();
    }
    async fn discord(&self) {
        let url = format!("{}/api/webhooks/42/{HOOK}", self.fake.base);
        self.connect(json!({"kind": "discord", "url": url})).await;
    }
    async fn telegram(&self) {
        self.ok("/setup", json!({"kind": "telegram", "token": TOKEN}))
            .await;
        self.ok("/setup/confirm", json!({"id": 77, "name": "Sample User"}))
            .await;
        self.ok("/setup/save", json!({"kind": "telegram"})).await;
        self.fake.take();
    }
    /// Titles that reached Discord since the last look.
    fn titles(&self) -> Vec<String> {
        self.fake
            .take()
            .iter()
            .map(|s| {
                s.body["embeds"][0]["title"]
                    .as_str()
                    .unwrap_or("?")
                    .replace('\\', "")
            })
            .collect()
    }
}
async fn open(dir: &Path, pcs: Arc<FakePcs>, now: &Arc<AtomicI64>, base: &str) -> Arc<Alerts> {
    open_after(dir, pcs, now, base, None).await
}
async fn open_after(
    dir: &Path,
    pcs: Arc<FakePcs>,
    now: &Arc<AtomicI64>,
    base: &str,
    after: Option<String>,
) -> Arc<Alerts> {
    let mut services = Services::test(base).unwrap();
    services.max_time = 2;
    let cfg = AlertsConfig {
        db_path: dir.join("alerts.sqlite"),
        after,
    };
    Alerts::open(cfg, pcs, Clock::fake(now.clone()), services)
        .await
        .unwrap()
}

/// Everything any test logs, at the most talkative level.
static LOG: Mutex<Vec<u8>> = Mutex::new(Vec::new());
struct ToLog;
impl Write for ToLog {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        LOG.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn listen_to_logs() {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(|| ToLog)
        .try_init();
}

// ------------------------------------------------------------ rules to messages

#[tokio::test]
async fn an_alert_repeats_ends_and_survives_a_restart() {
    let mut rig = Rig::new().await;
    rig.discord().await;
    rig.pc(|p| p.processes = vec![process(1, "node", 2), process(2, "python", 5)]);
    rig.ram(95);
    rig.minutes(4).await;
    assert!(rig.titles().is_empty());
    rig.minutes(2).await;
    let sent = rig.fake.take();
    assert_eq!(sent.len(), 1);
    let embed = &sent[0].body["embeds"][0];
    assert_eq!(embed["title"], "DeskRoost · lark\\: RAM is nearly full");
    assert_eq!(
        embed["description"],
        "RAM at 95% for 5 min \\(15.2 GB of 16.0 GB\\)\nMost memory\\:\n1. python\\: 5.0 GB\n2. node\\: 2.0 GB"
    );
    rig.restart().await;
    rig.minutes(20).await;
    assert!(rig.titles().is_empty(), "a restart repeats nothing");
    // The PC answers nothing: neither a repeat nor "back to normal".
    rig.pc(|p| p.answers = false);
    rig.minutes(30).await;
    assert!(rig.titles().is_empty());
    assert_eq!(rig.get("").await["active"], 1);
    rig.pc(|p| p.answers = true);
    rig.minutes(6).await;
    assert_eq!(
        rig.titles(),
        ["DeskRoost · lark: RAM is nearly full"],
        "reminder"
    );
    rig.ram(50);
    rig.minutes(2).await;
    assert_eq!(rig.titles(), ["DeskRoost · lark: back to normal"]);
    let history = rig.get("/history").await;
    assert_eq!(history.as_array().unwrap().len(), 1);
    assert_eq!(history[0]["state"], "ended");
    assert_eq!(history[0]["reminders"], 1);
    assert_eq!(history[0]["sent"][0]["state"], "sent");
}

#[tokio::test]
async fn quiet_hours_hold_and_sum_up_but_let_the_urgent_through() {
    let mut rig = Rig::new().await;
    rig.discord().await;
    // 12:30 to 14:00.
    rig.ok("/quiet", json!({"on": true, "from": 750, "to": 840}))
        .await;
    rig.minutes(31).await;
    rig.ram(95);
    rig.pc(|p| p.sample.drives = vec![drive("/home/me/secret-place", "sdb1", 92)]);
    rig.minutes(10).await;
    assert!(rig.titles().is_empty());
    rig.pc(|p| p.sample.drives[0].available = 3 << 30);
    rig.minutes(1).await;
    assert_eq!(rig.titles(), ["DeskRoost · lark: a drive is almost full"]);
    rig.ram(20);
    rig.pc(|p| p.online = false);
    rig.minutes(3).await;
    assert_eq!(rig.titles(), ["DeskRoost · lark: PC is offline"]);
    rig.pc(|p| p.online = true);
    rig.minutes(3).await;
    assert!(rig.titles().is_empty());
    rig.restart().await;
    rig.minutes(75).await;
    let sent = rig.fake.take();
    assert_eq!(sent.len(), 1, "one summary");
    let text = sent[0].text.replace("\\\\", "");
    for part in [
        "3 alerts in quiet hours",
        "12:36 lark: RAM is nearly full, over at 12:4",
        "12:3",
        "lark: a drive is nearly full",
        "lark: back to normal",
        "12:30 to 14:00",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains("secret-place"), "a mount is a path");
}

#[tokio::test]
async fn chats_and_limits() {
    let mut rig = Rig::new().await;
    rig.discord().await;
    rig.pc(|p| p.chats = vec![chat(ChatState::Waiting, Some(NOON))]);
    rig.minutes(2).await;
    let sent = rig.fake.take();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].text.contains("a Claude chat needs your input"));
    assert!(!sent[0].text.contains("private-folder"));
    // Without a known state the rule cannot work, and says so. It is no answer either.
    rig.pc(|p| p.chats = vec![chat(ChatState::Unknown, None)]);
    rig.minutes(2).await;
    assert!(rig.titles().is_empty());
    let why = rig.get("").await["cannot"]["a"]["waiting"].to_string();
    assert!(why.contains("Cannot work now"), "{why}");
    rig.pc(|p| p.chats = vec![chat(ChatState::Running, None)]);
    rig.minutes(1).await;
    assert!(rig.titles().is_empty(), "an answer needs no message");

    let now = rig.now.load(Ordering::SeqCst);
    let limits = move |used, reset| {
        vec![Limits {
            profile: ProfileId("work".into()),
            five_hour: Some(LimitWindow {
                used_percent: used,
                resets_at: reset,
            }),
            // Half of the week is over, so 60% runs out 28 h before the reset.
            seven_day: Some(LimitWindow {
                used_percent: 60.0,
                resets_at: now + 84 * HOUR,
            }),
            updated_at: reset,
        }]
    };
    rig.pc(|p| p.limits = limits(100.0, now + 40 * MINUTE));
    rig.minutes(39).await;
    assert_eq!(
        rig.titles(),
        [
            "DeskRoost · Claude account work: 5-hour limit nearly used",
            "DeskRoost · Claude account work: limit runs out early"
        ]
    );
    rig.pc(|p| p.limits = limits(0.0, now + 340 * MINUTE));
    rig.minutes(60).await;
    assert_eq!(
        rig.titles(),
        ["DeskRoost · Claude account work: limit was reset"]
    );
}

#[tokio::test]
async fn only_one_of_two_hubs_sends() {
    let mut rig = Rig::new().await;
    rig.discord().await;
    let other = Fake::new().await;
    rig.alerts = open_after(
        rig.dir.path(),
        rig.pcs.clone(),
        &rig.now,
        &rig.fake.base,
        Some(other.base.clone()),
    )
    .await;
    let notice = |title: &str| Notice {
        title: title.into(),
        ..Notice::default()
    };
    let later = |s: i64| rig.now.fetch_add(s * 1000, Ordering::SeqCst);

    rig.alerts.look_once().await.unwrap();
    rig.alerts
        .notify(notice("told by the other"))
        .await
        .unwrap();
    rig.send().await;
    assert!(rig.titles().is_empty());
    let sent = rig.get("/history").await[0]["sent"][0]["state"].clone();
    assert_eq!(sent, "other");

    // It goes away. A short trouble changes nothing, then its last messages come from here.
    later(15);
    rig.alerts.look_once().await.unwrap();
    other.say(502, json!({}));
    later(15);
    rig.alerts.notify(notice("maybe lost")).await.unwrap();
    rig.alerts.look_once().await.unwrap();
    rig.send().await;
    assert!(rig.titles().is_empty());
    later(45);
    rig.alerts.look_once().await.unwrap();
    rig.send().await;
    assert_eq!(rig.titles(), ["DeskRoost · maybe lost"]);
    rig.alerts.notify(notice("from here")).await.unwrap();
    rig.send().await;
    assert_eq!(rig.titles(), ["DeskRoost · from here"]);
    assert_eq!(rig.get("").await["other"]["sends"], false);

    other.as_usual();
    rig.alerts.look_once().await.unwrap();
    rig.alerts.notify(notice("back again")).await.unwrap();
    rig.send().await;
    assert!(rig.titles().is_empty());
    assert_eq!(rig.get("").await["other"]["sends"], true);
}

#[tokio::test]
async fn a_finished_chat_is_told_once() {
    let mut rig = Rig::new().await;
    rig.discord().await;
    let at = |state, minute: i64| {
        let mut c = chat(state, Some(NOON + minute * MINUTE));
        c.name = Some("secret-plan".into());
        vec![c]
    };
    // Idle from the start: nothing was finished.
    rig.pc(|p| p.chats = at(ChatState::Idle, 0));
    rig.minutes(1).await;
    rig.pc(|p| p.chats = at(ChatState::Running, 1));
    rig.minutes(4).await;
    // A question in between belongs to the task.
    rig.pc(|p| p.chats = at(ChatState::Waiting, 5));
    rig.minutes(0).await;
    rig.pc(|p| p.chats = at(ChatState::Running, 6));
    rig.minutes(2).await;
    assert!(rig.titles().is_empty());
    rig.pc(|p| p.chats = at(ChatState::Idle, 7));
    rig.minutes(3).await;
    let sent = rig.fake.take();
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].text.contains("a Claude chat is finished"),
        "{}",
        sent[0].text
    );
    assert!(
        sent[0].text.contains("worked for 6 min"),
        "{}",
        sent[0].text
    );
    assert!(!sent[0].text.contains("secret-plan"), "{}", sent[0].text);
    let event = rig.get("/history").await[0].clone();
    assert_eq!(event["title"], "lark: secret-plan is finished");
    assert_eq!(event["state"], "info");
    // Too short to be worth a message, and a chat that was closed while it worked.
    rig.pc(|p| p.chats = at(ChatState::Running, 10));
    rig.minutes(1).await;
    rig.pc(|p| p.chats = at(ChatState::Idle, 11));
    rig.minutes(1).await;
    rig.pc(|p| p.chats = at(ChatState::Running, 12));
    rig.minutes(5).await;
    rig.pc(|p| p.chats = vec![]);
    rig.minutes(2).await;
    assert!(rig.titles().is_empty());
}

#[tokio::test]
async fn older_settings_learn_the_new_rule_once() {
    let mut rig = Rig::new().await;
    rig.discord().await;
    let old = |rig: &Rig, lasts: u32, keep_new: bool| {
        let mut live = rig.alerts.live.lock().unwrap();
        let mut s = live.settings.clone();
        if !keep_new {
            s.all.remove(&crate::model::RuleId::Done);
        }
        let w = s.all.get_mut(&crate::model::RuleId::Waiting).unwrap();
        (w.lasts, w.repeat, w.back) = (lasts, 15, true);
        live.store.put("settings", &s).unwrap();
        live.settings = s;
    };
    old(&rig, 10, false);
    rig.restart().await;
    let rules = rig.get("").await["rules"].clone();
    assert_eq!(rules["done"]["channels"], json!(["discord"]));
    assert_eq!(rules["waiting"]["lasts"], 1);
    // Chosen by the user since then.
    old(&rig, 10, true);
    rig.restart().await;
    assert_eq!(rig.get("").await["rules"]["waiting"]["lasts"], 10);
    old(&rig, 7, false);
    rig.restart().await;
    assert_eq!(rig.get("").await["rules"]["waiting"]["lasts"], 7);
}

/// The browser of the example in RFC 8291.
const BROWSER: &str =
    "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
const BROWSER_AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";

#[tokio::test]
async fn a_phone_gets_messages_while_the_app_is_closed() {
    let mut rig = Rig::new().await;
    rig.ok("/setup", json!({"kind": "browser"})).await;
    rig.ok("/setup/save", json!({"kind": "browser"})).await;
    let on = |path: &str| json!({"endpoint": format!("{}/{path}", rig.fake.base), "key": BROWSER, "auth": BROWSER_AUTH, "name": "Chrome on Android"});
    let phone = rig.ok("/push", on("PUSHsecret-phone")).await["id"].clone();
    let laptop = rig.ok("/push", on("PUSHsecret-laptop")).await["id"].clone();
    let mut bad = on("x");
    bad["key"] = json!("AAAA");
    assert!(rig.refused("/push", bad).await.contains("no usable key"));
    let mut plain = on("x");
    plain["endpoint"] = json!("http://push.example/x");
    assert!(rig.refused("/push", plain).await.contains("https://"));
    let view = rig.get("").await;
    assert_eq!(view["devices"].as_array().unwrap().len(), 2);
    assert_eq!(view["devices"][0]["name"], "Chrome on Android");
    assert!(!view.to_string().contains("PUSHsecret"));

    rig.pc(|p| p.chats = vec![chat(ChatState::Waiting, Some(NOON))]);
    rig.minutes(2).await;
    let sent = rig.fake.take();
    let mut paths: Vec<_> = sent.iter().map(|s| s.path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["/PUSHsecret-laptop", "/PUSHsecret-phone"]);
    let h = &sent[0].headers;
    assert_eq!(h["content-encoding"], "aes128gcm");
    assert_eq!(h["urgency"], "high");
    let key = view["push_key"].as_str().unwrap();
    let signed = h["authorization"].to_str().unwrap();
    assert!(signed.starts_with("vapid t=") && signed.ends_with(&format!("k={key}")));
    assert!(!sent[0].text.contains("Claude"), "readable on the way");
    assert_eq!(rig.get("/history").await[0]["sent"][0]["state"], "sent");

    // A trouble of the service is tried again, and a message is not lost by a restart.
    rig.fake.say(500, json!({}));
    rig.pc(|p| p.chats.clear());
    rig.ram(95);
    rig.minutes(6).await;
    assert!(!rig.fake.take().is_empty());
    rig.restart().await;
    assert_eq!(
        rig.get("").await["push_key"],
        key,
        "browsers are tied to it"
    );
    rig.fake.as_usual();
    rig.minutes(12).await;
    assert_eq!(rig.fake.take().len(), 2);
    rig.ok("/push/off", json!({"id": laptop})).await;
    rig.ok("/push/test", json!({"id": phone})).await;
    assert_eq!(rig.fake.take()[0].path, "/PUSHsecret-phone");
    // The browser took its permission back.
    rig.fake.say(410, json!({}));
    let why = rig.refused("/push/test", json!({"id": phone})).await;
    assert!(why.contains("off and on"), "{why}");
    rig.minutes(20).await;
    assert_eq!(rig.get("").await["devices"], json!([]));
}

#[test]
fn a_browser_can_read_what_is_encrypted_for_it() {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let read = |t: &str| b64.decode(t).unwrap();
    let text = "lark: deskroost needs your input ✓";
    let make =
        || crate::push::encrypt(text.as_bytes(), &read(BROWSER), &read(BROWSER_AUTH)).unwrap();
    let (one, two) = (make(), make());
    assert_ne!(one, two, "each message has its own key");
    assert_eq!(one.len(), 16 + 4 + 1 + 65 + text.len() + 1 + 16);
    // `web/src/push.test.ts` opens it with other code.
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("push.sample");
    if std::env::var_os("UPDATE_SAMPLES").is_some() {
        std::fs::write(&file, b64.encode(&one)).unwrap();
    }
    assert_eq!(
        read(&std::fs::read_to_string(file).unwrap()).len(),
        one.len()
    );
}

#[tokio::test]
async fn an_old_reading_is_judged_at_its_own_time() {
    let mut rig = Rig::new().await;
    rig.discord().await;
    let now = rig.now.load(Ordering::SeqCst);
    // 40% after half of the week would last. Reached a day earlier, it does not.
    let limits = |updated_at| {
        vec![Limits {
            profile: ProfileId("work".into()),
            five_hour: None,
            seven_day: Some(LimitWindow {
                used_percent: 40.0,
                resets_at: now + 84 * HOUR,
            }),
            updated_at,
        }]
    };
    rig.pc(|p| p.limits = limits(now - 24 * HOUR));
    rig.minutes(39).await;
    assert_eq!(
        rig.titles(),
        ["DeskRoost · Claude account work: limit runs out early"]
    );
}

#[test]
fn the_forecast_is_the_one_on_the_usage_screen() {
    let hours = |h: f64| (h * HOUR as f64) as Millis;
    let early = watch::runs_out_early;
    // chart.ts: 60% after half of the week lasts 56 of the 84 hours left.
    assert_eq!(
        early(60.0, hours(84.0), 168.0, 0).map(f64::round),
        Some(28.0)
    );
    assert_eq!(early(40.0, hours(84.0), 168.0, 0), None);
    assert_eq!(
        early(90.0, hours(165.0), 168.0, 0),
        None,
        "too early to tell"
    );
}

#[tokio::test]
async fn a_rule_can_differ_on_one_pc() {
    let rig = Rig::new().await;
    let mut rule = rig.get("").await["rules"]["ram"].clone();
    rule["above"] = json!(70);
    let v = rig
        .ok("/rule", json!({"pc": "a", "rule": "ram", "value": rule}))
        .await;
    assert_eq!(v["own"]["a"]["ram"]["above"], 70.0);
    assert_eq!(v["rules"]["ram"]["above"], 90.0);
    rule["above"] = json!(75);
    let v = rig
        .ok("/rule", json!({"pc": null, "rule": "ram", "value": rule}))
        .await;
    assert_eq!(v["own"]["a"], json!({}));
    assert_eq!(v["rules"]["ram"]["above"], 75.0);
    rule["above"] = json!(5);
    let why = rig
        .refused("/rule", json!({"pc": null, "rule": "ram", "value": rule}))
        .await;
    assert_eq!(why, "Choose a number from 50 to 99.");
    let v = rig
        .ok("/suggested", json!({"pc": null, "rule": "ram"}))
        .await;
    assert_eq!(v["rules"]["ram"]["above"], 90.0);
}

// ------------------------------------------------------------ channels

#[tokio::test]
async fn telegram_setup_and_bot() {
    let mut rig = Rig::new().await;
    let set = |token: &str| json!({"kind": "telegram", "token": token});
    let why = rig
        .refused("/setup", set("123456:WRONG_token_abcdefgh"))
        .await;
    assert!(why.contains("does not accept this token"), "{why}");
    let why = rig
        .refused("/setup", set("123456:a\"b\nurl = \"http://x\""))
        .await;
    assert!(why.contains("not a bot token"), "{why}");
    let checked = rig.ok("/setup", set(TOKEN)).await;
    assert_eq!(checked, json!({"about": "@my_bot", "chat": null}));
    assert_eq!(
        rig.ok("/setup/find", json!({})).await,
        json!({"chat": null})
    );
    let why = rig
        .refused("/setup/save", json!({"kind": "telegram"}))
        .await;
    assert!(why.contains("Press Start"), "{why}");
    *rig.fake.updates.lock().unwrap() = vec![
        update(5, 9, -100, "/start", NOON),
        update(6, 77, 77, "/start", NOON),
    ];
    let found = rig.ok("/setup/find", json!({})).await;
    assert_eq!(found, json!({"chat": {"id": 77, "name": "Sample User"}}));
    assert_eq!(
        rig.ok("/setup/find", json!({})).await,
        json!({"chat": null}),
        "look again"
    );
    rig.ok("/setup/confirm", found["chat"].clone()).await;
    rig.fake.take();
    rig.ok("/setup/test", json!({"kind": "telegram"})).await;
    let test = rig.fake.take().remove(0);
    assert_eq!(test.body["chat_id"], 77);
    assert_eq!(
        test.body["entities"][0]["length"],
        "DeskRoost · test".encode_utf16().count()
    );
    assert!(test.body.get("parse_mode").is_none());
    let v = rig.ok("/setup/save", json!({"kind": "telegram"})).await;
    assert_eq!(v["channels"][0]["about"], "@my_bot writes to Sample User");
    assert!(
        v["rules"]["ram"]["channels"]
            .to_string()
            .contains("telegram")
    );

    // Alerts carry a button, because DeskRoost was opened with https.
    rig.pc(|p| p.processes = vec![process(1, "a_b*@x <i>\n\u{202e}", 9)]);
    rig.minutes(11).await;
    let sent = rig.fake.take();
    let body = &sent
        .iter()
        .find(|s| s.path.ends_with("sendMessage"))
        .unwrap()
        .body;
    assert!(
        body["text"]
            .as_str()
            .unwrap()
            .contains("\na_b*@x <i> uses 9.0 GB, above 8 GB for 10 min\n")
    );
    assert_eq!(
        body["reply_markup"]["inline_keyboard"][0][0]["url"],
        "https://hub.example"
    );

    // The same bot with a new token keeps its chat.
    let checked = rig.ok("/setup", set(OTHER_TOKEN)).await;
    assert_eq!(checked["chat"]["id"], 77);
    rig.ok("/setup/save", json!({"kind": "telegram"})).await;

    let now = rig.now.load(Ordering::SeqCst);
    rig.fake.take();
    *rig.fake.updates.lock().unwrap() = vec![
        update(20, 88, 88, "/status", now),
        update(21, 88, -5, "/status", now),
        update(22, 77, 77, "/top", now - HOUR),
        update(23, 77, 77, "/top", now),
    ];
    let bot = tokio::spawn(rig.alerts.clone().answer());
    let said = async {
        loop {
            let seen = rig.fake.seen.lock().unwrap().clone();
            if seen.iter().any(|s| s.body["offset"] == 24) {
                break seen;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let seen = tokio::time::timeout(Duration::from_secs(10), said)
        .await
        .unwrap();
    bot.abort();
    let said: Vec<_> = seen
        .iter()
        .filter(|s| s.path.ends_with("sendMessage"))
        .collect();
    assert_eq!(said.len(), 1, "only the owner, and nothing old");
    assert_eq!(said[0].body["chat_id"], 77);
    assert_eq!(said[0].body["text"], "lark\n1. a_b*@x <i>: 9.0 GB");
    rig.ok("/privacy", json!({"hide_names": true})).await;
    let hidden = rig.alerts.reply("/top".into()).await.unwrap();
    assert_eq!(hidden, "lark\n1. process 1: 9.0 GB");
    for command in ["/status", "/disk", "/usage", "hello"] {
        assert!(!rig.alerts.reply(command.into()).await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn discord_cannot_be_made_to_ping_or_format() {
    let mut rig = Rig::new().await;
    rig.discord().await;
    rig.pc(|p| p.processes = vec![process(1, "@everyone [x](y) **b**", 9)]);
    rig.minutes(11).await;
    let sent = rig.fake.take();
    assert_eq!(sent[0].path, format!("/api/webhooks/42/{HOOK}"));
    assert_eq!(sent[0].body["allowed_mentions"], json!({"parse": []}));
    let text = sent[0].body["embeds"][0]["description"].as_str().unwrap();
    assert!(
        text.starts_with(r"\@everyone \[x\]\(y\) \*\*b\*\* uses 9.0 GB"),
        "{text}"
    );
    // Hidden outside, shown in DeskRoost itself.
    rig.ok("/privacy", json!({"hide_names": true})).await;
    rig.pc(|p| p.processes = vec![process(2, "other", 9)]);
    rig.minutes(12).await;
    let sent = rig.fake.take();
    assert!(sent.iter().all(|s| !s.text.contains("other")), "{sent:?}");
    assert!(sent.iter().any(|s| s.text.contains("process 1 uses")));
    assert!(rig.get("/history").await.to_string().contains("other uses"));
}

#[tokio::test]
async fn ntfy_and_a_signed_webhook() {
    let mut rig = Rig::new().await;
    let base = rig.fake.base.clone();
    let short = json!({"kind": "ntfy", "server": base, "topic": "short"});
    assert!(rig.refused("/setup", short).await.contains("12 to 64"));
    rig.connect(json!({"kind": "ntfy", "server": base, "topic": TOPIC}))
        .await;
    let url = format!("{base}/in?key={URL_PART}");
    rig.connect(json!({"kind": "webhook", "url": url, "signing": SIGNING}))
        .await;
    rig.ram(95);
    rig.minutes(6).await;
    let sent = rig.fake.take();
    let ntfy = sent.iter().find(|s| s.path == "/").unwrap();
    assert_eq!(ntfy.body["topic"], TOPIC);
    assert_eq!(ntfy.body["title"], "DeskRoost · lark: RAM is nearly full");
    let hook = sent.iter().find(|s| s.path == "/in").unwrap();
    assert_eq!(hook.body["state"], "active");
    assert_eq!(hook.body["rule"], "ram");
    assert_eq!(hook.body["time"], "2025-12-18T12:05:15Z");
    let signature = hook.headers["x-deskroost-signature"].to_str().unwrap();
    let sum = services::hmac(SIGNING.as_bytes(), hook.text.as_bytes());
    assert_eq!(signature, format!("sha256={sum}"));
}

/// Speaks just enough SMTP. Returns the login and the mail.
async fn smtp(listener: TcpListener, accept: bool) -> (String, String) {
    use base64::Engine as _;
    let (stream, _) = listener.accept().await.unwrap();
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    write.write_all(b"220 fake\r\n").await.unwrap();
    let (mut login, mut mail) = (String::new(), String::new());
    while let Ok(Some(line)) = lines.next_line().await {
        let answer: &[u8] = if line.starts_with("EHLO") {
            b"250-fake\r\n250 AUTH PLAIN\r\n"
        } else if let Some(rest) = line.strip_prefix("AUTH PLAIN") {
            let mut code = rest.trim().to_owned();
            if code.is_empty() {
                write.write_all(b"334 \r\n").await.unwrap();
                code = lines.next_line().await.unwrap().unwrap();
            }
            let raw = base64::engine::general_purpose::STANDARD
                .decode(code)
                .unwrap();
            login = String::from_utf8(raw).unwrap();
            if accept {
                b"235 ok\r\n"
            } else {
                b"535 wrong\r\n"
            }
        } else if line == "DATA" {
            write.write_all(b"354 go\r\n").await.unwrap();
            while let Ok(Some(line)) = lines.next_line().await {
                if line == "." {
                    break;
                }
                mail.push_str(&line);
                mail.push('\n');
            }
            b"250 ok\r\n"
        } else if line == "QUIT" {
            let _ = write.write_all(b"221 bye\r\n").await;
            break;
        } else {
            mail.push_str(&line);
            mail.push('\n');
            b"250 ok\r\n"
        };
        write.write_all(answer).await.unwrap();
    }
    (login, mail)
}

#[tokio::test]
async fn email_with_an_awkward_password() {
    use base64::Engine as _;
    let rig = Rig::new().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let form = |password: &str| {
        json!({"kind": "email", "server": "127.0.0.1", "port": port,
        "user": "alerts@mail.example", "password": password, "to": "me@mail.example"})
    };
    rig.ok("/setup", form(PASSWORD)).await;
    let server = tokio::spawn(smtp(listener, true));
    rig.ok("/setup/test", json!({"kind": "email"})).await;
    let (login, mail) = server.await.unwrap();
    assert_eq!(login, format!("\0alerts@mail.example\0{PASSWORD}"));
    for part in [
        "MAIL FROM:<alerts@mail.example>",
        "RCPT TO:<me@mail.example>",
        "Subject: =?UTF-8?B?",
        "Content-Type: text/plain;charset=utf-8",
    ] {
        assert!(mail.contains(part), "{part}: {mail}");
    }
    let body = base64::engine::general_purpose::STANDARD.encode("This channel works.");
    assert!(mail.contains(&body[..20]), "{mail}");
    let v = rig.ok("/setup/save", json!({"kind": "email"})).await;
    assert_eq!(v["channels"][3]["about"], "To me@mail.example");
    // The saved password stays only with the same account.
    rig.ok("/setup", form("")).await;
    let mut moved = form("");
    moved["server"] = json!("mail.evil.example");
    assert!(rig.refused("/setup", moved).await.contains("app password"));

    let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    let server = tokio::spawn(smtp(listener, false));
    let why = rig.refused("/channel/test", json!({"kind": "email"})).await;
    assert_eq!(why, "The mail server refused the user or the app password.");
    server.await.unwrap();
    assert_eq!(rig.get("").await["channels"][3]["state"], "failed");

    // Outside the tests a server without encryption gets nothing.
    let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    let server = tokio::spawn(smtp(listener, true));
    let setup =
        Services::read_email("127.0.0.1", port, "a@b.example", PASSWORD, "a@b.example").unwrap();
    let clock = Clock::fake(rig.now.clone());
    let sent = Services::real()
        .send(&setup, &text::test(NOON), None, &clock)
        .await;
    assert!(matches!(sent, Err(Failure::Never(why)) if why.contains("no encryption")));
    assert_eq!(server.await.unwrap().0, "");
}

#[tokio::test]
async fn retries_waits_when_asked_and_gives_up() {
    let mut rig = Rig::new().await;
    rig.discord().await;
    rig.fake.say(429, json!({"retry_after": 90.5}));
    rig.ram(95);
    rig.minutes(6).await;
    assert_eq!(rig.titles().len(), 1, "no other try within 91 seconds");
    let history = rig.get("/history").await;
    assert_eq!(history[0]["sent"][0]["state"], "waiting");
    assert!(
        history[0]["sent"][0]["note"]
            .to_string()
            .contains("asked to wait")
    );
    rig.fake.as_usual();
    rig.minutes(1).await;
    assert_eq!(rig.titles().len(), 1);
    assert_eq!(rig.get("/history").await[0]["sent"][0]["state"], "sent");

    // Trouble that lasts: growing pauses, then dropped and shown.
    rig.ram(20);
    rig.minutes(2).await;
    rig.fake.take();
    rig.fake.say(503, json!({}));
    rig.pc(|p| p.processes = vec![process(1, "python", 9)]);
    rig.minutes(11).await;
    let mut tries = rig.titles().len();
    assert_eq!(
        rig.get("").await["channels"][1]["state"],
        "ok",
        "not broken at once"
    );
    rig.pc(|p| p.processes.clear());
    rig.minutes(4 * 60).await;
    tries += rig.titles().len();
    let v = rig.get("").await;
    assert_eq!(v["channels"][1]["state"], "failed");
    assert_eq!(
        v["channels"][1]["failed"],
        "Discord has a problem (error 503)."
    );
    let sent = rig.get("/history").await[0]["sent"][0].clone();
    assert_eq!(sent["state"], "dropped", "{sent}");
    assert!((8..=16).contains(&tries), "{tries} tries for two messages");

    // Works again: the message that still waited says that it is late.
    rig.fake.as_usual();
    rig.ok("/channel/test", json!({"kind": "discord"})).await;
    assert_eq!(rig.get("").await["channels"][1]["state"], "ok");

    // A wrong token is not tried again.
    rig.minutes(130).await;
    rig.fake.take();
    rig.fake
        .say(401, json!({"message": "Invalid Webhook Token"}));
    rig.pc(|p| p.processes = vec![process(9, "node", 9)]);
    rig.minutes(20).await;
    assert_eq!(rig.titles().len(), 1);
    assert!(
        rig.get("").await["channels"][1]["failed"]
            .to_string()
            .contains("does not know this webhook")
    );
}

#[tokio::test]
async fn a_hang_ends_and_shows_no_secret_to_other_programs() {
    let mut rig = Rig::new().await;
    rig.discord().await;
    rig.telegram().await;
    *rig.fake.hangs.lock().unwrap() = true;
    rig.ram(95);
    for _ in 0..21 {
        rig.now.fetch_add(15_000, Ordering::SeqCst);
        rig.alerts.look(rig.round).await.unwrap();
        rig.round += 1;
    }
    let started = std::time::Instant::now();
    let sending = async {
        tokio::join!(
            rig.alerts.deliver_one(Kind::Discord),
            rig.alerts.deliver_one(Kind::Telegram)
        )
    };
    let looking = async {
        while rig.fake.seen.lock().unwrap().len() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let mut curls = 0;
        for entry in std::fs::read_dir("/proc").unwrap().flatten() {
            let read = |name: &str| std::fs::read(entry.path().join(name)).unwrap_or_default();
            let line = String::from_utf8_lossy(&read("cmdline")).replace('\0', " ");
            let ours = line == "curl -q -K - ";
            curls += usize::from(ours);
            let environment = if ours { read("environ") } else { Vec::new() };
            let all = line + &String::from_utf8_lossy(&environment);
            assert!(SECRETS.iter().all(|s| !all.contains(s)), "secret in /proc");
        }
        assert!(curls >= 2, "both are running");
    };
    let ((discord, telegram), ()) = tokio::join!(sending, looking);
    assert!(matches!(discord.unwrap(), Next::NotBefore(_)));
    assert!(matches!(telegram.unwrap(), Next::NotBefore(_)));
    assert!(started.elapsed() < Duration::from_secs(6));
    let note = rig.get("/history").await[0]["sent"].to_string();
    assert!(note.contains("did not answer in time"), "{note}");
    // What every test of this run has logged so far.
    let log = LOG.lock().unwrap().clone();
    let log = String::from_utf8_lossy(&log);
    assert!(!log.is_empty());
    assert!(
        SECRETS.iter().all(|s| !log.contains(s)),
        "secret in the log"
    );
}

#[tokio::test]
async fn redirects_are_not_followed() {
    let rig = Rig::new().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let from = format!("http://{}/", listener.local_addr().unwrap());
    let to = format!("{}/caught", rig.fake.base);
    let app = axum::Router::new()
        .fallback(async move || (StatusCode::TEMPORARY_REDIRECT, [("location", to)]));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    rig.ok(
        "/setup",
        json!({"kind": "webhook", "url": from, "signing": ""}),
    )
    .await;
    let why = rig.refused("/setup/test", json!({"kind": "webhook"})).await;
    assert!(why.contains("points to another address"), "{why}");
    assert!(rig.fake.take().is_empty());
}

#[tokio::test]
async fn mute_remove_and_the_file() {
    use std::os::unix::fs::PermissionsExt;
    let mut rig = Rig::new().await;
    rig.discord().await;
    rig.ok("/channel/mute", json!({"kind": "discord", "until": "hour"}))
        .await;
    rig.ram(95);
    rig.minutes(6).await;
    assert!(rig.titles().is_empty());
    assert_eq!(rig.get("/history").await[0]["sent"][0]["state"], "muted");
    let v = rig
        .ok(
            "/channel/mute",
            json!({"kind": "discord", "until": "tomorrow"}),
        )
        .await;
    // 07:00 on the next day.
    assert_eq!(v["channels"][1]["muted_until"], NOON + 19 * HOUR);
    rig.ok("/channel/mute", json!({"kind": "discord", "until": null}))
        .await;
    let read = |dir: &Path| {
        let mut all = Vec::new();
        for f in std::fs::read_dir(dir).unwrap().flatten() {
            assert_eq!(f.metadata().unwrap().permissions().mode() & 0o777, 0o600);
            all.extend(std::fs::read(f.path()).unwrap());
        }
        String::from_utf8_lossy(&all).into_owned()
    };
    assert!(read(rig.dir.path()).contains("HOOKsecret"));
    let v = rig.ok("/channel/remove", json!({"kind": "discord"})).await;
    assert_eq!(v["channels"][1]["state"], "off");
    assert_eq!(v["rules"]["ram"]["channels"], json!([]));
    assert!(
        !read(rig.dir.path()).contains("HOOKsecret"),
        "still in the file"
    );
}

#[tokio::test]
async fn the_browser_fetches_its_messages_once_and_nothing_old() {
    let mut rig = Rig::new().await;
    rig.ok("/setup", json!({"kind": "browser"})).await;
    rig.ok("/setup/save", json!({"kind": "browser"})).await;
    let start = rig.get("/inbox").await;
    assert_eq!(start["items"], json!([]));
    rig.ram(95);
    rig.minutes(6).await;
    let got = rig.get(&format!("/inbox?after={}", start["last"])).await;
    assert_eq!(got["items"][0]["title"], "lark: RAM is nearly full");
    let again = rig.get(&format!("/inbox?after={}", got["last"])).await;
    assert_eq!(again["items"], json!([]));
    assert_eq!(rig.get("/history").await[0]["sent"][0]["state"], "sent");
    // Nobody looks.
    rig.ram(20);
    rig.pc(|p| p.processes = vec![process(1, "node", 9)]);
    rig.minutes(25).await;
    let sent = rig.get("/history").await[0]["sent"][0].clone();
    assert_eq!(sent["state"], "dropped");
    assert!(sent["note"].to_string().contains("not open"));
}

#[tokio::test]
async fn a_browser_learns_what_a_message_is_about() {
    let mut rig = Rig::new().await;
    rig.ok("/setup", json!({"kind": "browser"})).await;
    rig.ok("/setup/save", json!({"kind": "browser"})).await;
    let start = rig.get("/inbox").await;
    let mut asks = chat(ChatState::Waiting, Some(NOON));
    asks.pane = Some(PaneId("%3".into()));
    rig.pc(|p| p.chats = vec![asks]);
    rig.minutes(2).await;
    let got = rig.get(&format!("/inbox?after={}", start["last"])).await;
    let item = &got["items"][0];
    assert_eq!(
        [&item["rule"], &item["pc"], &item["pane"]],
        ["waiting", "lark", "%3"]
    );
}

#[tokio::test]
async fn other_parts_can_send_a_notice() {
    let rig = Rig::new().await;
    rig.discord().await;
    let notice = Notice {
        pc: Some(PcId("a".into())),
        title: "powers off in 10 min".into(),
        ..Notice::default()
    };
    rig.alerts.notify(notice).await.unwrap();
    rig.send().await;
    assert_eq!(rig.titles(), ["DeskRoost · lark: powers off in 10 min"]);
}

#[tokio::test]
async fn previews_come_from_the_real_text() {
    let rig = Rig::new().await;
    let p = rig.get("/preview").await;
    let messages = p["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 14 + 3);
    for m in messages {
        assert!(
            !m["title"].as_str().unwrap().is_empty() && !m["lines"].as_array().unwrap().is_empty(),
            "{m}"
        );
    }
    assert_eq!(p["commands"].as_array().unwrap().len(), 4);
    rig.ok("/privacy", json!({"hide_names": true})).await;
    let hidden = rig.get("/preview").await.to_string();
    assert!(!hidden.contains("python") && hidden.contains("process 1 uses"));
}
