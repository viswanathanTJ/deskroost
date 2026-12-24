//! Runs against the real /proc and /sys of this PC.
#![allow(clippy::unwrap_used)]

use std::process::{Child, Command};
use std::time::{Duration, Instant};

use deskroost_metrics::{Metrics, MetricsConfig};
use deskroost_proto::Resolution;

struct Burner(Child);

impl Burner {
    fn start() -> Self {
        Self(
            Command::new("sh")
                .args(["-c", "while :; do :; done"])
                .spawn()
                .unwrap(),
        )
    }
}

impl Drop for Burner {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn meminfo(field: &str) -> u64 {
    let text = std::fs::read_to_string("/proc/meminfo").unwrap();
    let line = text.lines().find(|l| l.starts_with(field)).unwrap();
    let kib: u64 = line.split_whitespace().nth(1).unwrap().parse().unwrap();
    kib * 1024
}

fn config(dir: &tempfile::TempDir) -> MetricsConfig {
    MetricsConfig::new(dir.path().join("metrics.db"))
}

#[test]
fn memory_and_drives_match_the_kernel() {
    let dir = tempfile::tempdir().unwrap();
    let m = Metrics::start(config(&dir)).unwrap();
    let s = m.latest();
    assert_eq!(s.mem_total, meminfo("MemTotal:"));
    assert_eq!(s.swap_total, meminfo("SwapTotal:"));
    let difference = s.mem_available.abs_diff(meminfo("MemAvailable:"));
    assert!(difference < s.mem_total / 20, "{difference}");
    assert_eq!(s.cpu_percent, None);

    assert!(s.drives.iter().any(|d| d.mount == "/"));
    let devices: std::collections::HashSet<_> = s.drives.iter().map(|d| &d.device).collect();
    assert_eq!(devices.len(), s.drives.len());
    for d in &s.drives {
        let path = std::ffi::CString::new(d.mount.clone()).unwrap();
        let mut st = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        // SAFETY: both pointers are valid, and `st` is read only after success.
        let st = unsafe {
            assert_eq!(libc::statvfs(path.as_ptr(), st.as_mut_ptr()), 0);
            st.assume_init()
        };
        assert_eq!(d.total, st.f_blocks * st.f_frsize);
        let difference = d.available.abs_diff(st.f_bavail * st.f_frsize);
        assert!(difference <= d.total / 100, "{}: {difference}", d.mount);
    }
}

#[test]
fn a_cpu_burner_shows_as_one_full_core() {
    let dir = tempfile::tempdir().unwrap();
    let m = Metrics::start(config(&dir)).unwrap();
    let burner = Burner::start();
    let pid = burner.0.id();
    m.processes().unwrap();
    std::thread::sleep(Duration::from_millis(2500));
    let list = m.processes().unwrap();
    let p = list.iter().find(|p| p.pid == pid).unwrap();
    assert!((70.0..=105.0).contains(&p.cpu_percent), "{}", p.cpu_percent);
    assert_eq!(p.ppid, std::process::id());
    assert!(p.rss_bytes > 0);
    assert_eq!(p.write_bps, Some(0));
    let id = Command::new("id").arg("-un").output().unwrap();
    assert_eq!(p.user, String::from_utf8(id.stdout).unwrap().trim());
}

#[test]
fn watching_speeds_up_at_once_and_history_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = config(&dir);
    c.live_interval = Duration::from_millis(500);
    c.idle_interval = Duration::from_secs(60);
    let m = Metrics::start(c.clone()).unwrap();
    let first = m.latest();
    let mut watch = m.watch();
    m.set_watched(true);
    let start = Instant::now();
    let mut seen = 0;
    while seen < 3 {
        assert!(start.elapsed() < Duration::from_secs(20), "{seen} samples");
        if watch.has_changed().unwrap() {
            seen += 1;
            assert!(watch.borrow_and_update().cpu_percent.is_some());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    m.set_watched(false);
    let last = m.latest();
    drop(m);

    let m = Metrics::start(c).unwrap();
    let page = m.history(first.at, m.latest().at).unwrap();
    assert_eq!(page.resolution, Resolution::Raw);
    let times: Vec<_> = page.samples.iter().map(|s| s.at).collect();
    assert!(times.contains(&first.at) && times.contains(&last.at));
    assert!(times.contains(&m.latest().at));
    assert_eq!(m.processes_at(first.at).unwrap().0, None);
}

#[test]
fn bad_settings_and_places_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = config(&dir);
    c.live_interval = Duration::ZERO;
    assert!(Metrics::start(c).is_err());
    let mut c = config(&dir);
    c.proc_root = dir.path().join("nothing");
    assert!(Metrics::start(c).is_err());
    let mut c = config(&dir);
    c.db_path = "/proc/no/metrics.db".into();
    assert!(Metrics::start(c).is_err());
}
