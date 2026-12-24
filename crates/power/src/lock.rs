//! One lock against sleep, held as a `systemd-inhibit` process around a small script. The script
//! ends at once when told to. When its input closes instead, DeskRoost is gone, and it waits [`GRACE`]:
//! with the lid closed the PC sleeps the moment the last lock is released, so a restarted DeskRoost
//! must have taken its own lock before this one ends.

use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::{Notify, watch};

use crate::system::{System, WHO, first_line, refused};

const START_WITHIN: Duration = Duration::from_secs(10);
const END_WITHIN: Duration = Duration::from_secs(2);
/// Seconds.
const GRACE: u32 = if cfg!(test) { 1 } else { 60 };

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Off,
    Starting,
    Held,
    /// Not in force, tried again later.
    Failed(String),
}

pub struct Lock {
    want: watch::Sender<bool>,
    status: watch::Receiver<Status>,
}

impl Lock {
    /// `what` is a kind of lock that `systemd-inhibit` knows. `changed` is told about every new status.
    pub fn new(system: System, what: &'static str, changed: Arc<Notify>, retry: Duration) -> Self {
        let (want, wanted) = watch::channel(false);
        let (tell, status) = watch::channel(Status::Off);
        tokio::spawn(async move {
            // It ends when the lock is dropped.
            let _ = hold(&system, what, wanted, &tell, &changed, retry).await;
        });
        Self { want, status }
    }

    pub fn want(&self, on: bool) {
        self.want
            .send_if_modified(|w| std::mem::replace(w, on) != on);
    }

    pub fn status(&self) -> Status {
        self.status.borrow().clone()
    }

    /// Returns when the lock is really gone.
    pub async fn released(&self) {
        let mut status = self.status.clone();
        let gone = status.wait_for(|s| matches!(s, Status::Off | Status::Failed(_)));
        // The task cannot end before `self`.
        let _ = tokio::time::timeout(END_WITHIN * 2, gone).await;
    }
}

async fn hold(
    system: &System,
    what: &str,
    mut wanted: watch::Receiver<bool>,
    tell: &watch::Sender<Status>,
    changed: &Notify,
    retry: Duration,
) -> Result<(), watch::error::RecvError> {
    let say = |status: Status| {
        let new = tell.send_if_modified(|s| {
            let new = *s != status;
            *s = status;
            new
        });
        if new {
            changed.notify_one();
        }
    };
    loop {
        wanted.wait_for(|w| *w).await?;
        if !matches!(*tell.borrow(), Status::Failed(_)) {
            say(Status::Starting);
        }
        let why = match start(system, what).await {
            Ok((mut child, mut input)) => {
                say(Status::Held);
                let ended = tokio::select! {
                    _ = child.wait() => None,
                    gone = unwanted(&mut wanted) => Some(gone),
                };
                if let Some(gone) = ended {
                    // DeskRoost itself ends: only close the input.
                    gone?;
                    let _ = input.write_all(b"end\n").await;
                    drop(input);
                    let end = tokio::time::timeout(END_WITHIN, child.wait()).await;
                    if end.is_err() {
                        let _ = child.kill().await;
                    }
                    say(Status::Off);
                    continue;
                }
                "The lock against sleep ended by itself. DeskRoost takes it again.".to_owned()
            }
            Err(why) => why,
        };
        tracing::warn!("no {what} lock: {why}");
        say(Status::Failed(why));
        if let Ok(gone) = tokio::time::timeout(retry, unwanted(&mut wanted)).await {
            gone?;
            say(Status::Off);
        }
    }
}

async fn unwanted(wanted: &mut watch::Receiver<bool>) -> Result<(), watch::error::RecvError> {
    wanted.wait_for(|w| !*w).await.map(|_| ())
}

/// The script runs only once the lock is held, so its echo is the proof.
async fn start(system: &System, what: &str) -> Result<(Child, ChildStdin), String> {
    let mut child = system
        .command("systemd-inhibit")
        .args(["--no-ask-password", "--mode=block"])
        .arg(format!("--what={what}"))
        .arg(format!("--who={WHO}"))
        .args(["--why=Keep awake is on", "sh", "-c"])
        .arg(format!(
            "read -r a; echo \"$a\"; read -r b || sleep {GRACE}"
        ))
        .kill_on_drop(false)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("systemd-inhibit cannot be started: {e}"))?;
    let (Some(mut input), Some(output), Some(mut errors)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err("systemd-inhibit has no pipes".into());
    };
    let echo = async {
        // A program that has ended already is noticed below.
        let _ = input.write_all(b"held\n").await;
        let mut line = String::new();
        let _ = BufReader::new(output).read_line(&mut line).await;
        line == "held\n"
    };
    match tokio::time::timeout(START_WITHIN, echo).await {
        Ok(true) => Ok((child, input)),
        Ok(false) => {
            let mut said = Vec::new();
            let _ =
                tokio::time::timeout(END_WITHIN, (&mut errors).take(4096).read_to_end(&mut said))
                    .await;
            let said = first_line(&said);
            Err(if refused(&said) {
                format!(
                    "The system does not let a background program keep this PC awake without an administrator password. ({said})"
                )
            } else if said.is_empty() {
                "systemd-inhibit ended without a reason.".into()
            } else {
                format!("The system reported an error. ({said})")
            })
        }
        Err(_) => Err("systemd-inhibit did not answer.".into()),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::tests::Fakes;

    async fn until(lock: &Lock, ok: impl Fn(&Status) -> bool) -> Status {
        let mut s = lock.status.clone();
        let found = tokio::time::timeout(Duration::from_secs(10), s.wait_for(|s| ok(s))).await;
        found.expect("in time").expect("running").clone()
    }
    fn lock(fakes: &Fakes, retry: u64) -> Lock {
        Lock::new(
            fakes.system(),
            "sleep",
            Arc::default(),
            Duration::from_millis(retry),
        )
    }
    const HOLDS: &str =
        "echo $$ >> \"$DIR/pids\"\nwhile [ \"${1#--}\" != \"$1\" ]; do shift; done\n\"$@\"";
    fn alive(pid: &str) -> bool {
        std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
    }

    #[tokio::test]
    async fn is_held_while_wanted() {
        let fakes = Fakes::new();
        fakes.put("systemd-inhibit", HOLDS);
        let l = lock(&fakes, 10);
        assert_eq!(l.status(), Status::Off);
        l.want(true);
        until(&l, |s| *s == Status::Held).await;
        let pids = fakes.read("pids");
        assert!(alive(pids.trim()));
        l.want(false);
        l.released().await;
        assert_eq!(l.status(), Status::Off);
        assert!(!alive(pids.trim()));
        assert_eq!(
            fakes.log(),
            [
                "systemd-inhibit --no-ask-password --mode=block --what=sleep --who=DeskRoost --why=Keep awake is on sh -c read -r a; echo \"$a\"; read -r b || sleep 1"
            ]
        );
    }

    #[tokio::test]
    async fn is_taken_again_when_it_dies() {
        let fakes = Fakes::new();
        fakes.put("systemd-inhibit", HOLDS);
        let l = lock(&fakes, 10);
        l.want(true);
        until(&l, |s| *s == Status::Held).await;
        let pid: i32 = fakes.read("pids").trim().parse().unwrap();
        // SAFETY: a process this test started.
        unsafe { libc::kill(pid, libc::SIGKILL) };
        until(
            &l,
            |s| matches!(s, Status::Failed(w) if w.contains("ended by itself")),
        )
        .await;
        until(&l, |s| *s == Status::Held).await;
        assert_eq!(fakes.read("pids").lines().count(), 2);
    }

    #[tokio::test]
    async fn says_when_it_is_refused() {
        let fakes = Fakes::new();
        fakes.put(
            "systemd-inhibit",
            "echo 'Failed to inhibit: Access denied' >&2\nexit 1",
        );
        let l = lock(&fakes, 60_000);
        l.want(true);
        let s = until(&l, |s| matches!(s, Status::Failed(_))).await;
        assert!(
            matches!(&s, Status::Failed(w) if w.contains("administrator password") && w.contains("Access denied")),
            "{s:?}"
        );
        l.want(false);
        until(&l, |s| *s == Status::Off).await;
    }

    #[tokio::test]
    async fn outlives_its_owner_for_a_moment() {
        let fakes = Fakes::new();
        fakes.put("systemd-inhibit", HOLDS);
        let l = lock(&fakes, 10);
        l.want(true);
        until(&l, |s| *s == Status::Held).await;
        let pid = fakes.read("pids");
        drop(l);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(alive(pid.trim()), "a restart needs it");
        for _ in 0..200 {
            if !alive(pid.trim()) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("still running");
    }
}
