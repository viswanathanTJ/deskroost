//! Numbers, not checks. Run with:
//! `cargo test --release -p deskroost-tmux --test measure -- --ignored --nocapture --test-threads=1`
#![allow(clippy::unwrap_used)]

mod common;

use std::time::{Duration, Instant};

use common::*;

const KEYS: usize = 400;

fn report(what: &str, mut times: Vec<Duration>) {
    times.sort();
    let at = |p: usize| times[(times.len() * p / 100).min(times.len() - 1)].as_secs_f64() * 1000.0;
    println!(
        "{what}: median {:.2} ms, p95 {:.2} ms, max {:.2} ms, {} keys",
        at(50),
        at(95),
        at(100),
        times.len()
    );
}

fn letter(n: usize) -> u8 {
    b'A' + (n % 26) as u8
}

/// Time from writing a key until its echo is on the ordinary terminal.
fn plain(t: &Tmux) -> Vec<Duration> {
    let mut terminal = Terminal::attach(t, "main", 100, 30);
    std::thread::sleep(Duration::from_millis(300));
    let mut times = Vec::new();
    for n in 0..KEYS {
        terminal.drawn.lock().unwrap().clear();
        let sent = Instant::now();
        terminal.write(&[letter(n)]);
        let seen = loop {
            let drawn = terminal.drawn.lock().unwrap();
            if let Some((at, _)) = drawn.iter().find(|(_, d)| d.contains(&letter(n))) {
                break *at;
            }
            drop(drawn);
            assert!(sent.elapsed() < DEADLINE);
            std::thread::sleep(Duration::from_micros(200));
        };
        times.push(seen - sent);
        std::thread::sleep(Duration::from_millis(5));
    }
    times
}

/// The same through this crate, from the input channel to the event channel.
async fn ours(t: &Tmux, flood: Option<&str>) -> Vec<Duration> {
    let server = t.connect().await;
    if let Some(flood) = flood {
        let mut stream = server.open_pane(pane(flood)).await.unwrap();
        tokio::spawn(async move { while stream.events.recv().await.is_some() {} });
    }
    let mut stream = server.open_pane(pane("%0")).await.unwrap();
    next(&mut stream).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut times = Vec::new();
    for n in 0..KEYS {
        let sent = Instant::now();
        send(&stream, &[letter(n)]).await;
        loop {
            if let deskroost_proto::PaneEvent::Output(data) = next(&mut stream).await
                && data.contains(&letter(n))
            {
                break;
            }
        }
        times.push(sent.elapsed());
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    times
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement"]
async fn key_to_echo() {
    for flooded in [false, true] {
        for _ in 0..2 {
            let t = Tmux::with_session(100, 30, "stty raw -echo; exec cat");
            t.run(&["set-option", "-g", "status", "off"]);
            let flood = flooded.then(|| {
                t.run(&[
                    "new-window",
                    "-d",
                    "-P",
                    "-F",
                    "#{pane_id}",
                    "-t",
                    "main",
                    "exec yes 0123456789012345678901234567890123456789",
                ])
            });
            let name = if flooded {
                "another pane floods"
            } else {
                "idle"
            };
            report(&format!("{name}, plain attached terminal"), plain(&t));
            report(
                &format!("{name}, this crate"),
                ours(&t, flood.as_deref()).await,
            );
            let _terminal = Terminal::attach(&t, "main", 100, 30);
            report(
                &format!("{name}, this crate beside a terminal"),
                ours(&t, flood.as_deref()).await,
            );
        }
    }
}

fn memory(pid: u32) -> String {
    let rollup = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).unwrap();
    let pss = rollup
        .lines()
        .find(|l| l.starts_with("Pss:"))
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .to_owned();
    format!("RSS {} KiB, PSS {pss} KiB", rss_kib(pid, "VmRSS"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "measurement"]
async fn memory_with_eight_panes() {
    let own = std::process::id();
    println!("before: {}", memory(own));
    let text = "seq 1 5000; exec cat";
    for sessions in [1, 8] {
        let t = Tmux::new();
        for n in 0..8 {
            if n < sessions {
                t.session(&format!("s{n}"), 120, 40, text);
            } else {
                t.run(&["new-window", "-d", "-t", "s0:", text]);
            }
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        let server_pid: u32 = t.format("s0", "#{pid}").parse().unwrap();
        println!("tmux server before: {}", memory(server_pid));
        let server = t.connect().await;
        let mut open = Vec::new();
        let at = Instant::now();
        for id in t.run(&["list-panes", "-a", "-F", "#{pane_id}"]).lines() {
            let mut stream = server.open_pane(pane(id)).await.unwrap();
            assert!(matches!(
                next(&mut stream).await,
                deskroost_proto::PaneEvent::Snapshot { .. }
            ));
            open.push(stream);
        }
        println!(
            "8 panes with 2000 lines each in {sessions} session(s), opened in {:?}",
            at.elapsed()
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
        println!("  this process: {}", memory(own));
        println!("  tmux server: {}", memory(server_pid));
        for pid in t.run(&["list-clients", "-F", "#{client_pid}"]).lines() {
            println!("  control client: {}", memory(pid.parse().unwrap()));
        }
        let cpu = |pid: u32| {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
            let f: Vec<&str> = stat
                .rsplit(')')
                .next()
                .unwrap()
                .split_whitespace()
                .collect();
            f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap()
        };
        let before = (cpu(own), cpu(server_pid));
        tokio::time::sleep(Duration::from_secs(10)).await;
        println!(
            "  CPU over 10 idle seconds: this process {} ticks, tmux server {} ticks (100 ticks = 1 s)",
            cpu(own) - before.0,
            cpu(server_pid) - before.1
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement"]
async fn cost_to_the_tmux_server() {
    let t = Tmux::with_session(100, 30, "exec cat");
    let file = t.path("got");
    let id = t.session("paste", 100, 30, &recorder(&file));
    wait_async("recorder", || file.exists().then_some(())).await;
    let server_pid: u32 = t.format("main", "#{pid}").parse().unwrap();
    let server = t.connect().await;
    let mut stream = server.open_pane(pane(&id)).await.unwrap();
    let mut other = server.open_pane(pane("%0")).await.unwrap();
    next(&mut stream).await;
    next(&mut other).await;
    println!("tmux server before: {}", memory(server_pid));

    let line = b"let total = items.iter().map(|i| i.size).sum::<u64>(); // text\r";
    let mut typed = 0;
    let texts = [
        ("text", line.repeat((1 << 20) / line.len())),
        ("bytes", vec![7; 1 << 20]),
    ];
    for (name, data) in texts {
        let start = Instant::now();
        send(&stream, &data).await;
        typed += data.len() as u64;
        let mut echoes = Vec::new();
        while std::fs::metadata(&file).unwrap().len() < typed {
            let sent = Instant::now();
            send(&other, b"k").await;
            next(&mut other).await;
            echoes.push(sent.elapsed());
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        println!("1 MiB of {name} typed in {:?}", start.elapsed());
        report("  another pane meanwhile", echoes);
        println!("  tmux server: {}", memory(server_pid));
    }
    let start = Instant::now();
    for _ in 0..20_000 {
        send(&stream, b"k").await;
        typed += 1;
        while std::fs::metadata(&file).unwrap().len() < typed {
            tokio::task::yield_now().await;
        }
    }
    println!(
        "20000 single keys in {:?}, tmux server: {}",
        start.elapsed(),
        memory(server_pid)
    );
    let start = Instant::now();
    for _ in 0..3000 {
        stream
            .input
            .send(deskroost_proto::PaneInput::Resync)
            .await
            .unwrap();
        while !matches!(
            next(&mut stream).await,
            deskroost_proto::PaneEvent::Snapshot { .. }
        ) {}
    }
    println!(
        "3000 new screens in {:?}, tmux server: {}",
        start.elapsed(),
        memory(server_pid)
    );
}
