//! The whole part with fake programs, a fake PC and a clock that the test moves.

#![allow(clippy::unwrap_used)]

use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicI64, Ordering};

use deskroost_proto::power::{AwakeOption, Rule, Schedule, When};
use deskroost_proto::{AgentEvent, Chat, PaneId, PaneStream, ProfileId, Sample};
use tokio::sync::broadcast;

use super::*;
use crate::zone::tests::{HOUR, berlin, utc};

pub struct Fakes(tempfile::TempDir);

impl Fakes {
    pub fn new() -> Self {
        let fakes = Self(tempfile::tempdir().unwrap());
        for name in ["systemctl", "loginctl", "busctl"] {
            fakes.put(name, "");
        }
        fakes.put(
            "systemd-inhibit",
            "while [ \"${1#--}\" != \"$1\" ]; do shift; done\n\"$@\"",
        );
        fakes
    }
    pub fn put(&self, name: &str, script: &str) {
        let file = self.0.path().join(name);
        let text = format!(
            "#!/bin/bash\nDIR='{0}'\necho \"{name} $*\" >> \"$DIR/log\"\n{script}\n",
            self.0.path().display()
        );
        // A name that is being written cannot be run, so it appears finished.
        let new = file.with_extension("new");
        std::fs::write(&new, text).unwrap();
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(new, file).unwrap();
    }
    pub fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.0.path().join(name)).unwrap_or_default()
    }
    pub fn log(&self) -> Vec<String> {
        self.read("log").lines().map(str::to_owned).collect()
    }
    /// The power actions that would have run.
    fn acted(&self) -> Vec<String> {
        let mut all = self.log();
        all.retain(|l| l.starts_with("systemctl") || l.contains("lock-session"));
        all
    }
    pub fn system(&self) -> System {
        System {
            path: Some(self.0.path().into()),
            sys: self.0.path().join("sys"),
            proc: self.0.path().join("proc"),
        }
    }
    fn battery(&self, percent: u8, status: &str) {
        let dir = self.0.path().join("sys/class/power_supply/BAT0");
        std::fs::create_dir_all(&dir).unwrap();
        for (file, text) in [
            ("type", "Battery"),
            ("capacity", &percent.to_string()),
            ("status", status),
        ] {
            std::fs::write(dir.join(file), text).unwrap();
        }
    }
}

#[derive(Default)]
struct FakePc {
    chats: Mutex<Vec<(&'static str, ChatState)>>,
    cpu: Mutex<Option<f32>>,
    asked: AtomicI64,
}

#[async_trait::async_trait]
impl AgentBackend for FakePc {
    async fn request(&self, req: AgentReq) -> Result<AgentReply, ApiError> {
        Ok(match req {
            AgentReq::Chats => AgentReply::Chats(
                locked(&self.chats)
                    .iter()
                    .map(|(name, state)| Chat {
                        name: None,
                        id: None,
                        profile: ProfileId("default".into()),
                        pid: 1,
                        pane: None,
                        cwd: format!("/home/someone/{name}"),
                        state: *state,
                        state_since: None,
                        prompted_at: None,
                        model: None,
                        rss_bytes: 0,
                        detached: false,
                        was: None,
                        sleep: None,
                        background: false,
                        running: 0,
                    })
                    .collect(),
            ),
            AgentReq::Sample => AgentReply::Sample(Sample {
                at: self.asked.fetch_add(1, Ordering::Relaxed),
                cpu_percent: *locked(&self.cpu),
                ..Sample::default()
            }),
            _ => return Err(ApiError::Internal),
        })
    }
    async fn open_pane(&self, _: PaneId) -> Result<PaneStream, ApiError> {
        Err(ApiError::Internal)
    }
    fn events(&self) -> broadcast::Receiver<AgentEvent> {
        broadcast::channel(1).1
    }
    fn set_watched(&self, _: bool) {}
}

struct Bench {
    fakes: Fakes,
    pc: Arc<FakePc>,
    data: tempfile::TempDir,
    at: Arc<AtomicI64>,
    slept: Arc<AtomicI64>,
    booted: Arc<AtomicI64>,
    power: Arc<Power>,
}

const SESSION: &str = "case $1 in list-sessions) echo '2 1000 someone seat0';; show-session) \
    echo \"Id=2\nUser=$UID\nClass=user\nType=wayland\nState=active\nActive=yes\nIdleHint=$(cat $DIR/idle)\nLockedHint=no\";; esac";

impl Bench {
    fn new(start: &str) -> Self {
        let fakes = Fakes::new();
        let pc = Arc::new(FakePc::default());
        *locked(&pc.cpu) = Some(5.0);
        let data = tempfile::tempdir().unwrap();
        let at = Arc::new(AtomicI64::new(utc(start)));
        let slept = Arc::new(AtomicI64::new(0));
        let booted = Arc::new(AtomicI64::new(0));
        let power = Self::open(&fakes, &pc, &data, [&at, &slept, &booted]);
        Self {
            fakes,
            pc,
            data,
            at,
            slept,
            booted,
            power,
        }
    }
    fn open(
        fakes: &Fakes,
        pc: &Arc<FakePc>,
        data: &tempfile::TempDir,
        clock: [&Arc<AtomicI64>; 3],
    ) -> Arc<Power> {
        let me: Weak<dyn AgentBackend> = Arc::<FakePc>::downgrade(pc);
        let cfg = PowerConfig {
            runs_hub: false,
            home: data.path().into(),
            data: data.path().into(),
            pc: me,
        };
        let [at, slept, booted] = clock.map(Arc::clone);
        let clock = Arc::new(move || Now {
            at: at.load(Ordering::Relaxed),
            slept: slept.load(Ordering::Relaxed),
            booted: booted.load(Ordering::Relaxed),
        });
        Power::build(cfg, fakes.system(), berlin(), clock).unwrap()
    }
    /// DeskRoost starts again with what it stored.
    fn restart(&mut self) {
        self.power = Self::open(
            &self.fakes,
            &self.pc,
            &self.data,
            [&self.at, &self.slept, &self.booted],
        );
    }
    fn clock(&self) -> Millis {
        self.at.load(Ordering::Relaxed)
    }
    /// Lets time pass in steps of 20 s.
    async fn pass(&self, minutes: i64) {
        for _ in 0..minutes * 3 {
            self.at.fetch_add(20_000, Ordering::Relaxed);
            self.power.step().await;
        }
    }
    /// Lets the PC sleep. The program stands still.
    async fn sleep(&self, minutes: i64) {
        self.at.fetch_add(minutes * 60_000, Ordering::Relaxed);
        self.slept.fetch_add(minutes * 60_000, Ordering::Relaxed);
        self.power.step().await;
    }
    fn chats(&self, chats: &[(&'static str, ChatState)]) {
        *locked(&self.pc.chats) = chats.to_vec();
    }
    fn session(&self, idle: &str) {
        std::fs::write(self.fakes.0.path().join("idle"), idle).unwrap();
        self.fakes.put("loginctl", SESSION);
    }
    async fn ask(&self, req: Req) -> Result<(), ApiError> {
        self.power.request(req).await.map(|_| ())
    }
    async fn add(&self, when: When, change: impl FnOnce(&mut Schedule)) -> u64 {
        let mut schedule = Schedule {
            id: 0,
            on: true,
            action: Action::PowerOff,
            when,
            chat: Rule::Wait,
            user: Rule::Wait,
            cpu: Rule::Ignore,
            wait_minutes: 120,
            warn_minutes: 10,
        };
        change(&mut schedule);
        self.ask(Req::Save { schedule }).await.unwrap();
        self.power.step().await;
        self.now().schedules.last().unwrap().schedule.id
    }
    fn now(&self) -> State {
        self.power.state.borrow().clone()
    }
    fn history(&self) -> Vec<(Outcome, String)> {
        let all = self.now().history;
        all.into_iter().map(|e| (e.outcome, e.detail)).collect()
    }
    fn ran(&self) -> usize {
        self.fakes.acted().len()
    }
    async fn held(&self, on: bool) {
        for _ in 0..500 {
            self.power.publish();
            if self.now().awake.held == on {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("held is not {on}: {:?}", self.now().awake);
    }
}

fn daily(time: &str) -> When {
    When::Daily { time: time.into() }
}
const OFF: &str = "systemctl --no-ask-password poweroff";

// ---------------------------------------------------------------- schedules

#[tokio::test]
async fn a_daily_schedule_warns_and_then_runs_once_a_day() {
    let b = Bench::new("2026-12-23 20:00"); // 21:00 in Berlin
    b.add(daily("23:30"), |_| {}).await;
    assert_eq!(b.now().schedules[0].next, Some(utc("2026-12-23 22:30")));
    b.pass(139).await;
    assert!(b.now().pending.is_empty());
    b.pass(2).await;
    let p = &b.now().pending[0];
    assert_eq!(
        (p.at, p.by.as_str()),
        (
            Some(utc("2026-12-23 22:30")),
            "Schedule: every day at 23:30"
        )
    );
    b.pass(8).await;
    assert_eq!(b.ran(), 0);
    b.pass(2).await;
    assert_eq!(b.fakes.acted(), [OFF]);
    assert!(b.now().pending.is_empty());
    assert_eq!(b.now().schedules[0].next, Some(utc("2026-12-24 22:30")));
    b.pass(24 * 60).await;
    assert_eq!(b.fakes.acted(), [OFF, OFF]);
    assert_eq!(b.history(), vec![(Outcome::Done, String::new()); 2]);
}

#[tokio::test]
async fn daylight_saving_never_runs_twice_or_never() {
    // 02:30 happens twice on 25 October and not at all on 29 March.
    for (from, first, then) in [
        ("2026-10-24 23:00", "2026-10-25 00:30", "2026-10-26 01:30"),
        ("2026-03-28 23:00", "2026-03-29 01:30", "2026-03-30 00:30"),
    ] {
        let b = Bench::new(from);
        b.add(daily("02:30"), |s| s.warn_minutes = 0).await;
        assert_eq!(b.now().schedules[0].next, Some(utc(first)));
        b.pass(5 * 60).await;
        assert_eq!(b.ran(), 1, "{from}");
        assert_eq!(b.now().schedules[0].next, Some(utc(then)));
        let late = b.now().history[0].at - utc(first);
        assert!((0..=60_000).contains(&late), "{late}");
    }
}

#[tokio::test]
async fn a_run_during_sleep_is_noted_and_never_late() {
    let b = Bench::new("2026-12-23 20:00");
    b.add(daily("23:30"), |_| {}).await;
    b.sleep(9 * 60).await;
    b.pass(60).await;
    assert_eq!(b.ran(), 0);
    assert_eq!(
        b.history(),
        [(Outcome::Skipped, "This PC was asleep at that time.".into())]
    );
    assert_eq!(b.now().history[0].at, utc("2026-12-23 22:30"));
    assert_eq!(b.now().schedules[0].next, Some(utc("2026-12-24 22:30")));
    b.sleep(3 * 24 * 60).await;
    let h = b.history();
    assert_eq!(h.len(), 2);
    assert!(h[0].1.starts_with("3 runs were missed"), "{h:?}");
}

#[tokio::test]
async fn sleep_during_the_warning_leaves_time_to_react() {
    let b = Bench::new("2026-12-23 22:15");
    b.add(daily("23:30"), |_| {}).await;
    b.pass(6).await;
    assert_eq!(b.now().pending.len(), 1);
    b.sleep(8).await; // one minute before the time
    assert_eq!(b.now().pending[0].at, Some(b.clock() + 2 * 60_000));
    b.sleep(30).await;
    b.pass(5).await;
    assert_eq!(b.ran(), 0);
    assert_eq!(b.history()[0].1, "This PC was asleep at that time.");
}

#[tokio::test]
async fn a_restart_of_dev_keeps_the_countdown_and_runs_once() {
    let mut b = Bench::new("2026-12-23 22:15");
    b.add(daily("23:30"), |_| {}).await;
    b.pass(8).await;
    let before = b.now();
    b.restart();
    assert_eq!(b.now().pending, before.pending);
    b.pass(8).await;
    assert_eq!(b.fakes.acted(), [OFF]);
    // The PC comes back a minute later.
    b.restart();
    b.pass(30).await;
    assert_eq!(b.fakes.acted(), [OFF]);
    // Off at the time.
    b.at.fetch_add(24 * HOUR, Ordering::Relaxed);
    b.restart();
    b.pass(30).await;
    assert_eq!(b.fakes.acted(), [OFF]);
    assert_eq!(
        b.history()[0],
        (
            Outcome::Skipped,
            "This PC or DeskRoost was not running at that time.".into()
        )
    );
}

#[tokio::test]
async fn waits_for_a_chat_then_warns_again() {
    let b = Bench::new("2026-12-23 22:15");
    b.chats(&[("kiln", ChatState::Running), ("reed", ChatState::Idle)]);
    b.add(daily("23:30"), |_| {}).await;
    b.pass(20).await;
    let p = b.now().pending[0].clone();
    assert_eq!((p.at, p.waits_for), (None, vec!["kiln is running".into()]));
    assert_eq!(p.gives_up, Some(utc("2026-12-24 00:30")));
    b.chats(&[("kiln", ChatState::Idle)]);
    b.pass(1).await;
    assert!(b.now().pending[0].at.is_some());
    assert_eq!(b.ran(), 0);
    b.pass(10).await;
    assert_eq!(b.fakes.acted(), [OFF]);
    assert_eq!(
        b.history(),
        [(
            Outcome::Done,
            "Waited 15 min, because kiln is running.".into()
        )]
    );
}

#[tokio::test]
async fn waiting_ends_with_a_skipped_run() {
    let b = Bench::new("2026-12-23 22:15");
    b.session("no");
    b.add(daily("23:30"), |s| s.wait_minutes = 30).await;
    b.pass(60).await;
    assert_eq!(b.ran(), 0);
    assert_eq!(
        b.history(),
        [(
            Outcome::Skipped,
            "Waited 30 min, but someone is using the PC.".into()
        )]
    );
    b.session("yes");
    b.pass(24 * 60).await;
    assert_eq!(b.ran(), 1);
}

#[tokio::test]
async fn each_condition_can_wait_skip_or_be_ignored() {
    type Set = fn(&mut Schedule, Rule);
    let conditions: [(Set, &str); 3] = [
        (|s, r| s.chat = r, "kiln is running"),
        (|s, r| s.user = r, "someone is using the PC"),
        (|s, r| s.cpu = r, "the processor is busy"),
    ];
    for (set, name) in conditions {
        for (rule, ran, waits, said) in [
            (Rule::Wait, 0, 1, None),
            (Rule::Skip, 0, 0, Some(format!("{name}."))),
            (Rule::Ignore, 1, 0, Some(String::new())),
        ] {
            let b = Bench::new("2026-12-23 22:29");
            b.chats(&[("kiln", ChatState::Waiting)]);
            b.session("no");
            *locked(&b.pc.cpu) = Some(90.0);
            b.add(daily("23:30"), |s| {
                (s.chat, s.user, s.cpu) = (Rule::Ignore, Rule::Ignore, Rule::Ignore);
                s.warn_minutes = 0;
                set(s, rule);
            })
            .await;
            b.pass(3).await;
            let state = b.now();
            assert_eq!(
                (b.ran(), state.pending.len()),
                (ran, waits),
                "{name} {rule:?}"
            );
            assert_eq!(b.history().pop().map(|h| h.1), said, "{name} {rule:?}");
            if waits == 1 {
                assert_eq!(state.pending[0].waits_for, [name]);
            }
        }
    }
}

#[tokio::test]
async fn what_cannot_be_told_does_not_turn_the_pc_off() {
    let b = Bench::new("2026-12-23 22:29");
    b.chats(&[("kiln", ChatState::Unknown)]);
    b.fakes.put("loginctl", "exit 1");
    *locked(&b.pc.cpu) = None;
    b.add(daily("23:30"), |s| {
        (s.cpu, s.warn_minutes) = (Rule::Wait, 0);
    })
    .await;
    b.pass(5).await;
    assert_eq!(b.ran(), 0);
    assert_eq!(b.now().pending[0].waits_for.len(), 3);
}

#[tokio::test]
async fn a_pc_that_slept_or_restarted_while_waiting_does_not_turn_off_later() {
    for asleep in [true, false] {
        let mut b = Bench::new("2026-12-23 22:29");
        b.chats(&[("kiln", ChatState::Running)]);
        b.add(daily("23:30"), |s| s.warn_minutes = 0).await;
        b.pass(5).await;
        assert_eq!(b.now().pending.len(), 1);
        b.chats(&[]);
        if asleep {
            b.sleep(30).await;
        } else {
            b.at.fetch_add(30 * 60_000, Ordering::Relaxed);
            b.booted.store(b.clock() - 60_000, Ordering::Relaxed);
            b.restart();
        }
        b.pass(20).await;
        assert_eq!(b.ran(), 0);
        assert_eq!(b.history().len(), 1);
        assert_eq!(b.history()[0].0, Outcome::Skipped);
    }
}

#[tokio::test]
async fn after_minutes_runs_once_and_switches_itself_off() {
    let mut b = Bench::new("2026-12-23 12:00");
    b.add(When::After { minutes: 30 }, |s| s.warn_minutes = 5)
        .await;
    assert_eq!(b.now().schedules[0].next, Some(utc("2026-12-23 12:30")));
    b.pass(10).await;
    b.restart();
    b.pass(25).await;
    assert_eq!(b.ran(), 1);
    assert!(!b.now().schedules[0].schedule.on);
    b.pass(120).await;
    assert_eq!(b.ran(), 1);
}

#[tokio::test]
async fn once_runs_once_and_cannot_be_in_the_past() {
    let b = Bench::new("2026-12-23 12:00");
    let once = |date: &str| When::Once {
        date: date.into(),
        time: "14:00".into(),
    };
    let id = b
        .add(once("2026-12-23"), |s| s.action = Action::Restart)
        .await;
    b.pass(90).await;
    assert_eq!(b.fakes.acted(), ["systemctl --no-ask-password reboot"]);
    assert!(!b.now().schedules[0].schedule.on);
    assert!(matches!(
        b.ask(Req::Turn { id, on: true }).await,
        Err(ApiError::BadRequest(_))
    ));
    let mut schedule = b.now().schedules[0].schedule.clone();
    schedule.on = true;
    assert!(matches!(
        b.ask(Req::Save { schedule }).await,
        Err(ApiError::BadRequest(_))
    ));
}

#[tokio::test]
async fn when_all_chats_have_finished_needs_a_chat_first() {
    let b = Bench::new("2026-12-23 12:00");
    b.add(When::Chats, |s| s.chat = Rule::Ignore).await;
    b.pass(60).await;
    assert!(b.now().pending.is_empty());
    b.chats(&[("kiln", ChatState::Running)]);
    b.pass(5).await;
    b.chats(&[("kiln", ChatState::Idle)]);
    b.pass(1).await;
    assert_eq!(b.now().pending.len(), 1);
    // Another prompt during the warning.
    b.chats(&[("kiln", ChatState::Running)]);
    b.pass(15).await;
    assert_eq!((b.ran(), b.now().pending[0].at), (0, None));
    b.chats(&[]);
    b.pass(12).await;
    assert_eq!(b.ran(), 1);
    assert!(!b.now().schedules[0].schedule.on);
}

#[tokio::test]
async fn chats_that_ended_with_a_restart_of_the_pc_have_not_finished() {
    let mut b = Bench::new("2026-12-23 12:00");
    b.chats(&[("kiln", ChatState::Running)]);
    b.add(When::Chats, |_| {}).await;
    b.pass(5).await;
    b.chats(&[]);
    b.at.fetch_add(120_000, Ordering::Relaxed);
    b.booted.store(b.clock() - 30_000, Ordering::Relaxed);
    b.restart();
    b.pass(30).await;
    assert_eq!(b.ran(), 0);
    assert_eq!(b.history()[0].0, Outcome::Skipped);
}

#[tokio::test]
async fn postpone_and_cancel() {
    let b = Bench::new("2026-12-23 22:15");
    b.add(daily("23:30"), |_| {}).await;
    b.pass(8).await;
    let pending = b.now().pending[0].id;
    b.ask(Req::Postpone { pending }).await.unwrap();
    assert_eq!(b.now().pending[0].at, Some(utc("2026-12-23 23:00")));
    b.pass(30).await;
    assert_eq!(b.ran(), 0);
    b.ask(Req::Cancel { pending }).await.unwrap();
    b.pass(60).await;
    assert_eq!(b.ran(), 0);
    assert_eq!(b.history(), [(Outcome::Cancelled, String::new())]);
    assert!(b.now().schedules[0].schedule.on);
    assert!(matches!(
        b.ask(Req::Cancel { pending }).await,
        Err(ApiError::NotFound(_))
    ));
}

#[tokio::test]
async fn switching_off_or_deleting_stops_the_countdown() {
    for delete in [true, false] {
        let b = Bench::new("2026-12-23 22:15");
        let id = b.add(daily("23:30"), |_| {}).await;
        b.pass(8).await;
        let req = if delete {
            Req::Delete { id }
        } else {
            Req::Turn { id, on: false }
        };
        b.ask(req).await.unwrap();
        b.pass(20).await;
        assert_eq!(b.ran(), 0);
        assert_eq!(b.history()[0].0, Outcome::Cancelled);
    }
}

#[tokio::test]
async fn two_schedules_at_one_moment_act_once() {
    let b = Bench::new("2026-12-23 22:15");
    b.add(daily("23:30"), |s| s.action = Action::Suspend).await;
    b.add(daily("23:30"), |s| s.action = Action::Suspend).await;
    b.pass(20).await;
    assert_eq!(b.fakes.acted(), ["systemctl --no-ask-password suspend"]);
    assert_eq!(b.history()[0].1, "Another schedule ran at the same moment.");
}

#[tokio::test]
async fn run_now_warns_but_does_not_wait() {
    let b = Bench::new("2026-12-23 12:00");
    b.chats(&[("kiln", ChatState::Running)]);
    let id = b.add(daily("23:30"), |_| {}).await;
    b.ask(Req::Run { id, phone: true }).await.unwrap();
    assert!(b.ask(Req::Run { id, phone: true }).await.is_err());
    b.pass(9).await;
    assert_eq!(b.ran(), 0);
    b.pass(2).await;
    assert_eq!(b.ran(), 1);
    assert_eq!(
        b.now().history[0].by,
        "You, from the phone, schedule: every day at 23:30"
    );
    assert!(b.now().schedules[0].schedule.on);
}

#[tokio::test]
async fn nothing_runs_that_could_not_be_stored() {
    let b = Bench::new("2026-12-23 22:29");
    b.add(daily("23:30"), |s| s.warn_minutes = 0).await;
    // A folder in the way of the new file.
    std::fs::create_dir(b.data.path().join("power.new")).unwrap();
    b.pass(5).await;
    assert_eq!(b.ran(), 0);
    assert_eq!(b.history()[0].0, Outcome::Failed);
    assert!(matches!(
        b.ask(Req::Awake {
            keep: Some(Keep::Forever)
        })
        .await,
        Err(ApiError::Unavailable(_))
    ));
    assert_eq!(b.now().awake.keep, None);
}

#[tokio::test]
async fn bad_schedules_are_refused() {
    let b = Bench::new("2026-12-23 12:00");
    let good = Schedule {
        id: 0,
        on: true,
        action: Action::PowerOff,
        when: daily("23:30"),
        chat: Rule::Wait,
        user: Rule::Wait,
        cpu: Rule::Ignore,
        wait_minutes: 120,
        warn_minutes: 10,
    };
    let days = |days: Vec<u8>| When::Days {
        days,
        time: "04:00".into(),
    };
    let bad: [fn(&mut Schedule); 5] = [
        |s| s.action = Action::Lock,
        |s| s.when = daily("25:00"),
        |s| s.wait_minutes = 0,
        |s| s.warn_minutes = 500,
        |s| s.when = When::After { minutes: 0 },
    ];
    for change in bad {
        let mut schedule = good.clone();
        change(&mut schedule);
        assert!(matches!(
            b.ask(Req::Save { schedule }).await,
            Err(ApiError::BadRequest(_))
        ));
    }
    for when in [days(vec![]), days(vec![7])] {
        let schedule = Schedule {
            when,
            ..good.clone()
        };
        assert!(b.ask(Req::Save { schedule }).await.is_err());
    }
    let schedule = Schedule { id: 99, ..good };
    assert!(matches!(
        b.ask(Req::Save { schedule }).await,
        Err(ApiError::NotFound(_))
    ));
    assert!(b.now().schedules.is_empty());
}

#[tokio::test]
async fn a_damaged_file_is_kept_aside() {
    let mut b = Bench::new("2026-12-23 12:00");
    b.add(daily("23:30"), |_| {}).await;
    std::fs::write(b.data.path().join("power.json"), "{ not json").unwrap();
    b.restart();
    assert!(b.now().schedules.is_empty());
    let kept = std::fs::read_dir(b.data.path())
        .unwrap()
        .flatten()
        .any(|f| f.file_name().to_string_lossy().contains("broken"));
    assert!(kept);
}

#[tokio::test]
async fn history_is_bounded() {
    let b = Bench::new("2026-12-23 12:00");
    for _ in 0..40 {
        b.ask(Req::Now {
            action: Action::Restart,
            phone: false,
        })
        .await
        .unwrap();
    }
    assert_eq!(b.now().history.len(), 30);
    let size = serde_json::to_vec(&b.now()).unwrap().len();
    assert!(size < 8_000, "{size}");
}

// ---------------------------------------------------------------- now

#[tokio::test]
async fn a_refusal_is_said_in_plain_words() {
    let b = Bench::new("2026-12-23 12:00");
    b.fakes.put(
        "systemctl",
        "echo 'Call to PowerOff failed: Interactive authentication required.' >&2\nexit 1",
    );
    b.fakes.put("busctl", "echo 's \"challenge\"'");
    b.power.refresh().await;
    let can = b.now().can;
    assert_eq!(can.power_off, Permission::Password);
    assert!(can.fix.unwrap().contains("| sudo tee"));
    let e = b
        .ask(Req::Now {
            action: Action::PowerOff,
            phone: true,
        })
        .await
        .unwrap_err();
    assert!(e.to_string().contains("This PC did not power off."), "{e}");
    let h = &b.now().history[0];
    assert_eq!(
        (h.outcome, h.by.as_str()),
        (Outcome::Failed, "You, from the phone")
    );
}

#[tokio::test]
async fn lock_picks_the_session_at_the_screen() {
    let b = Bench::new("2026-12-23 12:00");
    let lock = Req::Now {
        action: Action::Lock,
        phone: false,
    };
    let e = b.ask(lock.clone()).await.unwrap_err();
    assert!(e.to_string().contains("nothing to lock"), "{e}");
    b.session("no");
    b.ask(lock).await.unwrap();
    assert_eq!(b.fakes.acted(), ["loginctl lock-session 2"]);
}

// ---------------------------------------------------------------- keep awake

#[tokio::test]
async fn a_timed_choice_survives_a_restart_and_ends_on_time() {
    let mut b = Bench::new("2026-12-23 12:00");
    b.ask(Req::Awake {
        keep: Some(Keep::Minutes { minutes: 60 }),
    })
    .await
    .unwrap();
    b.power.step().await;
    b.held(true).await;
    b.pass(30).await;
    b.restart();
    b.power.step().await;
    b.held(true).await;
    assert_eq!(b.now().awake.until, Some(utc("2026-12-23 13:00")));
    b.pass(31).await;
    b.held(false).await;
    let a = b.now().awake;
    assert_eq!(
        (a.keep, a.stopped.unwrap().why.as_str()),
        (None, "the time is over")
    );
}

#[tokio::test]
async fn until_a_time_means_the_next_one() {
    let b = Bench::new("2026-12-23 12:00"); // 13:00 in Berlin
    for (time, until) in [("18:00", "2026-12-23 17:00"), ("07:00", "2026-12-24 06:00")] {
        let keep = Some(Keep::Time { time: time.into() });
        b.ask(Req::Awake { keep }).await.unwrap();
        assert_eq!(b.now().awake.until, Some(utc(until)));
    }
}

#[tokio::test]
async fn until_chats_finish_needs_their_state() {
    let b = Bench::new("2026-12-23 12:00");
    let chats = || Req::Awake {
        keep: Some(Keep::Chats),
    };
    assert!(matches!(b.ask(chats()).await, Err(ApiError::BadRequest(_))));
    b.chats(&[("kiln", ChatState::Unknown)]);
    let e = b.ask(chats()).await.unwrap_err();
    assert!(e.to_string().contains("hooks are not installed"), "{e}");
    b.chats(&[("kiln", ChatState::Running)]);
    b.ask(chats()).await.unwrap();
    b.pass(5).await;
    b.held(true).await;
    b.chats(&[("kiln", ChatState::Idle)]);
    b.pass(1).await;
    b.held(false).await;
    assert_eq!(
        b.now().awake.stopped.unwrap().why,
        "all Claude chats have finished"
    );
}

#[tokio::test]
async fn automatic_follows_the_chats_and_the_battery() {
    let b = Bench::new("2026-12-23 12:00");
    b.fakes.battery(60, "Discharging");
    b.ask(Req::Set {
        option: AwakeOption::Auto,
        on: true,
    })
    .await
    .unwrap();
    b.pass(1).await;
    b.held(false).await;
    b.chats(&[("kiln", ChatState::Running)]);
    b.pass(1).await;
    b.held(true).await;
    b.fakes.battery(19, "Discharging");
    b.pass(1).await;
    b.held(false).await;
    b.fakes.battery(19, "Charging");
    b.pass(1).await;
    b.held(true).await;
    b.chats(&[]);
    b.pass(1).await;
    b.held(false).await;
}

#[tokio::test]
async fn a_low_battery_ends_a_choice_and_refuses_a_new_one() {
    let b = Bench::new("2026-12-23 12:00");
    let forever = || Req::Awake {
        keep: Some(Keep::Forever),
    };
    b.fakes.battery(20, "Discharging");
    b.ask(forever()).await.unwrap();
    b.pass(1).await;
    b.held(true).await;
    b.fakes.battery(19, "Discharging");
    b.pass(1).await;
    b.held(false).await;
    assert_eq!(
        b.now().awake.stopped.unwrap().why,
        "the battery is below 20%"
    );
    b.power.step().await;
    assert!(b.ask(forever()).await.is_err());
    b.ask(Req::Set {
        option: AwakeOption::LowBattery,
        on: false,
    })
    .await
    .unwrap();
    b.ask(forever()).await.unwrap();
}

#[tokio::test]
async fn screen_and_lid_have_locks_of_their_own() {
    let b = Bench::new("2026-12-23 12:00");
    b.fakes.battery(80, "Charging");
    b.ask(Req::Awake {
        keep: Some(Keep::Forever),
    })
    .await
    .unwrap();
    for option in [AwakeOption::Screen, AwakeOption::Lid] {
        b.ask(Req::Set { option, on: true }).await.unwrap();
    }
    b.power.step().await;
    for lock in [&b.power.sleep, &b.power.idle, &b.power.lid] {
        for _ in 0..500 {
            if lock.status() == Status::Held {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(lock.status(), Status::Held);
    }
    let mut kinds: Vec<_> = b
        .fakes
        .log()
        .iter()
        .filter_map(|l| {
            l.split("--what=")
                .nth(1)?
                .split(' ')
                .next()
                .map(str::to_owned)
        })
        .collect();
    kinds.sort();
    assert_eq!(kinds, ["handle-lid-switch", "idle", "sleep"]);
}

#[tokio::test]
async fn gnome_does_not_get_a_screen_lock_that_does_nothing() {
    let b = Bench::new("2026-12-23 12:00");
    let process = b.fakes.0.path().join("proc/77");
    std::fs::create_dir_all(&process).unwrap();
    std::fs::write(process.join("comm"), "gsd-power\n").unwrap();
    b.power.refresh().await;
    assert!(b.now().awake.screen_unsupported);
    b.ask(Req::Set {
        option: AwakeOption::Screen,
        on: true,
    })
    .await
    .unwrap();
    b.ask(Req::Awake {
        keep: Some(Keep::Forever),
    })
    .await
    .unwrap();
    b.power.step().await;
    b.held(true).await;
    assert_eq!(b.power.idle.status(), Status::Off);
}

#[tokio::test]
async fn suspend_lets_go_of_its_own_lock_first() {
    let b = Bench::new("2026-12-23 12:00");
    b.fakes.put(
        "systemd-inhibit",
        "while [ \"${1#--}\" != \"$1\" ]; do shift; done\n\"$@\"\necho released >> $DIR/log",
    );
    b.ask(Req::Awake {
        keep: Some(Keep::Forever),
    })
    .await
    .unwrap();
    b.power.step().await;
    b.held(true).await;
    b.ask(Req::Now {
        action: Action::Suspend,
        phone: false,
    })
    .await
    .unwrap();
    assert_eq!(
        b.fakes.log()[1..],
        ["released", "systemctl --no-ask-password suspend"]
    );
    b.power.step().await;
    b.held(false).await;
    b.sleep(60).await;
    b.held(true).await;
}

#[tokio::test]
async fn a_scheduled_suspend_respects_keep_awake() {
    let b = Bench::new("2026-12-23 22:29");
    b.ask(Req::Awake {
        keep: Some(Keep::Minutes { minutes: 20 }),
    })
    .await
    .unwrap();
    b.add(daily("23:30"), |s| {
        (s.action, s.warn_minutes) = (Action::Suspend, 0)
    })
    .await;
    b.pass(5).await;
    assert_eq!(b.now().pending[0].waits_for, ["keep awake is on"]);
    b.pass(20).await;
    assert_eq!(b.fakes.acted(), ["systemctl --no-ask-password suspend"]);
}

const SAVER: &str = r#"case "$*" in
*GetActive) echo "b $(cat "$DIR/off")";;
*"SetActive b "*) echo "${!#}" > "$DIR/off";;
*) echo 's "yes"';;
esac"#;
const SETTINGS: &str = r#"[ "$1" = set ] && echo "$4" > "$DIR/delay"
case $3 in idle-delay) echo "uint32 $(cat "$DIR/delay")";; lock-enabled) cat "$DIR/locks";; esac"#;

#[tokio::test]
async fn the_screen_is_turned_off_and_on_but_never_unlocked() {
    let b = Bench::new("2026-12-28 12:00");
    let write = |name: &str, text: &str| std::fs::write(b.fakes.0.path().join(name), text).unwrap();
    b.fakes.put("busctl", SAVER);
    b.fakes.put("gsettings", SETTINGS);
    for (name, text) in [("off", "false"), ("delay", "300"), ("locks", "false")] {
        write(name, text);
    }
    let me = unsafe { libc::getuid() };
    let session = |locked: &str| {
        format!(
            "[ \"$1\" = list-sessions ] && echo '2 x' || printf 'Id=2\\nUser={me}\\nClass=user\\nType=wayland\\nActive=yes\\nIdleHint=no\\nLockedHint={locked}\\n'"
        )
    };
    b.fakes.put("loginctl", &session("no"));
    let display = |off, blank_after| Display {
        off,
        blank_after,
        ..Display::default()
    };
    b.ask(Req::Screen { on: false }).await.unwrap();
    assert_eq!(b.now().display, Some(display(true, 300)));
    b.ask(Req::Screen { on: true }).await.unwrap();
    assert_eq!(b.now().display, Some(display(false, 300)));
    b.ask(Req::BlankAfter { seconds: 0 }).await.unwrap();
    assert_eq!(b.now().display, Some(display(false, 0)));
    assert!(b.ask(Req::BlankAfter { seconds: 5 }).await.is_err());

    // It locks as well when the desktop is set so.
    write("locks", "true");
    b.ask(Req::Screen { on: false }).await.unwrap();
    assert_eq!(b.fakes.acted(), ["loginctl lock-session 2"]);

    // Neither locked nor unknown is opened.
    write("off", "true");
    for locked in ["yes", ""] {
        b.fakes.put("loginctl", &session(locked));
        let why = b.ask(Req::Screen { on: true }).await.unwrap_err();
        assert!(why.to_string().contains("locked"), "{why}");
        assert_eq!(b.fakes.read("off").trim(), "true");
    }
    b.fakes.put("loginctl", "exit 1");
    assert!(b.ask(Req::Screen { on: true }).await.is_err());
    assert_eq!(b.fakes.read("off").trim(), "true");
}
