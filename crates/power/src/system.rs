//! What this PC says about itself, and the programs that act on it. Every effect is a program found
//! by name on `PATH`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use deskroost_proto::power::{Action, Battery, Blocker, Display, Permission, Permissions};
use deskroost_proto::{ApiError, Millis};
use tokio::process::Command;

use crate::core::Now;

/// Requests are given up by the browser after 15 s.
const ANSWER_WITHIN: Duration = Duration::from_secs(10);
/// Shown as the owner of DeskRoost's own locks.
pub const WHO: &str = "DeskRoost";

/// Where to look, so that tests can put something else there.
#[derive(Clone)]
pub struct System {
    /// In place of `PATH`.
    pub path: Option<PathBuf>,
    pub sys: PathBuf,
    pub proc: PathBuf,
}

impl Default for System {
    fn default() -> Self {
        Self {
            path: None,
            sys: "/sys".into(),
            proc: "/proc".into(),
        }
    }
}

impl System {
    pub fn command(&self, program: &str) -> Command {
        let mut c = match &self.path {
            None => Command::new(program),
            Some(dir) => Command::new(dir.join(program)),
        };
        c.env("LC_ALL", "C.UTF-8").kill_on_drop(true);
        c
    }

    /// The output, or what the program said when it failed.
    async fn run<A: AsRef<OsStr>>(&self, program: &str, args: &[A]) -> Result<String, String> {
        let run = self
            .command(program)
            .args(args)
            .stdin(Stdio::null())
            .output();
        let out = tokio::time::timeout(ANSWER_WITHIN, run)
            .await
            .map_err(|_| format!("{program} did not answer"))?
            .map_err(|e| format!("{program} cannot be started: {e}"))?;
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
        }
        let said = first_line(&out.stderr);
        Err(if said.is_empty() {
            format!("{program} failed without a reason")
        } else {
            said
        })
    }

    /// Does it. An error is a sentence for the person.
    pub async fn act(&self, action: Action) -> Result<(), ApiError> {
        let (verb, name) = match action {
            Action::Lock => return self.lock().await,
            Action::PowerOff => ("poweroff", "power off"),
            Action::Restart => ("reboot", "restart"),
            Action::Suspend => ("suspend", "suspend"),
        };
        let done = self.run("systemctl", &["--no-ask-password", verb]).await;
        done.map(|_| ()).map_err(|said| {
            let why = if refused(&said) {
                "The system does not let a background program do this without an administrator password. The Power screen shows a command that allows it."
            } else if said.contains("inhibited") {
                "Another program on this PC blocks it at the moment."
            } else {
                "The system reported an error."
            };
            ApiError::Unavailable(format!("This PC did not {name}. {why} ({said})"))
        })
    }

    /// The one of this user at the screen.
    async fn at_screen(&self) -> Result<Option<Session>, String> {
        // SAFETY: always succeeds and touches no memory.
        let me = unsafe { libc::getuid() }.to_string();
        let mut all = self.sessions().await?;
        all.retain(|s| s.user == me && s.screen && s.kind == "user");
        let at = all.iter().position(|s| s.active).unwrap_or(0);
        Ok((at < all.len()).then(|| all.swap_remove(at)))
    }

    async fn saver(&self, method: &[&str]) -> Result<String, String> {
        let name = "org.gnome.ScreenSaver";
        let mut args = vec!["--user", "--auto-start=no", "call", name];
        args.extend(["/org/gnome/ScreenSaver", name]);
        args.extend(method);
        self.run("busctl", &args).await
    }

    /// Only GNOME can be asked.
    pub async fn display(&self) -> Option<Display> {
        let get =
            async |schema: &str, key: &str| self.run("gsettings", &["get", schema, key]).await;
        let (off, session, locks, after) = tokio::join!(
            self.saver(&["GetActive"]),
            self.at_screen(),
            get("org.gnome.desktop.screensaver", "lock-enabled"),
            get("org.gnome.desktop.session", "idle-delay"),
        );
        Some(Display {
            off: match off.ok()?.trim() {
                "b true" => true,
                "b false" => false,
                _ => return None,
            },
            locked: session.ok()??.locked,
            locks: locks.ok()?.trim() == "true",
            blank_after: after.ok()?.trim().rsplit(' ').next()?.parse().ok()?,
        })
    }

    pub async fn screen(&self, on: bool) -> Result<(), ApiError> {
        let no = |why: &str| Err(ApiError::Unavailable(why.into()));
        // Read now: what is known may be some seconds old.
        let Some(now) = self.display().await else {
            return no(
                "The screen of this PC cannot be turned on or off from here. It needs GNOME and someone logged in.",
            );
        };
        if now.off != on {
            return Ok(());
        }
        // GNOME would open a locked screen without the password.
        if on && now.locked {
            return no("The screen of this PC is locked. Unlock it there first.");
        }
        if !on && now.locks {
            return self.lock().await;
        }
        let to = if on { "false" } else { "true" };
        let done = self.saver(&["SetActive", "b", to]).await;
        done.map(|_| ()).map_err(|said| {
            let to = if on { "on" } else { "off" };
            ApiError::Unavailable(format!("The screen was not turned {to}. ({said})"))
        })
    }

    pub async fn blank_after(&self, seconds: u32) -> Result<(), ApiError> {
        if seconds != 0 && !(30..=24 * 3600).contains(&seconds) {
            return Err(ApiError::BadRequest("seconds".into()));
        }
        let to = seconds.to_string();
        let args = ["set", "org.gnome.desktop.session", "idle-delay", &to];
        let done = self.run("gsettings", &args).await;
        done.map(|_| ())
            .map_err(|said| ApiError::Unavailable(format!("The time was not changed. ({said})")))
    }

    async fn lock(&self) -> Result<(), ApiError> {
        let session = self.at_screen().await.map_err(ApiError::Unavailable)?;
        let session = session.ok_or_else(|| {
            ApiError::Unavailable(
                "Nobody is logged in at the screen of this PC, so there is nothing to lock.".into(),
            )
        })?;
        let done = self.run("loginctl", &["lock-session", &session.id]).await;
        done.map(|_| ())
            .map_err(|said| ApiError::Unavailable(format!("The screen was not locked. ({said})")))
    }

    async fn sessions(&self) -> Result<Vec<Session>, String> {
        let list = self
            .run("loginctl", &["list-sessions", "--no-legend", "--no-pager"])
            .await?;
        let ids: Vec<_> = list
            .lines()
            .filter_map(|l| l.split_whitespace().next())
            .collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut args = vec!["show-session"];
        for p in [
            "Id",
            "User",
            "Class",
            "Type",
            "State",
            "Active",
            "IdleHint",
            "LockedHint",
        ] {
            args.extend(["-p", p]);
        }
        args.extend(ids);
        let shown = self.run("loginctl", &args).await?;
        Ok(shown.split("\n\n").filter_map(Session::read).collect())
    }

    /// `None` when it cannot be told.
    pub async fn someone(&self) -> Option<bool> {
        match self.sessions().await {
            Ok(all) => Some(all.iter().any(|s| s.kind == "user" && s.busy)),
            Err(e) => {
                tracing::warn!("cannot read login sessions: {e}");
                None
            }
        }
    }

    pub async fn permissions(&self) -> Permissions {
        let ask = async |name: &str| {
            let method = format!("Can{name}");
            let args = [
                "call",
                "--system",
                "org.freedesktop.login1",
                "/org/freedesktop/login1",
                "org.freedesktop.login1.Manager",
                &method,
            ];
            match self.run("busctl", &args).await {
                Ok(said) => permission(&said),
                Err(e) => {
                    tracing::warn!("cannot ask for {method}: {e}");
                    Permission::Unknown
                }
            }
        };
        let (power_off, restart, suspend) =
            tokio::join!(ask("PowerOff"), ask("Reboot"), ask("Suspend"));
        Permissions {
            power_off,
            restart,
            suspend,
            fix: None,
        }
    }

    pub async fn blockers(&self) -> Option<Vec<Blocker>> {
        match self.run("systemd-inhibit", &["--list", "--no-pager"]).await {
            Ok(list) => Some(blockers(&list)),
            Err(e) => {
                tracing::warn!("cannot list locks: {e}");
                None
            }
        }
    }

    /// The battery that runs the PC, not the one of a mouse.
    pub fn battery(&self) -> Option<Battery> {
        let all = std::fs::read_dir(self.sys.join("class/power_supply")).ok()?;
        all.flatten().find_map(|entry| {
            let read = |name: &str| {
                let text = std::fs::read_to_string(entry.path().join(name)).ok()?;
                Some(text.trim().to_owned())
            };
            if read("type")? != "Battery" || read("scope").is_some_and(|s| s == "Device") {
                return None;
            }
            Some(Battery {
                percent: read("capacity")?.parse::<u8>().ok()?.min(100),
                in_use: read("status")? == "Discharging",
            })
        })
    }

    /// GNOME keeps its own list for the screen and does not look at the system's `idle` locks.
    pub fn is_gnome(&self) -> bool {
        let Ok(all) = std::fs::read_dir(&self.proc) else {
            return false;
        };
        all.flatten().any(|p| {
            p.file_name()
                .to_string_lossy()
                .starts_with(|c: char| c.is_ascii_digit())
                && is_program(&p.path(), "gsd-power")
        })
    }
}

fn is_program(process: &Path, name: &str) -> bool {
    std::fs::read_to_string(process.join("comm")).is_ok_and(|c| c.trim() == name)
}

pub fn first_line(said: &[u8]) -> String {
    let text = String::from_utf8_lossy(said);
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    line.trim().chars().take(200).collect()
}

pub fn refused(said: &str) -> bool {
    let said = said.to_lowercase();
    [
        "access denied",
        "authentication",
        "permission denied",
        "not authorized",
    ]
    .iter()
    .any(|w| said.contains(w))
}

fn permission(said: &str) -> Permission {
    match said.trim().trim_start_matches("s ").trim_matches('"') {
        "yes" => Permission::Yes,
        "challenge" => Permission::Password,
        "no" => Permission::No,
        "na" => Permission::Missing,
        _ => Permission::Unknown,
    }
}

struct Session {
    id: String,
    user: String,
    kind: String,
    /// Has a graphical screen that can be locked.
    screen: bool,
    active: bool,
    locked: bool,
    /// Used within the last minutes and not locked.
    busy: bool,
}

impl Session {
    fn read(block: &str) -> Option<Self> {
        let get = |name: &str| {
            let mut lines = block.lines();
            lines.find_map(|l| l.strip_prefix(name)?.strip_prefix('='))
        };
        let active = get("Active") == Some("yes");
        Some(Self {
            id: get("Id")?.to_owned(),
            user: get("User")?.to_owned(),
            kind: get("Class")?.to_owned(),
            screen: matches!(get("Type"), Some("wayland" | "x11")),
            active,
            // Not known counts as locked, so that nothing opens it.
            locked: get("LockedHint") != Some("no"),
            busy: active && get("IdleHint") == Some("no") && get("LockedHint") != Some("yes"),
        })
    }
}

/// Reads the table of `systemd-inhibit --list` by the columns of its heading, because names may
/// hold spaces.
fn blockers(list: &str) -> Vec<Blocker> {
    let mut lines = list.lines();
    let Some(head) = lines.next() else {
        return Vec::new();
    };
    let column = |name: &str, next: Option<&str>| {
        let from = head.find(name)?;
        let to = next.map_or(Some(usize::MAX), |n| head.find(n))?;
        Some((from, to))
    };
    let (Some(who), Some(what), Some(why), Some(mode)) = (
        column("WHO", Some("UID")),
        column("WHAT", Some("WHY")),
        column("WHY", Some("MODE")),
        column("MODE", None),
    ) else {
        return Vec::new();
    };
    let mut found: Vec<Blocker> = Vec::new();
    for line in lines {
        let cell = |(from, to): (usize, usize)| {
            let text: String = line.chars().skip(from).take(to - from).collect();
            text.trim().chars().take(80).collect::<String>()
        };
        let sleeps = cell(what).split(':').any(|w| w == "sleep" || w == "idle");
        let blocker = Blocker {
            name: cell(who),
            why: cell(why),
        };
        if cell(mode).starts_with("block")
            && sleeps
            && blocker.name != WHO
            && found.len() < 8
            && !found.contains(&blocker)
        {
            found.push(blocker);
        }
    }
    found
}

/// A command for a terminal that lets this user's background programs do what they need here.
/// Written so that bash and fish both take it: fish has no `<<`.
pub fn fix() -> Option<String> {
    let user = user_name()?;
    let user = serde_json::to_string(&user)
        .ok()
        .filter(|u| !u.contains(['\'', '\\']))?;
    let actions = [
        "power-off",
        "power-off-multiple-sessions",
        "reboot",
        "reboot-multiple-sessions",
        "suspend",
        "suspend-multiple-sessions",
        "inhibit-block-sleep",
        "inhibit-block-idle",
        "inhibit-handle-lid-switch",
    ]
    .map(|a| format!("    \"org.freedesktop.login1.{a}\""))
    .join(",\n");
    Some(format!(
        "echo 'polkit.addRule(function(action, subject) {{\n  \
         if (subject.user == {user} && [\n{actions}\n  ].indexOf(action.id) >= 0)\n    \
         return polkit.Result.YES;\n}});' | sudo tee /etc/polkit-1/rules.d/50-deskroost-power.rules >/dev/null\n"
    ))
}

fn user_name() -> Option<String> {
    let mut buffer = vec![0_u8; 16 << 10];
    let mut found = std::ptr::null_mut();
    // SAFETY: `entry` may be all zero, and everything passed lives until the name is copied.
    let name = unsafe {
        let mut entry: libc::passwd = std::mem::zeroed();
        let failed = libc::getpwuid_r(
            libc::getuid(),
            &mut entry,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut found,
        );
        if failed != 0 || found.is_null() {
            return None;
        }
        std::ffi::CStr::from_ptr(entry.pw_name)
            .to_str()
            .ok()?
            .to_owned()
    };
    // It ends up in a command for root.
    let plain = |c: char| !c.is_control() && !"'\"\\`$".contains(c);
    (!name.is_empty() && name.chars().all(plain)).then_some(name)
}

pub fn now() -> Now {
    let read = |clock| {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `t` is a valid place for the answer. These clocks always exist on Linux.
        unsafe { libc::clock_gettime(clock, &mut t) };
        t.tv_sec * 1000 + t.tv_nsec / 1_000_000
    };
    let at: Millis = read(libc::CLOCK_REALTIME);
    let running = read(libc::CLOCK_BOOTTIME);
    Now {
        at,
        slept: running - read(libc::CLOCK_MONOTONIC),
        booted: at - running,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const LIST: &str = "\
WHO             UID       USER     PID    COMM          WHAT                   WHY                   MODE
GNOME Shell     607826325 a@B.EXAM 101611 gnome-shell   sleep                  GNOME needs to save   delay
Video player    1000      someone  4711   player        sleep:idle             Playing \u{201c}a film\u{201d}      block
gsd             1000      someone  4712   gsd           handle-power-key       Key presses           block
DeskRoost            1000      someone  4713   systemd-inhib sleep                  Keep awake is on      block
Backup          0         root     4714   backup        shutdown:sleep         Copying               block-weak
";

    #[test]
    fn names_only_what_blocks_sleep() {
        let found: Vec<_> = blockers(LIST)
            .into_iter()
            .map(|b| (b.name, b.why))
            .collect();
        assert_eq!(
            found,
            [
                (
                    "Video player".into(),
                    "Playing \u{201c}a film\u{201d}".into()
                ),
                ("Backup".to_owned(), "Copying".to_owned())
            ]
        );
        assert!(blockers("").is_empty());
        assert!(blockers("No inhibitors.\n").is_empty());
    }

    #[test]
    fn permissions_are_read() {
        assert_eq!(permission("s \"yes\"\n"), Permission::Yes);
        assert_eq!(permission("s \"challenge\"\n"), Permission::Password);
        assert_eq!(permission("s \"na\"\n"), Permission::Missing);
        assert_eq!(permission(""), Permission::Unknown);
    }

    #[test]
    fn the_battery_of_a_mouse_does_not_count() {
        let dir = tempfile::tempdir().unwrap();
        let system = System {
            sys: dir.path().into(),
            ..System::default()
        };
        let put = |name: &str, files: &[(&str, &str)]| {
            let at = dir.path().join("class/power_supply").join(name);
            std::fs::create_dir_all(&at).unwrap();
            for (file, text) in files {
                std::fs::write(at.join(file), format!("{text}\n")).unwrap();
            }
        };
        assert_eq!(system.battery(), None);
        put("AC", &[("type", "Mains"), ("online", "0")]);
        put(
            "mouse",
            &[
                ("type", "Battery"),
                ("scope", "Device"),
                ("capacity", "5"),
                ("status", "Discharging"),
            ],
        );
        assert_eq!(system.battery(), None);
        put(
            "BAT0",
            &[
                ("type", "Battery"),
                ("capacity", "19"),
                ("status", "Discharging"),
            ],
        );
        assert_eq!(
            system.battery(),
            Some(Battery {
                percent: 19,
                in_use: true
            })
        );
    }

    #[test]
    fn the_rule_names_this_user() {
        let fix = fix().unwrap();
        assert!(fix.contains(&format!("subject.user == \"{}\"", user_name().unwrap())));
        assert!(fix.starts_with("echo 'polkit.addRule(") && fix.ends_with(".rules >/dev/null\n"));
    }
}
