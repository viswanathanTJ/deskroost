//! Process list. A scan costs a few system calls per process, so it runs only when needed.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use deskroost_proto::Process;

use crate::apps;

/// A pid can be reused, so a process is its pid plus its start time.
type Key = (u32, u64);

#[derive(Debug, PartialEq)]
pub struct Stat<'a> {
    pub comm: &'a [u8],
    /// Ended, and only its parent has not taken note yet. Nothing of it runs or uses memory.
    pub ended: bool,
    pub ppid: u32,
    pub kernel: bool,
    ticks: u64,
    pub start: u64,
    rss_pages: u64,
}

pub fn parse_stat(raw: &[u8]) -> Option<Stat<'_>> {
    const PF_KTHREAD: u64 = 0x0020_0000;
    // The name can itself contain spaces and parentheses.
    let open = raw.iter().position(|b| *b == b'(')?;
    let close = raw.iter().rposition(|b| *b == b')')?;
    let comm = raw.get(open + 1..close)?;
    let rest = std::str::from_utf8(&raw[close + 1..]).ok()?;
    let mut fields = rest.split_ascii_whitespace();
    let state = fields.next()?;
    let ppid = fields.next()?.parse().ok()?;
    let flags: u64 = fields.nth(4)?.parse().ok()?;
    let user: u64 = fields.nth(4)?.parse().ok()?;
    let system: u64 = fields.next()?.parse().ok()?;
    // The first thread can end before the others.
    let threads: u64 = fields.nth(4)?.parse().ok()?;
    let start = fields.nth(1)?.parse().ok()?;
    let rss_pages = fields.nth(1)?.parse().unwrap_or(0);
    Some(Stat {
        comm,
        ended: matches!(state, "Z" | "X") && threads <= 1,
        ppid,
        kernel: flags & PF_KTHREAD != 0,
        ticks: user + system,
        start,
        rss_pages,
    })
}

fn parse_io(text: &str) -> Option<(u64, u64)> {
    let field = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name)?.trim().parse::<u64>().ok())
    };
    Some((field("read_bytes:")?, field("write_bytes:")?))
}

#[derive(Clone, Copy, Default)]
struct Counters {
    ticks: u64,
    io: Option<(u64, u64)>,
}

struct Baseline {
    taken: Instant,
    counters: HashMap<Key, Counters>,
}

/// What rarely changes for a process, so it is looked up once.
struct Known {
    start: u64,
    comm: Vec<u8>,
    name: String,
    app: String,
    user: Arc<str>,
    io_readable: bool,
}

struct User {
    name: Arc<str>,
    /// Set when the system did not know the user. A directory service may answer later.
    failed: Option<Instant>,
}

const ASK_AGAIN_AFTER: Duration = Duration::from_secs(600);

/// Rates are averages since the previous scan of the same purpose. Sharing one baseline would make
/// the stored minute describe only the last few seconds while somebody watches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Live,
    Minute,
}

pub struct Scanner {
    proc_root: PathBuf,
    ticks_per_second: f64,
    page_size: u64,
    known: HashMap<u32, Known>,
    users: HashMap<u32, User>,
    live: Option<Baseline>,
    minute: Option<Baseline>,
    buffer: Vec<u8>,
}

impl Scanner {
    pub fn new(proc_root: PathBuf) -> Self {
        // SAFETY: sysconf has no preconditions.
        let (hz, page) = unsafe {
            (
                libc::sysconf(libc::_SC_CLK_TCK),
                libc::sysconf(libc::_SC_PAGESIZE),
            )
        };
        Self {
            proc_root,
            ticks_per_second: hz.max(1) as f64,
            page_size: page.max(1) as u64,
            known: HashMap::new(),
            users: HashMap::new(),
            live: None,
            minute: None,
            buffer: Vec::with_capacity(4096),
        }
    }

    pub fn live_baseline(&self) -> Option<Instant> {
        self.live.as_ref().map(|b| b.taken)
    }

    /// `None` when there was no earlier scan to compare with. The scan then becomes that baseline.
    pub fn scan(&mut self, purpose: Purpose, now: Instant) -> io::Result<Option<Vec<Process>>> {
        let previous = match purpose {
            Purpose::Live => self.live.take(),
            Purpose::Minute => self.minute.take(),
        };
        let mut counters = HashMap::with_capacity(self.known.len());
        let mut list = Vec::with_capacity(self.known.len());
        for entry in std::fs::read_dir(&self.proc_root)? {
            let name = entry?.file_name();
            let Some(pid) = name.to_str().and_then(|n| n.parse::<u32>().ok()) else {
                continue;
            };
            // A process that ends during the scan is simply not listed.
            if let Some((process, count)) = self.read_process(pid, purpose) {
                counters.insert((pid, process.start_ticks), count);
                list.push(process);
            }
        }
        self.known
            .retain(|pid, k| counters.contains_key(&(*pid, k.start)));
        let result = previous.map(|p| {
            let seconds = now.saturating_duration_since(p.taken).as_secs_f64();
            for process in &mut list {
                let key = (process.pid, process.start_ticks);
                self.fill_rates(process, p.counters.get(&key), counters[&key], seconds);
            }
            list
        });
        let baseline = Some(Baseline {
            taken: now,
            counters,
        });
        match purpose {
            Purpose::Live => self.live = baseline,
            Purpose::Minute => self.minute = baseline,
        }
        Ok(result)
    }

    fn fill_rates(&self, p: &mut Process, old: Option<&Counters>, new: Counters, seconds: f64) {
        if seconds <= 0.0 {
            return;
        }
        // Absent from a full scan means it started since, so all its use falls in this interval.
        let old = old.copied().unwrap_or(Counters {
            ticks: 0,
            io: Some((0, 0)),
        });
        let ticks = new.ticks.saturating_sub(old.ticks) as f64;
        p.cpu_percent = (ticks / self.ticks_per_second / seconds * 100.0) as f32;
        if let (Some(old), Some(new)) = (old.io, new.io) {
            let rate =
                |old: u64, new: u64| new.checked_sub(old).map(|d| (d as f64 / seconds) as u64);
            p.read_bps = rate(old.0, new.0);
            p.write_bps = rate(old.1, new.1);
        }
    }

    fn read_file(&mut self, pid: u32, file: &str, limit: u64) -> io::Result<()> {
        self.buffer.clear();
        File::open(self.proc_root.join(format!("{pid}/{file}")))?
            .take(limit)
            .read_to_end(&mut self.buffer)?;
        Ok(())
    }

    fn read_process(&mut self, pid: u32, purpose: Purpose) -> Option<(Process, Counters)> {
        self.read_file(pid, "stat", 4096).ok()?;
        let buffer = std::mem::take(&mut self.buffer);
        let result = parse_stat(&buffer).filter(|s| !s.ended).and_then(|stat| {
            // Programs replace themselves, and move between cgroups, under the same pid and start.
            let current = self
                .known
                .get(&pid)
                .is_some_and(|k| k.start == stat.start && k.comm == stat.comm);
            if !current || (purpose == Purpose::Minute && !stat.kernel) {
                let known = self.identify(pid, &stat)?;
                self.known.insert(pid, known);
            }
            Some((
                stat.ppid,
                stat.start,
                stat.ticks,
                stat.rss_pages * self.page_size,
            ))
        });
        self.buffer = buffer;
        let (ppid, start_ticks, ticks, rss_bytes) = result?;

        let mut io = None;
        if self.known.get(&pid)?.io_readable {
            match self.read_file(pid, "io", 4096) {
                Ok(()) => io = parse_io(&String::from_utf8_lossy(&self.buffer)),
                Err(_) => self.known.get_mut(&pid)?.io_readable = false,
            }
        }
        let known = self.known.get(&pid)?;
        Some((
            Process {
                pid,
                ppid,
                start_ticks,
                name: known.name.clone(),
                app: known.app.clone(),
                user: known.user.to_string(),
                cpu_percent: 0.0,
                rss_bytes,
                read_bps: None,
                write_bps: None,
            },
            Counters { ticks, io },
        ))
    }

    fn identify(&mut self, pid: u32, stat: &Stat<'_>) -> Option<Known> {
        let dir = self.proc_root.join(pid.to_string());
        let uid = std::fs::metadata(&dir).ok()?.uid();
        let user = self.user(uid);
        let comm = String::from_utf8_lossy(stat.comm).into_owned();
        let (name, app) = if stat.kernel {
            (comm, "kernel".to_owned())
        } else {
            let exe = std::fs::read_link(dir.join("exe")).ok();
            let exe = exe.as_ref().map(|e| e.to_string_lossy());
            let program = apps::program(&comm, exe.as_deref());
            let app = self
                .read_file(pid, "cgroup", 4096)
                .ok()
                .and_then(|()| apps::from_cgroup(&String::from_utf8_lossy(&self.buffer)))
                .unwrap_or_else(|| self.program_group(pid, program));
            // The kernel cuts names at 15 bytes, and Node names its main thread "MainThread".
            let cut = comm.len() == 15 && program.starts_with(&comm);
            let name = if cut || comm.ends_with("MainThread") {
                program.to_owned()
            } else {
                comm.clone()
            };
            (name, app)
        };
        Some(Known {
            start: stat.start,
            comm: stat.comm.to_vec(),
            name,
            app,
            user,
            io_readable: !stat.kernel,
        })
    }

    fn program_group(&mut self, pid: u32, program: &str) -> String {
        if !apps::is_interpreter(program) || self.read_file(pid, "cmdline", 8192).is_err() {
            return program.to_owned();
        }
        let line = String::from_utf8_lossy(&self.buffer);
        let args: Vec<&str> = line.trim_end_matches('\0').split('\0').collect();
        apps::from_command_line(program, if line.is_empty() { &[] } else { &args })
    }

    fn user(&mut self, uid: u32) -> Arc<str> {
        if let Some(user) = self.users.get(&uid)
            && user.failed.is_none_or(|t| t.elapsed() < ASK_AGAIN_AFTER)
        {
            return user.name.clone();
        }
        let found = user_name(uid);
        let user = User {
            failed: found.is_none().then(Instant::now),
            name: found.unwrap_or_else(|| uid.to_string()).into(),
        };
        let name = user.name.clone();
        self.users.insert(uid, user);
        name
    }
}

/// Asks the system, not /etc/passwd alone, so that accounts from a company directory work.
fn user_name(uid: u32) -> Option<String> {
    let mut buffer = vec![0u8; 1024];
    loop {
        let mut entry = std::mem::MaybeUninit::<libc::passwd>::uninit();
        let mut found = std::ptr::null_mut();
        // SAFETY: every pointer is valid for the call and the length matches the buffer.
        let code = unsafe {
            libc::getpwuid_r(
                uid,
                entry.as_mut_ptr(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut found,
            )
        };
        if code == libc::ERANGE && buffer.len() < 1 << 20 {
            buffer.resize(buffer.len() * 4, 0);
            continue;
        }
        if code != 0 || found.is_null() {
            return None;
        }
        // SAFETY: success fills the entry, and pw_name points into `buffer`, which is still alive.
        let name = unsafe { std::ffi::CStr::from_ptr((*found).pw_name) };
        return Some(name.to_string_lossy().into_owned());
    }
}

/// The largest by memory and the largest by CPU, each process once.
pub fn top(mut all: Vec<Process>, count: usize) -> Vec<Process> {
    all.sort_by(|a, b| b.cpu_percent.total_cmp(&a.cpu_percent));
    let busiest: Vec<Key> = all
        .iter()
        .take(count)
        .filter(|p| p.cpu_percent > 0.0)
        .map(|p| (p.pid, p.start_ticks))
        .collect();
    all.sort_by_key(|p| std::cmp::Reverse(p.rss_bytes));
    let mut index = 0;
    all.retain(|p| {
        index += 1;
        (index <= count && p.rss_bytes > 0) || busiest.contains(&(p.pid, p.start_ticks))
    });
    all
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::files::testing::Tree;

    fn stat(pid: u32, comm: &str, flags: u64, ticks: u64, start: u64, rss: u64) -> String {
        format!(
            "{pid} ({comm}) S 1 1 1 0 -1 {flags} 0 0 0 0 {ticks} 0 9 9 20 0 1 0 {start} 1000 {rss} 0 0\n"
        )
    }

    fn add(t: &Tree, pid: u32, comm: &str, exe: &str, ticks: u64, start: u64) {
        t.file(&format!("{pid}/stat"), stat(pid, comm, 0, ticks, start, 10));
        t.link(&format!("{pid}/exe"), exe);
        t.file(&format!("{pid}/cgroup"), "0::/system.slice/x.service\n");
    }

    fn find(list: &[Process], pid: u32) -> &Process {
        list.iter().find(|p| p.pid == pid).unwrap()
    }

    #[test]
    fn stat_with_awkward_names() {
        let line = stat(7, "a) b (c", 0x20_0000, 5, 99, 3);
        let s = parse_stat(line.as_bytes()).unwrap();
        assert_eq!((s.comm, s.ppid, s.kernel), (&b"a) b (c"[..], 1, true));
        assert_eq!((s.ticks, s.start, s.rss_pages), (5, 99, 3));
        assert!(!s.ended);
        assert!(
            parse_stat(line.replace(") S 1", ") Z 1").as_bytes())
                .unwrap()
                .ended
        );
        let others_run = line
            .replace(") S 1", ") Z 1")
            .replace(" 20 0 1 0 99", " 20 0 3 0 99");
        assert!(!parse_stat(others_run.as_bytes()).unwrap().ended);
        assert!(parse_stat(b"7 (x").is_none());
        assert!(parse_stat(b"7 (x) S 1").is_none());
        assert!(parse_stat(b"").is_none());
    }

    #[test]
    fn rates_need_two_scans_and_the_same_process() {
        let t = Tree::new();
        let hz = Scanner::new(t.path().into()).ticks_per_second as u64;
        add(&t, 10, "steady", "/bin/steady", 100, 5);
        t.file("10/io", "rchar: 1\nread_bytes: 1000\nwrite_bytes: 50\n");
        add(&t, 11, "reused", "/bin/reused", 1_000_000, 6);
        t.file("loadavg", "not a process");
        let mut s = Scanner::new(t.path().into());
        let start = Instant::now();
        assert!(s.scan(Purpose::Live, start).unwrap().is_none());

        // Two seconds later: one full core, one pid taken over by a new process, one new process.
        add(&t, 10, "steady", "/bin/steady", 100 + 2 * hz, 5);
        t.file("10/io", "rchar: 1\nread_bytes: 5000\nwrite_bytes: 40\n");
        add(&t, 11, "newcomer", "/bin/newcomer", hz, 900);
        add(&t, 12, "short", "/bin/short", hz / 2, 901);
        let list = s
            .scan(Purpose::Live, start + Duration::from_secs(2))
            .unwrap()
            .unwrap();
        assert_eq!(list.len(), 3);
        let steady = find(&list, 10);
        assert_eq!(steady.cpu_percent, 100.0);
        assert_eq!((steady.read_bps, steady.write_bps), (Some(2000), None));
        let reused = find(&list, 11);
        assert_eq!(
            (reused.cpu_percent, reused.app.as_str()),
            (50.0, "newcomer")
        );
        assert_eq!(reused.read_bps, None);
        assert_eq!(find(&list, 12).cpu_percent, 25.0);
    }

    #[test]
    fn live_scans_do_not_shorten_the_minute() {
        let t = Tree::new();
        let hz = Scanner::new(t.path().into()).ticks_per_second as u64;
        let mut s = Scanner::new(t.path().into());
        let start = Instant::now();
        add(&t, 10, "x", "/bin/x", 0, 5);
        s.scan(Purpose::Minute, start).unwrap();
        s.scan(Purpose::Live, start).unwrap();
        add(&t, 10, "x", "/bin/x", 30 * hz, 5);
        s.scan(Purpose::Live, start + Duration::from_secs(58))
            .unwrap();
        let end = start + Duration::from_secs(60);
        let live = s.scan(Purpose::Live, end).unwrap().unwrap();
        let minute = s.scan(Purpose::Minute, end).unwrap().unwrap();
        assert_eq!(live[0].cpu_percent, 0.0);
        assert_eq!(minute[0].cpu_percent, 50.0);
    }

    #[test]
    fn a_program_that_replaces_itself_is_regrouped() {
        let t = Tree::new();
        let mut s = Scanner::new(t.path().into());
        let now = Instant::now();
        add(&t, 10, "launcher", "/bin/launcher", 0, 5);
        s.scan(Purpose::Live, now).unwrap();
        add(&t, 10, "node", "/opt/node/bin/node", 0, 5);
        t.file(
            "10/cmdline",
            "node\0/w/node_modules/vite/bin/vite.js\0--key=hidden\0",
        );
        let list = s
            .scan(Purpose::Live, now + Duration::from_secs(1))
            .unwrap()
            .unwrap();
        assert_eq!(list[0].app, "node: vite");
        // Moved into an app scope later, with the same name: found by the minute scan.
        t.file(
            "10/cgroup",
            "0::/app.slice/app-org.example.Studio-1.scope\n",
        );
        s.scan(Purpose::Minute, now).unwrap();
        let list = s
            .scan(Purpose::Live, now + Duration::from_secs(2))
            .unwrap()
            .unwrap();
        assert_eq!(list[0].app, "studio");
    }

    #[test]
    fn unreadable_details_fall_back() {
        let t = Tree::new();
        t.file("10/stat", stat(10, "rootd", 0, 0, 5, 1));
        t.file("11/stat", stat(11, "kworker/1:2", 0x20_0000, 0, 5, 0));
        let mut s = Scanner::new(t.path().into());
        let now = Instant::now();
        s.scan(Purpose::Live, now).unwrap();
        let list = s
            .scan(Purpose::Live, now + Duration::from_secs(1))
            .unwrap()
            .unwrap();
        assert_eq!(find(&list, 10).app, "rootd");
        assert_eq!(find(&list, 10).read_bps, None);
        assert_eq!(find(&list, 11).app, "kernel");
    }

    #[test]
    fn top_takes_both_kinds_once() {
        let p = |pid: u32, cpu: f32, rss: u64| Process {
            pid,
            ppid: 1,
            start_ticks: 1,
            name: String::new(),
            app: String::new(),
            user: String::new(),
            cpu_percent: cpu,
            rss_bytes: rss,
            read_bps: None,
            write_bps: None,
        };
        let all = vec![
            p(1, 0.0, 5),
            p(2, 90.0, 1),
            p(3, 10.0, 100),
            p(4, 0.0, 50),
            p(5, 1.0, 2),
        ];
        let pids: Vec<_> = top(all, 2).iter().map(|p| p.pid).collect();
        assert_eq!(pids, [3, 4, 2]);
        let mostly_idle = vec![p(1, 0.0, 9), p(2, 1.0, 1), p(3, 0.0, 8)];
        let pids: Vec<_> = top(mostly_idle, 2).iter().map(|p| p.pid).collect();
        assert_eq!(pids, [1, 3, 2]);
        assert!(top(vec![p(1, 0.0, 0)], 2).is_empty());
        assert!(top(vec![], 2).is_empty());
    }
}
