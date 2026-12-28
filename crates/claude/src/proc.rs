//! Reading `/proc`: which processes are Claude Code chats, and what they use.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Subcommands that manage Claude Code instead of holding a chat.
const NOT_CHATS: &[&str] = &[
    "agents",
    "attach",
    "auth",
    "auto-mode",
    "config",
    "daemon",
    "doctor",
    "gateway",
    "install",
    "kill",
    "logs",
    "mcp",
    "plugin",
    "plugins",
    "purge",
    "remote-control",
    "respawn",
    "rm",
    "self-hosted-agent-proxy",
    "self-hosted-runner",
    "setup-token",
    "stop",
    "ultrareview",
    "update",
    "upgrade",
];

/// The same pid and start time can come back after a reboot, and report files outlive one.
static BOOT: LazyLock<String> = LazyLock::new(|| {
    fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|s| s.chars().take(8).collect())
        .unwrap_or_else(|_| "noboot".into())
});

#[derive(Debug, Clone)]
pub struct Stat {
    pub pid: u32,
    pub ppid: u32,
    pub tty: i32,
    pub start: u64,
    pub comm: String,
}

pub fn stat(pid: u32) -> Option<Stat> {
    let raw = fs::read(format!("/proc/{pid}/stat")).ok()?;
    parse_stat(pid, &String::from_utf8_lossy(&raw))
}

fn parse_stat(pid: u32, raw: &str) -> Option<Stat> {
    // The name may itself contain spaces and brackets.
    let (head, tail) = raw.rsplit_once(')')?;
    let comm = head.split_once('(')?.1.to_owned();
    let f: Vec<&str> = tail.split_whitespace().collect();
    if matches!(*f.first()?, "Z" | "X") {
        return None;
    }
    Some(Stat {
        pid,
        ppid: f.get(1)?.parse().ok()?,
        tty: f.get(4)?.parse().ok()?,
        start: f.get(19)?.parse().ok()?,
        comm,
    })
}

/// A process running the Claude Code program, whether or not it is a chat.
#[derive(Debug, Clone)]
pub struct Claude {
    pub stat: Stat,
    pub args: Vec<String>,
    pub home: Option<PathBuf>,
    pub config_dir: Option<PathBuf>,
    pub env_pane: Option<String>,
}

impl Claude {
    pub fn key(&self) -> String {
        key(self.stat.pid, self.stat.start)
    }

    /// What stands before a `--`, without the program.
    fn options(&self) -> impl Iterator<Item = &str> {
        let args = self.args.iter().skip(1).map(String::as_str);
        args.take_while(|a| *a != "--")
    }

    /// Claude Code starts one ahead of time. When a chat goes on in the background, it becomes that chat and keeps
    /// this command line.
    pub fn is_spare(&self) -> bool {
        self.options().any(|a| a == "--bg-spare")
    }

    /// The chat in the background, by its short id or name, that `claude attach` shows in this terminal.
    fn attached_to(&self) -> Option<&str> {
        let mut args = self.options();
        (args.next() == Some("attach")).then(|| args.next())?
    }

    fn is_chat(&self) -> bool {
        let args = self.args.get(1..).unwrap_or_default();
        let helper = args
            .first()
            .is_some_and(|a| NOT_CHATS.contains(&a.as_str()));
        let hidden = self.options().any(|a| {
            matches!(a, "-p" | "--print" | "--version" | "--help")
                || [
                    "--type=",
                    "--bg-",
                    "--chrome-native-host",
                    "--claude-in-chrome-mcp",
                ]
                .iter()
                .any(|p| a.starts_with(p))
        });
        self.stat.tty != 0 && (self.is_spare() || !helper && !hidden)
    }

    pub fn cwd(&self) -> Option<String> {
        let p = fs::read_link(format!("/proc/{}/cwd", self.stat.pid)).ok()?;
        Some(p.to_string_lossy().into_owned())
    }
}

pub fn key(pid: u32, start: u64) -> String {
    format!("{}-{pid}-{start}", *BOOT)
}

/// Whether the process a report was written for still runs.
pub fn key_alive(k: &str) -> bool {
    let mut parts = k.rsplitn(3, '-');
    let start = parts.next().and_then(|s| s.parse::<u64>().ok());
    let pid = parts.next().and_then(|s| s.parse::<u32>().ok());
    match (pid, start, parts.next()) {
        (Some(pid), Some(start), Some(boot)) => {
            boot == *BOOT && stat(pid).is_some_and(|s| s.start == start)
        }
        _ => false,
    }
}

fn claude(st: &Stat) -> Option<Claude> {
    // Started by full path, the program is named after its version, such as `2.1.0`.
    let versioned = st.comm.starts_with(|c: char| c.is_ascii_digit());
    if st.comm != "claude" && !versioned {
        return None;
    }
    let dir = PathBuf::from(format!("/proc/{}", st.pid));
    if fs::metadata(&dir).ok()?.uid() != fs::metadata("/proc/self").ok()?.uid() {
        return None;
    }
    let exe = fs::read_link(dir.join("exe")).ok()?;
    if exe.components().any(|c| c.as_os_str() == "claude-desktop")
        || (versioned && !exe.parent()?.ends_with("claude/versions"))
    {
        return None;
    }
    let args: Vec<String> = split_nul(&fs::read(dir.join("cmdline")).ok()?)
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect();
    // The bundled search tools run from the same file under another name, and a wrapper script
    // called `claude` runs as its interpreter.
    let name = Path::new(args.first()?).file_name()?.to_str()?;
    if name != "claude" && name != st.comm && !name.starts_with("claude bg-") {
        return None;
    }
    let env = fs::read(dir.join("environ")).ok()?;
    if env.is_empty() {
        return None;
    }
    let var = |name: &str| {
        split_nul(&env)
            .find_map(|e| e.strip_prefix(name.as_bytes())?.strip_prefix(b"="))
            .filter(|v| !v.is_empty())
            .map(|v| OsString::from_vec(v.to_vec()))
    };
    let found = Claude {
        home: var("HOME").map(PathBuf::from),
        config_dir: var("CLAUDE_CONFIG_DIR").and_then(|d| {
            let cwd = fs::read_link(dir.join("cwd")).ok()?;
            Some(cwd.join(d))
        }),
        env_pane: var("TMUX_PANE").and_then(|p| p.into_string().ok()),
        stat: st.clone(),
        args,
    };
    // The pid may have been reused while its files were read.
    (stat(st.pid)?.start == st.start).then_some(found)
}

fn split_nul(raw: &[u8]) -> impl Iterator<Item = &[u8]> {
    raw.strip_suffix(b"\0").unwrap_or(raw).split(|b| *b == 0)
}

/// A child between fork and exec still looks exactly like its parent.
fn is_fork_copy(c: &Claude) -> bool {
    stat(c.stat.ppid)
        .and_then(|p| claude(&p))
        .is_some_and(|p| p.args == c.args && p.stat.tty == c.stat.tty)
}

/// The Claude Code process this one was started by, through any shells in between.
pub fn claude_ancestor() -> Option<Claude> {
    let mut pid = std::os::unix::process::parent_id();
    for _ in 0..16 {
        let st = stat(pid)?;
        if let Some(c) = claude(&st).filter(|c| !is_fork_copy(c)) {
            return Some(c);
        }
        pid = st.ppid;
    }
    None
}

/// False for a program that was sent to the background with Ctrl+Z.
pub fn in_front(pid: u32) -> bool {
    let fields = fs::read_to_string(format!("/proc/{pid}/stat")).ok();
    let after = fields.as_deref().and_then(|s| s.rsplit_once(") "));
    let f: Vec<&str> = after.map_or(vec![], |(_, f)| f.split(' ').collect());
    // Its process group, and the one that has the terminal.
    f.len() > 5 && f[2] == f[5]
}

#[derive(Debug, Default)]
pub struct Scan {
    pub chats: Vec<Claude>,
    /// Those that only show a chat which runs in the background.
    pub attached: Vec<Claude>,
    all: HashMap<u32, Stat>,
}

impl Scan {
    /// Processes with another `HOME` belong to another setup and are left out.
    pub fn new(home: &Path) -> std::io::Result<Self> {
        let mut all = HashMap::new();
        for entry in fs::read_dir("/proc")?.flatten() {
            let pid = entry.file_name().to_str().and_then(|n| n.parse().ok());
            if let Some(st) = pid.and_then(stat) {
                all.insert(st.pid, st);
            }
        }
        let (mut chats, others): (Vec<Claude>, Vec<Claude>) = all
            .values()
            .filter_map(claude)
            .filter(|c| (c.is_chat() || c.attached_to().is_some()) && !is_fork_copy(c))
            .filter(|c| {
                c.home
                    .as_ref()
                    .is_none_or(|h| fs::canonicalize(h).is_ok_and(|h| h == home))
            })
            .partition(Claude::is_chat);
        chats.sort_by_key(|c| (c.stat.start, c.stat.pid));
        let attached = others.into_iter().filter(|c| in_front(c.stat.pid));
        Ok(Self {
            chats,
            attached: attached.collect(),
            all,
        })
    }

    /// The program that shows the chat `job`, which runs in the background, in a terminal.
    pub fn viewer(&self, job: &str, name: Option<&str>) -> Option<&Claude> {
        let shows = |c: &&Claude| {
            c.attached_to()
                .is_some_and(|to| to == job || Some(to) == name)
        };
        self.attached.iter().find(shows)
    }

    /// The process itself, then its parents.
    pub fn line(&self, pid: u32) -> Vec<u32> {
        let mut out = vec![pid];
        while let Some(st) = out.last().and_then(|p| self.all.get(p)) {
            if st.ppid == 0 || out.contains(&st.ppid) {
                break;
            }
            out.push(st.ppid);
        }
        out
    }

    pub fn tty(&self, pid: u32) -> Option<i32> {
        self.all.get(&pid).map(|s| s.tty).filter(|t| *t != 0)
    }

    pub fn memory_with_children(&self, root: u32) -> u64 {
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for st in self.all.values() {
            children.entry(st.ppid).or_default().push(st.pid);
        }
        // The chats in the background belong to a service, which the first of them starts.
        let other = |pid: &u32| self.chats.iter().any(|c| c.stat.pid == *pid);
        let mut todo = vec![root];
        let mut total = 0;
        while let Some(pid) = todo.pop() {
            total += memory(pid);
            let more = children.remove(&pid).unwrap_or_default();
            todo.extend(more.into_iter().filter(|p| !other(p)));
        }
        total
    }
}

fn memory(pid: u32) -> u64 {
    let field = |file: &str, name: &str| {
        let raw = fs::read_to_string(format!("/proc/{pid}/{file}")).ok()?;
        let line = raw.lines().find_map(|l| l.strip_prefix(name))?;
        line.split_whitespace().next()?.parse::<u64>().ok()
    };
    field("smaps_rollup", "Pss:")
        .or_else(|| field("status", "VmRSS:"))
        .unwrap_or(0)
        * 1024
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn with_args(tty: i32, args: &[&str]) -> bool {
        Claude {
            stat: Stat {
                pid: 1,
                ppid: 1,
                tty,
                start: 1,
                comm: "claude".into(),
            },
            args: args.iter().map(|s| s.to_string()).collect(),
            home: None,
            config_dir: None,
            env_pane: None,
        }
        .is_chat()
    }

    #[test]
    fn names_with_brackets_are_parsed() {
        let mut raw = String::from("7 (a) b (c)) S 3 7 7 34816 7");
        raw.push_str(&" 0".repeat(13));
        raw.push_str(" 991 0 0");
        let st = parse_stat(7, &raw).unwrap();
        assert_eq!(
            (st.comm.as_str(), st.ppid, st.tty, st.start),
            ("a) b (c)", 3, 34816, 991)
        );
        assert!(parse_stat(7, &raw.replace(") S ", ") Z ")).is_none());
        assert!(parse_stat(7, "7 (claude").is_none());
    }

    #[test]
    fn only_interactive_programs_are_chats() {
        assert!(with_args(5, &["claude"]));
        assert!(with_args(5, &["claude", "--resume", "x"]));
        assert!(with_args(5, &["claude", "--", "-p"]));
        assert!(!with_args(0, &["claude"]));
        assert!(!with_args(5, &["claude", "-p", "hi"]));
        assert!(!with_args(5, &["claude", "mcp", "serve"]));
        assert!(!with_args(5, &["claude", "--type=renderer"]));
        assert!(!with_args(5, &["claude", "attach", "7c5dcf5d"]));
    }

    #[test]
    fn chats_in_the_background() {
        assert!(with_args(5, &["claude bg-spare", "--bg-spare", "/tmp/a"]));
        let host = ["claude bg-pty-host", "--bg-pty-host", "/tmp/a", "--"];
        assert!(!with_args(
            5,
            &[&host[..], &["claude", "--bg-spare"]].concat()
        ));
    }

    #[test]
    fn a_reused_pid_is_not_alive() {
        let me = stat(std::process::id()).unwrap();
        assert!(key_alive(&key(me.pid, me.start)));
        assert!(!key_alive(&key(me.pid, me.start + 1)));
        assert!(!key_alive(&format!("otherboo-{}-{}", me.pid, me.start)));
        assert!(!key_alive("junk"));
    }
}
