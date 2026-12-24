//! Real tmux servers under their own `-L` names. Never the default one.
#![allow(dead_code, clippy::unwrap_used)]

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use deskroost_proto::{PaneEvent, PaneId, PaneInput, PaneStream};
use deskroost_tmux::{TmuxServer, TmuxSocket, TmuxTarget};

pub const DEADLINE: Duration = Duration::from_secs(30);

pub struct Tmux {
    pub name: String,
    pub dir: tempfile::TempDir,
}

impl Tmux {
    /// Only a name. Nothing runs until the first `new-session`.
    pub fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let name = format!("deskroost-tmux-test-{pid}-{n}");
        end_with_us(pid, &name);
        Self {
            name,
            dir: tempfile::tempdir().unwrap(),
        }
    }

    pub fn with_session(cols: u16, rows: u16, program: &str) -> Self {
        let t = Self::new();
        t.session("main", cols, rows, program);
        t
    }

    pub fn target(&self) -> TmuxTarget {
        TmuxTarget {
            socket: TmuxSocket::Name(self.name.clone()),
            config: Some("/dev/null".into()),
        }
    }

    pub fn command(&self) -> Command {
        let mut c = Command::new("tmux");
        c.env_remove("TMUX").env_remove("TMUX_PANE");
        c.args(["-u", "-L", &self.name, "-f", "/dev/null"]);
        c.current_dir(self.dir.path());
        c
    }

    /// Output of a tmux command, without the last newline. Errors come back as text.
    pub fn run(&self, args: &[&str]) -> String {
        let out = self.command().args(args).output().unwrap();
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        text.strip_suffix('\n').unwrap_or(&text).to_owned()
    }

    /// Returns the pane id.
    pub fn session(&self, name: &str, cols: u16, rows: u16, program: &str) -> String {
        let (cols, rows) = (cols.to_string(), rows.to_string());
        let args = [
            "new-session",
            "-d",
            "-P",
            "-F",
            "#{pane_id}",
            "-s",
            name,
            "-x",
            &cols,
            "-y",
            &rows,
            program,
        ];
        let id = self.run(&args);
        assert!(id.starts_with('%'), "{id}");
        id
    }

    pub fn format(&self, target: &str, format: &str) -> String {
        self.run(&["display-message", "-p", "-t", target, format])
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    pub async fn connect(&self) -> TmuxServer {
        TmuxServer::start(self.target()).await.unwrap()
    }
}

/// `drop` does not run when the tests are killed, and a flooding pane would then eat all memory.
fn end_with_us(pid: u32, name: &str) {
    use std::os::unix::process::CommandExt;
    let script =
        r#"while kill -0 "$1" 2>/dev/null; do sleep 2; done; pkill -9 -f -- "^tmux .*-L $2 ""#;
    let _ = Command::new("sh")
        .args(["-c", script, "sh", &pid.to_string(), name])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn();
}

impl Drop for Tmux {
    fn drop(&mut self) {
        self.run(&["kill-server"]);
        // tmux leaves its socket behind. SAFETY: getuid cannot fail and touches no memory.
        let uid = unsafe { libc::getuid() };
        let base = std::env::var("TMUX_TMPDIR").unwrap_or_else(|_| "/tmp".into());
        let _ = std::fs::remove_file(format!("{base}/tmux-{uid}/{}", self.name));
    }
}

pub fn wait_for<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + DEADLINE;
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub async fn wait_async<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + DEADLINE;
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(Instant::now() < end, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

pub fn pane(id: &str) -> PaneId {
    PaneId(id.into())
}

pub async fn next(stream: &mut PaneStream) -> PaneEvent {
    tokio::time::timeout(DEADLINE, stream.events.recv())
        .await
        .expect("no event in time")
        .expect("stream ended")
}

pub async fn send(stream: &PaneStream, bytes: &[u8]) {
    let input = PaneInput::Bytes(Bytes::copy_from_slice(bytes));
    stream.input.send(input).await.unwrap();
}

/// What a viewer would have on screen: the last snapshot and the output after it.
#[derive(Default, Clone)]
pub struct Seen {
    pub size: (u16, u16),
    pub data: Vec<u8>,
    pub snapshots: usize,
    pub closed: bool,
}

impl Seen {
    pub fn add(&mut self, event: PaneEvent) {
        match event {
            PaneEvent::Snapshot { cols, rows, data } => {
                self.size = (cols, rows);
                self.data = data.to_vec();
                self.snapshots += 1;
            }
            PaneEvent::Output(data) => {
                assert!(self.snapshots > 0, "output before the first snapshot");
                self.data.extend_from_slice(&data);
            }
            PaneEvent::Closed => self.closed = true,
        }
    }

    pub async fn until(
        &mut self,
        stream: &mut PaneStream,
        what: &str,
        done: impl Fn(&Self) -> bool,
    ) {
        let end = tokio::time::Instant::now() + DEADLINE;
        while !done(self) {
            match tokio::time::timeout_at(end, stream.events.recv()).await {
                Ok(Some(event)) => self.add(event),
                Ok(None) => panic!("stream ended: {what}"),
                Err(_) => panic!(
                    "timed out: {what}: {:?}",
                    String::from_utf8_lossy(&self.data)
                ),
            }
        }
    }

    pub async fn during(&mut self, stream: &mut PaneStream, time: Duration) {
        let end = tokio::time::Instant::now() + time;
        while let Ok(Some(event)) = tokio::time::timeout_at(end, stream.events.recv()).await {
            self.add(event);
        }
    }

    pub fn has(&self, text: &str) -> bool {
        self.data.windows(text.len()).any(|w| w == text.as_bytes())
    }
}

const STATE: &str = "#{pane_width}x#{pane_height} cursor=#{cursor_x},#{cursor_y} alt=#{alternate_on} \
     saved=#{?alternate_on,#{alternate_saved_x}:#{alternate_saved_y},} \
     region=#{scroll_region_upper}-#{scroll_region_lower} origin=#{origin_flag} insert=#{insert_flag} \
     wrap=#{wrap_flag} visible=#{cursor_flag} keys=#{keypad_cursor_flag}#{keypad_flag} \
     mouse=#{mouse_standard_flag}#{mouse_button_flag}#{mouse_all_flag}#{mouse_utf8_flag}#{mouse_sgr_flag} \
     ext=#{pane_key_mode} shape=#{cursor_shape} tabs=#{pane_tabs}";

/// Everything tmux knows about a pane, as comparable text. `history` is how many lines to include.
pub fn describe(t: &Tmux, pane: &str, history: &str) -> String {
    let screen = t.run(&["capture-pane", "-p", "-e", "-N", "-S", history, "-t", pane]);
    let saved = t.run(&["capture-pane", "-p", "-e", "-N", "-a", "-q", "-t", pane]);
    format!(
        "{}\n{}\n--saved--\n{}",
        t.format(pane, STATE),
        without_blank_ends(&screen),
        without_blank_ends(&saved)
    )
}

/// Drops spaces that end a line without a background colour. Whether tmux stores such cells or
/// not makes no visible difference.
fn without_blank_ends(capture: &str) -> String {
    let mut coloured = false;
    let mut out = Vec::new();
    for line in capture.split('\n') {
        for sequence in line.split("\x1b[").skip(1) {
            let Some((codes, _)) = sequence.split_once('m') else {
                continue;
            };
            let mut codes = codes.split(';');
            while let Some(code) = codes.next() {
                match code {
                    "" | "0" | "49" => coloured = false,
                    "38" | "48" | "58" => {
                        coloured |= code == "48";
                        let skip = if codes.next() == Some("2") { 3 } else { 1 };
                        codes.nth(skip - 1);
                    }
                    _ if code.len() == 2 && code.starts_with('4') => coloured = true,
                    _ if code.len() == 3 => coloured = true,
                    _ => {}
                }
            }
        }
        out.push(if coloured {
            line
        } else {
            line.trim_end_matches(' ')
        });
    }
    out.join("\n")
}

/// A second tmux acting as the viewer's terminal.
pub struct Viewer {
    pub tmux: Tmux,
    n: u32,
}

impl Viewer {
    pub fn new() -> Self {
        let tmux = Tmux::with_session(20, 5, "exec sleep 1000");
        tmux.run(&["set-option", "-g", "history-limit", "1000000"]);
        Self { tmux, n: 0 }
    }

    /// Shows the bytes in an empty terminal and returns its pane.
    pub fn show(&mut self, seen: &Seen) -> String {
        self.n += 1;
        let (file, end) = (self.tmux.path("replay"), format!("end-{}", self.n));
        let mut data = seen.data.clone();
        data.extend_from_slice(format!("\x1b]2;{end}\x1b\\").as_bytes());
        std::fs::write(&file, data).unwrap();
        let name = format!("replay{}", self.n);
        let program = format!("stty raw -echo; cat '{}'; exec sleep 1000", file.display());
        let pane = self.tmux.session(&name, seen.size.0, seen.size.1, &program);
        wait_for("replay", || {
            (self.tmux.format(&pane, "#{pane_title}") == end).then_some(())
        });
        pane
    }

    pub fn discard(&self) {
        self.tmux
            .run(&["kill-session", "-t", &format!("replay{}", self.n)]);
    }
}

/// A pane that shows exactly the bytes given to it, with no line discipline in the way.
pub struct Painter {
    pub pane: String,
    fifo: File,
}

impl Painter {
    pub fn new(t: &Tmux, name: &str, cols: u16, rows: u16) -> Self {
        let path = t.path(&format!("fifo-{name}"));
        assert!(
            Command::new("mkfifo")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let program = format!("stty raw -echo; exec cat '{}'", path.display());
        let pane = t.session(name, cols, rows, &program);
        let fifo = File::options().write(true).open(&path).unwrap();
        Self { pane, fifo }
    }

    /// Returns when tmux has shown it.
    pub fn paint(&mut self, t: &Tmux, bytes: &[u8], mark: &str) {
        self.fifo
            .write_all(format!("\x1b]2;{mark}\x1b\\").as_bytes())
            .unwrap();
        self.fifo.write_all(bytes).unwrap();
        wait_for("paint", || {
            (t.format(&self.pane, "#{pane_title}") == mark).then_some(())
        });
        // The title came before the bytes, so give the same read a chance to finish.
        std::thread::sleep(Duration::from_millis(20));
    }

    pub fn write(&mut self, bytes: &[u8]) {
        self.fifo.write_all(bytes).unwrap();
    }
}

/// Runs in a pane and writes every byte it is sent to a file.
pub fn recorder(file: &std::path::Path) -> String {
    format!(
        "stty raw -echo; printf ready; exec cat > '{}'",
        file.display()
    )
}

type Drawn = Vec<(Instant, Vec<u8>)>;

/// An ordinary attached terminal, as kitty would be.
pub struct Terminal {
    master: File,
    child: Child,
    /// What tmux drew, piece by piece, with the time it arrived.
    pub drawn: Arc<Mutex<Drawn>>,
}

impl Terminal {
    pub fn attach(t: &Tmux, session: &str, cols: u16, rows: u16) -> Self {
        let size = winsize(cols, rows);
        let (mut master, mut slave) = (0, 0);
        // SAFETY: the pointers are valid, and the two new descriptors are owned right below.
        let (master, slave) = unsafe {
            let ok = libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &size,
            );
            assert_eq!(ok, 0);
            (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave))
        };
        let mut c = t.command();
        c.args(["attach-session", "-t", session])
            .env("TERM", "xterm-256color");
        c.stdin(Stdio::from(slave.try_clone().unwrap()));
        c.stdout(Stdio::from(slave.try_clone().unwrap()))
            .stderr(Stdio::from(slave));
        // SAFETY: only async-signal-safe calls between fork and exec.
        unsafe {
            c.pre_exec(|| {
                libc::setsid();
                libc::ioctl(0, libc::TIOCSCTTY, 0);
                Ok(())
            });
        }
        let child = c.spawn().unwrap();
        let master = File::from(master);
        let drawn = Arc::new(Mutex::new(Vec::new()));
        let (mut from, to) = (master.try_clone().unwrap(), drawn.clone());
        std::thread::spawn(move || {
            let mut buf = vec![0; 65536];
            while let Ok(n @ 1..) = from.read(&mut buf) {
                to.lock().unwrap().push((Instant::now(), buf[..n].to_vec()));
            }
        });
        let pid = child.id().to_string();
        wait_for("ordinary client", || {
            t.run(&["list-clients", "-F", "#{client_pid}"])
                .lines()
                .any(|p| p == pid)
                .then_some(())
        });
        Self {
            master,
            child,
            drawn,
        }
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let size = winsize(cols, rows);
        // SAFETY: the descriptor is open and the struct is what TIOCSWINSZ reads.
        assert_eq!(
            unsafe { libc::ioctl(self.master.as_raw_fd(), libc::TIOCSWINSZ, &size) },
            0
        );
    }

    pub fn write(&mut self, bytes: &[u8]) {
        self.master.write_all(bytes).unwrap();
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn winsize(cols: u16, rows: u16) -> libc::winsize {
    libc::winsize {
        ws_col: cols,
        ws_row: rows,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

/// Resident memory of a process in KiB.
pub fn rss_kib(pid: u32, field: &str) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let line = status.lines().find(|l| l.starts_with(field)).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}
