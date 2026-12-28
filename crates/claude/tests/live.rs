//! Real processes named `claude` (a copied shell) inside a separate tmux server.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use deskroost_claude::{Change, ClaudeConfig, ClaudeMonitor, Copied, report};
use deskroost_proto::*;
use serde_json::{Value, json};

/// Not a test: the stand-ins run it the way Claude Code runs a hook command.
#[test]
#[ignore]
fn hook_command() {
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).unwrap();
    let state = PathBuf::from(std::env::var("LAB_STATE").unwrap());
    match std::env::var("LAB_KIND").unwrap().as_str() {
        "hook" => {
            let pane = std::env::var("LAB_PANE").or_else(|_| std::env::var("TMUX_PANE"));
            report::hook(&input, pane.ok().as_deref(), &state);
        }
        _ => report::statusline(&input, &state),
    }
}

const STAND_IN: &str = r#"
exec 3<>"$LAB/$LAB_NAME.fifo"
[ -n "$LAB_CHILD" ] && { sleep 30 & }
while [ -d "$LAB" ]; do
    if read -r -t 1 kind file <&3; then
        LAB_KIND=$kind "$LAB_TEST" --exact hook_command --ignored <"$file" >/dev/null 2>&1
        : >"$file.done"
    fi
done
"#;

struct Lab {
    dir: tempfile::TempDir,
    server: String,
    sent: u32,
}

impl Lab {
    fn new(name: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::copy("/bin/bash", dir.path().join("claude")).unwrap();
        fs::create_dir(dir.path().join(".claude")).unwrap();
        fs::create_dir(dir.path().join(".claude-work")).unwrap();
        let lab = Self {
            server: format!("deskroost-claude-{name}-{}", std::process::id()),
            dir,
            sent: 0,
        };
        lab.tmux(&[
            "-f",
            "/dev/null",
            "new-session",
            "-d",
            "-s",
            "base",
            "sleep",
            "300",
        ]);
        lab
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn tmux(&self, args: &[&str]) -> String {
        let out = Command::new("tmux")
            .args(["-L", &self.server])
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.path())
            .env("TMUX_TMPDIR", self.path())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    /// Opens a pane that runs `shell`, where `$C` starts a stand-in. Returns the pane id.
    fn pane(&self, name: &str, env: &[(&str, &str)], shell: &str) -> String {
        let fifo = self.path().join(format!("{name}.fifo"));
        assert!(
            Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let script = self.path().join("stand-in");
        fs::write(&script, STAND_IN).unwrap();
        let mut vars = vec![
            ("LAB", self.path().display().to_string()),
            ("LAB_NAME", name.into()),
            ("LAB_STATE", self.path().join("state").display().to_string()),
            (
                "LAB_TEST",
                std::env::current_exe().unwrap().display().to_string(),
            ),
            ("C", self.path().join("claude").display().to_string()),
            ("S", script.display().to_string()),
        ];
        vars.extend(env.iter().map(|(k, v)| (*k, v.to_string())));
        let vars: Vec<String> = vars.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let mut args = vec!["new-window", "-d", "-P", "-F", "#{pane_id}"];
        for v in &vars {
            args.extend(["-e", v]);
        }
        args.extend(["sh", "-c", shell]);
        self.tmux(&args)
    }

    fn tree(&self) -> TmuxTree {
        let panes = self.tmux(&["list-panes", "-a", "-F", "#{pane_id} #{pane_pid}"]);
        let panes = panes.lines().map(|l| {
            let (id, pid) = l.split_once(' ').unwrap();
            TmuxPane {
                id: PaneId(id.into()),
                pid: pid.parse().unwrap(),
                active: true,
                left: 0,
                top: 0,
                cols: 80,
                rows: 24,
                command: String::new(),
                cwd: String::new(),
                title: String::new(),
            }
        });
        TmuxTree {
            sessions: vec![TmuxSession {
                id: TmuxSessionId("$0".into()),
                name: "base".into(),
                other_clients: 0,
                windows: vec![TmuxWindow {
                    id: WindowId("@0".into()),
                    index: 0,
                    name: String::new(),
                    active: true,
                    cols: 80,
                    rows: 24,
                    panes: panes.collect(),
                }],
            }],
        }
    }

    fn report(&mut self, name: &str, kind: &str, body: Value) {
        self.sent += 1;
        let file = self.path().join(format!("input-{}", self.sent));
        fs::write(&file, body.to_string()).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(self.path().join(format!("{name}.fifo")))
            .unwrap()
            .write_all(format!("{kind} {}\n", file.display()).as_bytes())
            .unwrap();
        let done = PathBuf::from(format!("{}.done", file.display()));
        until("the hook to run", || done.exists().then_some(()));
    }

    fn hook(&mut self, name: &str, id: &str, event: &str) {
        self.report(
            name,
            "hook",
            json!({"session_id": id, "hook_event_name": event, "cwd": "/work/shop",
                   "model": "m-hook", "prompt": "secret words", "tool_name": "Bash"}),
        );
    }

    fn start(&self) -> ClaudeMonitor {
        ClaudeMonitor::start(ClaudeConfig {
            home: self.path().into(),
            extra_profiles: vec![],
            state_dir: self.path().join("state"),
            db_path: self.path().join("c.db"),
        })
        .unwrap()
    }

    fn wait_chats(&self, m: &ClaudeMonitor, n: usize) -> Vec<Chat> {
        until(&format!("{n} chats"), || {
            let chats = m.chats(&self.tree());
            (chats.len() == n).then_some(chats)
        })
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        self.tmux(&["kill-server"]);
    }
}

fn until<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(v) = check() {
            return v;
        }
        assert!(Instant::now() < end, "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn announced(rx: &mut tokio::sync::broadcast::Receiver<Change>, want: Change) {
    until(&format!("{want:?}"), || {
        std::iter::from_fn(|| rx.try_recv().ok())
            .any(|c| c == want)
            .then_some(())
    });
}

fn kill(pid: u32) {
    assert!(
        Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn chats_follow_their_processes() {
    let mut lab = Lab::new("follow");
    let work = lab.path().join(".claude-work").display().to_string();
    let m = lab.start();
    let mut changes = m.changes();
    assert!(m.chats(&lab.tree()).is_empty());

    // The pane is the chat itself, and a shell around the chat.
    let one = lab.pane("one", &[], r#"exec "$C" "$S" --resume stale-id"#);
    announced(&mut changes, Change::Chats);
    lab.wait_chats(&m, 1);
    let two = lab.pane(
        "two",
        &[("CLAUDE_CONFIG_DIR", &work), ("LAB_CHILD", "1")],
        r#""$C" "$S"; true"#,
    );
    let chats = lab.wait_chats(&m, 2);
    assert_eq!(chats[0].pane, Some(PaneId(one)));
    assert_eq!(chats[1].pane, Some(PaneId(two)));
    assert_eq!(
        (chats[0].profile.0.as_str(), chats[1].profile.0.as_str()),
        ("default", "work")
    );
    for c in &chats {
        assert_eq!(
            (c.id.clone(), c.state),
            (None, ChatState::Unknown),
            "nothing proven yet"
        );
        assert!(c.rss_bytes > 100_000);
    }

    // Both hold the same chat.
    while changes.try_recv().is_ok() {}
    lab.hook("one", "id-1", "UserPromptSubmit");
    announced(&mut changes, Change::Chats);
    lab.hook("two", "id-1", "PermissionRequest");
    let chats = lab.wait_chats(&m, 2);
    let id = Some(ChatId("id-1".into()));
    assert_eq!((&chats[0].id, &chats[1].id), (&id, &id));
    assert_eq!(
        (chats[0].state, chats[1].state),
        (ChatState::Running, ChatState::Waiting)
    );
    assert_eq!(chats[0].model.as_deref(), Some("m-hook"));
    assert_eq!(chats[0].cwd, "/work/shop");
    assert!(chats[0].state_since.is_some());

    let reports = lab.path().join("state/hooks");
    let files = || -> Vec<PathBuf> {
        fs::read_dir(&reports)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect()
    };
    for f in files() {
        assert!(!fs::read_to_string(&f).unwrap().contains("secret"));
    }

    // A report from an earlier process with the same pid.
    let mine = files()
        .into_iter()
        .find(|f| {
            f.display()
                .to_string()
                .contains(&format!("-{}-", chats[0].pid))
        })
        .unwrap();
    let old = PathBuf::from(mine.display().to_string().replace(".json", "9.json"));
    fs::rename(&mine, &old).unwrap();
    let chats = lab.wait_chats(&m, 2);
    assert_eq!((&chats[0].id, chats[0].state), (&None, ChatState::Unknown));
    until("the old report to be removed", || {
        (!old.exists()).then_some(())
    });

    // A crash sends no last report.
    while changes.try_recv().is_ok() {}
    kill(chats[1].pid);
    let left = lab.wait_chats(&m, 1);
    assert_eq!(left[0].pid, chats[0].pid);
    announced(&mut changes, Change::Chats);
    until("its report to be removed", || {
        files().is_empty().then_some(())
    });
}

#[test]
fn other_programs_are_not_chats() {
    let lab = Lab::new("others");
    let m = lab.start();
    lab.pane(
        "tools",
        &[],
        r#"
        setsid "$C" "$S" &
        "$C" "$S" -p &
        bash -c 'exec -a rg "$C" "$S"' &
        mkdir "$LAB/claude-desktop"; cp "$C" "$LAB/claude-desktop/"; "$LAB/claude-desktop/claude" "$S" &
        "$C" "$S"; true"#,
    );
    lab.wait_chats(&m, 1);
    let started = |name: &str| {
        let out = Command::new("pgrep")
            .args(["-c", "-f", name])
            .output()
            .unwrap();
        String::from_utf8(out.stdout)
            .unwrap()
            .trim()
            .parse::<u32>()
            .unwrap()
    };
    until("all stand-ins", || {
        (started(&lab.path().join("stand-in").display().to_string()) >= 5).then_some(())
    });
    for _ in 0..5 {
        assert_eq!(m.chats(&lab.tree()).len(), 1);
    }
}

#[test]
fn a_chat_whose_shell_ended_is_found_by_its_reported_pane() {
    let mut lab = Lab::new("orphan");
    let m = lab.start();
    // Only the report knows the pane, and the second one reports a pane it is not in.
    let hidden = r#"unset TMUX_PANE; ("$C" "$S" &) ; exec sleep 300"#;
    let right = lab.pane(
        "right",
        &[],
        &hidden
            .replace("(", "(LAB_PANE=$P ")
            .replace("unset", "P=$TMUX_PANE; unset"),
    );
    lab.wait_chats(&m, 1);
    lab.pane("wrong", &[("LAB_PANE", &right)], hidden);
    let chats = lab.wait_chats(&m, 2);
    assert_eq!((&chats[0].pane, &chats[1].pane), (&None, &None));
    lab.hook("right", "id-1", "Stop");
    lab.hook("wrong", "id-2", "Stop");
    let chats = lab.wait_chats(&m, 2);
    assert_eq!(chats[0].pane, Some(PaneId(right)));
    assert_eq!(chats[1].pane, None);
}

#[test]
fn limits_survive_the_chat_and_a_restart() {
    let mut lab = Lab::new("limits");
    let m = lab.start();
    let mut changes = m.changes();
    lab.pane("one", &[], r#"exec "$C" "$S""#);
    let chat = lab.wait_chats(&m, 1).remove(0);
    let soon = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600;
    let line = |limits: Value| json!({"session_id": "id-1", "model": {"id": "m-status"}, "rate_limits": limits});
    lab.report(
        "one",
        "status",
        line(json!({
            "five_hour": {"used_percentage": 23.5, "resets_at": soon},
            "seven_day": {"used_percentage": 41, "resets_at": 1000}
        })),
    );
    announced(&mut changes, Change::Limits);
    let limits = m.limits();
    assert_eq!(limits.len(), 1);
    assert_eq!(limits[0].profile.0, "default");
    assert_eq!(
        limits[0].five_hour,
        Some(LimitWindow {
            used_percent: 23.5,
            resets_at: soon as i64 * 1000
        })
    );
    assert_eq!(limits[0].seven_day, None, "already reset");
    let now = &m.chats(&lab.tree())[0];
    assert_eq!(
        (now.id.clone(), now.state),
        (Some(ChatId("id-1".into())), ChatState::Unknown)
    );
    assert_eq!(now.model.as_deref(), Some("m-status"));

    kill(chat.pid);
    lab.wait_chats(&m, 0);
    drop(m);
    assert_eq!(lab.start().limits(), limits);
}

#[test]
fn usage_is_read_in_the_background_without_touching_claude_files() {
    let lab = Lab::new("usage");
    let folder = lab.path().join(".claude/projects/-work-shop");
    fs::create_dir_all(&folder).unwrap();
    let row = |id: &str| {
        json!({"type": "assistant", "timestamp": "2026-03-01T10:20:00Z", "cwd": "/work/shop",
               "sessionId": "id-1", "message": {"id": id, "model": "m", "usage": {"output_tokens": 5}}})
        .to_string() + "\n"
    };
    let file = folder.join("id-1.jsonl");
    fs::write(&file, row("r1")).unwrap();
    let before = fs::metadata(&file).unwrap().modified().unwrap();
    let m = lab.start();
    let mut changes = m.changes();
    until("the first pass", || m.usage_complete().then_some(()));
    let hour = m.usage(0, i64::MAX)[0].hour;
    assert_eq!(m.usage(hour + 60_000, hour + 120_000).len(), 1);
    assert!(m.usage(hour - 3_600_000, hour).is_empty());
    assert!(m.usage(hour + 3_600_000, i64::MAX).is_empty());
    assert!(m.chats(&lab.tree()).is_empty(), "files are not chats");
    assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), before);
    assert_eq!(fs::read_dir(lab.path().join(".claude")).unwrap().count(), 1);

    while changes.try_recv().is_ok() {}
    fs::write(&file, row("r1") + &row("r2")).unwrap();
    announced(&mut changes, Change::Usage);
    assert_eq!(m.usage(0, i64::MAX)[0].tokens.output, 10);
}

#[test]
fn a_report_from_elsewhere_is_harmless() {
    let dir = tempfile::tempdir().unwrap();
    report::hook(b"not json", None, dir.path());
    report::statusline(b"{\"rate_limits\": 5}", dir.path());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

/// As Claude Code notes them for a program.
fn note(lab: &Lab, pid: u32, more: Value) {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let start = stat.rsplit_once(')').unwrap().1.split_whitespace().nth(19);
    let mut all =
        json!({"cwd": "/work", "procStart": start, "status": "idle", "nameSource": "user"});
    let more = more.as_object().unwrap().clone();
    all.as_object_mut().unwrap().extend(more);
    let dir = lab.path().join(".claude/sessions");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{pid}.json")), all.to_string()).unwrap();
}

fn job(lab: &Lab, id: &str, about: Value) {
    let dir = lab.path().join(".claude/jobs").join(id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("state.json"), about.to_string()).unwrap();
}

fn pid_in(lab: &Lab, pane: &str) -> u32 {
    let all = lab.tree().sessions[0].windows[0].panes.clone();
    all.iter().find(|p| p.id.0 == pane).unwrap().pid
}

#[test]
fn chats_in_the_background_have_the_terminal_that_shows_them() {
    let lab = Lab::new("service");
    // Its script has the name that the real program gets as its first word.
    fs::write(lab.path().join("attach"), "while :; do read -t 1 x; done").unwrap();
    // The service gives each a terminal that nobody sees. Another server stands in for it.
    let spare = r#"exec -a "claude bg-spare" "$C" "$S" --bg-spare /tmp/x"#;
    let spare = format!("exec bash -c '{spare}'");
    let hidden: Vec<String> = ["fork", "early", "moved"]
        .iter()
        .map(|n| lab.pane(n, &[], &spare))
        .collect();
    let viewer = lab.pane("viewer", &[], r#"cd "$LAB"; exec "$C" attach f0f0"#);
    let list = lab.pane("list", &[], r#"exec "$C" "$S""#);
    let of = |pane: &str| pid_in(&lab, pane);
    let bg =
        |id: &str, name: &str| json!({"kind": "bg", "sessionId": id, "jobId": id, "name": name});
    until("the programs", || {
        let ready = |p: &u32| {
            let args = fs::read_to_string(format!("/proc/{p}/cmdline")).unwrap();
            args.starts_with("claude bg-spare")
        };
        hidden
            .iter()
            .map(|p| of(p))
            .all(|p| ready(&p))
            .then_some(())
    });
    note(&lab, of(&hidden[0]), bg("f0f0", "copy"));
    note(&lab, of(&hidden[1]), bg("e0e0", "e0e0"));
    note(&lab, of(&hidden[2]), bg("a0a0", "moved"));
    job(&lab, "f0f0", json!({"forkParentSessionId": "parent"}));
    job(&lab, "a0a0", json!({"state": "done"}));
    note(
        &lab,
        of(&list),
        json!({"sessionId": "left", "name": "before", "parkedJobId": "a0a0"}),
    );
    let m = lab.start();
    // The one that was only started ahead of time is no chat, and neither is the one that moved away.
    let seen = |title: &str| {
        let mut tree = lab.tree();
        for p in &mut tree.sessions[0].windows[0].panes {
            // The hidden ones are in no tmux of the user.
            if hidden.contains(&p.id.0) {
                p.id = PaneId("%hidden".into());
                p.pid = 0;
            }
            if p.id.0 == list {
                p.title = title.into();
            }
        }
        until("two chats", || {
            let mut chats = m.chats(&tree);
            chats.sort_by_key(|c| c.name.clone());
            (chats.len() == 2).then_some(chats)
        })
    };
    let pane = |c: &Chat| c.pane.as_ref().map(|p| p.0.clone());
    let chats = seen("moved");
    assert_eq!(chats[0].name.as_deref(), Some("copy"));
    assert_eq!(pane(&chats[0]), Some(viewer));
    assert_eq!(chats[1].id.as_ref().unwrap().0, "a0a0");
    assert_eq!(pane(&chats[1]), Some(list.clone()));
    assert_eq!(chats[1].was, Some(ChatId("left".into())));
    assert!(!chats[0].detached && !chats[1].detached);
    assert_eq!(
        m.copied(&chats[0]),
        Some(Some(Copied::Fork(ChatId("parent".into()))))
    );
    let line = m.attach(chats[0].pid).unwrap();
    assert_eq!(line, "claude attach f0f0");
    assert!(m.is_kept(&line) && !m.is_kept("claude attach b1b1"));
    // The list itself is in view.
    let chats = seen("2 awaiting input · claude agents");
    assert!(chats[1].pane.is_none() && chats[1].detached);
}

#[test]
fn a_branch_tells_which_chat_it_left() {
    let lab = Lab::new("branch");
    let pane = lab.pane("one", &[], r#"exec "$C" "$S""#);
    let pid = pid_in(&lab, &pane);
    let folder = lab.path().join(".claude/projects/-work");
    fs::create_dir_all(&folder).unwrap();
    let write = |id: &str, lines: &[Value]| {
        let text: Vec<String> = lines.iter().map(Value::to_string).collect();
        fs::write(folder.join(format!("{id}.jsonl")), text.join("\n") + "\n").unwrap();
    };
    let from = json!({"sessionId": "first", "messageUuid": "u"});
    let named = |n: &str| json!({"type": "custom-title", "customTitle": n});
    write("first", &[named("shop")]);
    write(
        "second",
        &[named("x"), json!({"type": "user", "forkedFrom": from})],
    );
    write("third", &[named("x")]);
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let since = since.unwrap().as_millis() as i64;
    let m = lab.start();
    let goes_on = |id: &str, since: Option<i64>| {
        let note_of = json!({"sessionId": id, "name": "x", "sessionSince": since});
        note(&lab, pid, note_of);
        let chat = until("the chat", || {
            let id = Some(ChatId(id.into()));
            m.chats(&lab.tree()).into_iter().find(|c| c.id == id)
        });
        (m.copied(&chat), chat)
    };
    assert_eq!(goes_on("first", None).0, Some(None));
    let (copied, chat) = goes_on("second", Some(since));
    let of = ChatId("first".into());
    assert_eq!(
        copied,
        Some(Some(Copied::Branch {
            of: of.clone(),
            by: pid
        }))
    );
    let left = m.left_for(&chat, &of).unwrap();
    assert_eq!((left.name.as_deref(), left.id), (Some("shop"), Some(of)));
    // After `/clear`, and when an old branch is only opened again with `/resume`.
    assert_eq!(goes_on("third", Some(since)).0, Some(None));
    assert_eq!(goes_on("second", Some(since + 3_600_000)).0, Some(None));
    // A new chat has no file before its first message.
    assert_eq!(goes_on("fourth", Some(since)).0, None);
}
