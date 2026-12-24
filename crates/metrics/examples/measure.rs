//! Shows readings and what the collector itself costs.
//!
//! `measure <idle|watched|apps> <seconds> <db>`; `apps` also asks for the process list every 2 s.

use std::time::{Duration, Instant};

use deskroost_metrics::{Metrics, MetricsConfig};

fn cpu_seconds() -> f64 {
    let mut u = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: `u` is valid for writing, and all-zero is a valid value if the call fails.
    let u = unsafe {
        libc::getrusage(libc::RUSAGE_SELF, u.as_mut_ptr());
        u.assume_init()
    };
    let secs = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    secs(u.ru_utime) + secs(u.ru_stime)
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let mode = args.next().unwrap_or_else(|| "watched".into());
    let seconds: u64 = args.next().map_or(Ok(10), |s| s.parse())?;
    let db = args.next().unwrap_or_else(|| "metrics.db".into());

    let start = Instant::now();
    let metrics = Metrics::start(MetricsConfig::new(db))?;
    println!("start took {:?}", start.elapsed());
    metrics.set_watched(mode != "idle");
    let (began, cpu) = (Instant::now(), cpu_seconds());
    let mut lists = 0;
    while began.elapsed() < Duration::from_secs(seconds) {
        std::thread::sleep(Duration::from_secs(2));
        if mode == "apps" {
            lists += usize::from(!metrics.processes()?.is_empty());
        }
    }
    let percent = (cpu_seconds() - cpu) * 100.0 / began.elapsed().as_secs_f64();
    let status = std::fs::read_to_string("/proc/self/status")?;
    println!("{mode}: {percent:.3}% of one core, {lists} process lists");
    for line in status.lines() {
        if ["VmHWM", "VmRSS", "RssAnon", "Threads"]
            .iter()
            .any(|f| line.starts_with(f))
        {
            println!("{line}");
        }
    }
    println!("{:#?}", metrics.latest());

    let start = Instant::now();
    let mut list = metrics.processes()?;
    println!("process list of {} took {:?}", list.len(), start.elapsed());
    let mut apps = std::collections::BTreeMap::<String, (u32, f32, u64)>::new();
    for p in &list {
        let a = apps.entry(p.app.clone()).or_default();
        *a = (a.0 + 1, a.1 + p.cpu_percent, a.2 + p.rss_bytes);
    }
    let mut apps: Vec<_> = apps.into_iter().collect();
    apps.sort_by_key(|a| std::cmp::Reverse(a.1.2));
    for (name, (count, cpu, rss)) in apps.iter().take(25) {
        println!("{name:32} {count:4} {cpu:6.1}% {:6} MB", rss >> 20);
    }
    list.sort_by(|a, b| b.cpu_percent.total_cmp(&a.cpu_percent));
    for p in list.iter().take(5) {
        println!("{p:?}");
    }
    Ok(())
}
