//! Not part of a normal run:
//! `cargo test --release -p deskroost-hub measure_ -- --ignored --nocapture --test-threads 1`

use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    time::Instant,
};

use tokio::net::UnixListener;

use super::*;

const DIR: &str = "DESKROOST_HUB_TEST_DIR";
const SAMPLES: usize = 1000;

/// The hub alone in a process, so its memory can be told from the fake PCs and viewers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "started by the measurements"]
async fn hub_process() {
    let Ok(dir) = std::env::var(DIR) else { return };
    let dir = PathBuf::from(dir);
    let hub = Hub::open(HubConfig {
        socket: dir.join("run/hub.sock"),
        tcp: None,
        public_origins: vec![ORIGIN.into()],
        db_path: dir.join("hub.sqlite"),
        web_dir: None,
    })
    .unwrap();
    let bound = hub.bind().await.unwrap();
    println!("\nlistens");
    bound.serve(std::future::pending()).await.unwrap();
}

struct Remote {
    process: Child,
    hub: TestHub,
    cookie: String,
}

impl Drop for Remote {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Remote {
    async fn start() -> Self {
        let dir = TempDir::new().unwrap();
        let mut process = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "--nocapture"])
            .arg("tests::measure::hub_process")
            .env(DIR, dir.path())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(process.stdout.take().unwrap()).lines();
        assert!(lines.any(|l| l.unwrap() == "listens"));
        // Works on the same database, as the command line does.
        let command = Hub::open(config(&dir)).unwrap();
        let code = command.new_setup_code().await.unwrap().code;
        let hub = TestHub {
            hub: command,
            socket: config(&dir).socket,
            tcp: None,
            dir,
            stop: None,
            task: None,
        };
        let body = serde_json::json!({ "code": code, "password": PASSWORD });
        let cookie = hub.post("/api/setup", None, body).await.cookie();
        Self {
            process,
            hub,
            cookie,
        }
    }

    /// Resident and proportional memory in MB.
    fn memory(&self) -> String {
        let path = format!("/proc/{}/smaps_rollup", self.process.id());
        let text = std::fs::read_to_string(path).unwrap();
        let mb = |name: &str| {
            let line = text.lines().find(|l| l.starts_with(name)).unwrap();
            let kb: f64 = line.split_whitespace().nth(1).unwrap().parse().unwrap();
            kb / 1024.0
        };
        format!("RSS {:.1} MB, PSS {:.1} MB", mb("Rss:"), mb("Pss:"))
    }
}

fn report(what: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    let at = |p: usize| times[times.len() * p / 100].as_secs_f64() * 1000.0;
    println!(
        "{what}: median {:.3} ms, p95 {:.3} ms, p99 {:.3} ms, max {:.3} ms, n={}",
        at(50),
        at(95),
        at(99),
        times[times.len() - 1].as_secs_f64() * 1000.0,
        times.len()
    );
}

/// Key presses with pauses, as a person types, each timed until its echo is back.
async fn keys(v: &mut View, stream: u32) -> Vec<Duration> {
    let mut times = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        tokio::time::sleep(Duration::from_millis(3)).await;
        let start = Instant::now();
        v.type_in(stream, "k").await;
        loop {
            if matches!(v.frame_on(stream).await, FrameBody::Output(_)) {
                break;
            }
        }
        times.push(start.elapsed());
    }
    times
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "a measurement"]
async fn measure_key_presses() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("echo.sock");
    let echo = UnixListener::bind(&path).unwrap();
    tokio::spawn(async move {
        let (s, _) = echo.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
        while let Some(Ok(m)) = ws.next().await {
            let Ok(Frame {
                stream,
                body: FrameBody::Input(b),
            }) = Frame::decode(m.into_data())
            else {
                return;
            };
            let body = FrameBody::Output(b);
            let answer = Message::Binary(Frame { stream, body }.encode());
            ws.send(answer).await.unwrap();
        }
    });
    let s = UnixStream::connect(&path).await.unwrap();
    let (ws, _) = client_async("ws://localhost/", s).await.unwrap();
    report(
        "no hub, one WebSocket straight to an echo",
        keys(&mut View::new(ws), 1).await,
    );

    let r = Remote::start().await;
    let pc = r.hub.pc("alpha").await;
    let mut v = r.hub.viewer(&r.cookie).await;
    v.open(1, &pc.id, "%echo").await.unwrap();
    report("through the hub, idle", keys(&mut v, 1).await);

    let mut other = r.hub.viewer(&r.cookie).await;
    other.open(1, &pc.id, "%flood").await.unwrap();
    let flood = tokio::spawn(async move {
        let (start, mut bytes) = (Instant::now(), 0);
        loop {
            if let FrameBody::Output(b) = other.frame_on(1).await {
                bytes += b.len();
            }
            if start.elapsed() > Duration::from_secs(4) {
                return bytes as f64 / start.elapsed().as_secs_f64() / 1e6;
            }
        }
    });
    let times = keys(&mut v, 1).await;
    report("another viewer's pane floods", times);
    println!("  that flood: {:.0} MB/s", flood.await.unwrap());

    v.open(2, &pc.id, "%flood").await.unwrap();
    report("a pane in the same viewer floods", keys(&mut v, 1).await);
    v.send(ViewerToHub::Close { stream: 2 }).await;

    pc.fake.history_samples.store(6_000, Ordering::SeqCst);
    let mut other = r.hub.viewer(&r.cookie).await;
    let id = pc.id.clone();
    let history = AgentReq::History { from: 0, to: 1 };
    let asking = tokio::spawn(async move {
        let mut answers = 0;
        loop {
            let AgentReply::History(h) = other.ask(1, &id, history.clone()).await.unwrap() else {
                panic!("not a history");
            };
            answers += 1;
            if answers == 1 {
                let size = serde_json::to_vec(&h).unwrap().len();
                println!("  size of one history answer: {:.1} MB", size as f64 / 1e6);
            }
        }
    });
    let times = keys(&mut v, 1).await;
    report("large histories for another viewer, back to back", times);
    asking.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "a measurement"]
async fn measure_memory() {
    let r = Remote::start().await;
    println!("after setup: {}", r.memory());
    let pcs = [r.hub.pc("alpha").await, r.hub.pc("beta").await];
    let mut viewers = vec![];
    for i in 0..4 {
        let mut v = r.hub.viewer(&r.cookie).await;
        let pc = &pcs[i % 2].id;
        v.send(ViewerToHub::Watch {
            pc: Some(pc.clone()),
        })
        .await;
        v.open(1, pc, "%echo").await.unwrap();
        v.open(2, pc, "%flood").await.unwrap();
        viewers.push(v);
    }
    // Four of the eight streams flood; the last viewer stops reading.
    let stuck = viewers.pop();
    let readers: Vec<_> = viewers
        .into_iter()
        .map(|mut v| {
            tokio::spawn(async move {
                let end = Instant::now() + Duration::from_secs(5);
                while Instant::now() < end {
                    v.frame_on(2).await;
                }
                v.send(ViewerToHub::Close { stream: 2 }).await;
                v
            })
        })
        .collect();
    tokio::time::sleep(Duration::from_secs(4)).await;
    println!("4 streams flooding, one of 4 viewers stuck: {}", r.memory());
    let mut alive = vec![];
    for t in readers {
        alive.push(t.await.unwrap());
    }
    drop(stuck);
    let mut last = r.hub.viewer(&r.cookie).await;
    last.open(1, &pcs[1].id, "%echo").await.unwrap();
    alive.push(last);
    for v in &mut alive {
        v.open(3, &pcs[0].id, "%echo").await.unwrap();
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    println!("2 PCs, 4 viewers, 8 quiet streams: {}", r.memory());
}
