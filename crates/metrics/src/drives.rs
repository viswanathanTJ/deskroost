//! Mounted filesystems on real drives, their activity, and their free space.

use std::collections::HashMap;
use std::ffi::CString;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::files::{entries, read};

const REAL_FS: [&str; 14] = [
    "ext2", "ext3", "ext4", "btrfs", "xfs", "vfat", "exfat", "ntfs", "ntfs3", "fuseblk", "f2fs",
    "bcachefs", "jfs", "hfsplus",
];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Drive {
    pub mount: String,
    pub source: String,
    pub fs: String,
    /// Kernel name, such as `dm-1` or `sda2`. Its own counters already describe this filesystem
    /// alone, so nothing below it (LUKS, LVM, partition) is added.
    pub block: String,
}

struct MountLine {
    major: u32,
    minor: u32,
    root: String,
    mount: String,
    fs: String,
    source: String,
}

fn parse_mount(line: &str) -> Option<MountLine> {
    let (left, right) = line.split_once(" - ")?;
    let mut left = left.split(' ').skip(2);
    let (major, minor) = left.next()?.split_once(':')?;
    let mut right = right.split(' ');
    Some(MountLine {
        major: major.parse().ok()?,
        minor: minor.parse().ok()?,
        root: unescape(left.next()?),
        mount: unescape(left.next()?),
        fs: right.next()?.to_owned(),
        source: unescape(right.next()?),
    })
}

/// The kernel writes space, tab, newline and backslash as `\ooo`.
fn unescape(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let mut rest = s.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        let code = tail
            .get(..3)
            .filter(|d| b == b'\\' && d.iter().all(|c| (b'0'..=b'7').contains(c)))
            .and_then(|d| {
                u8::try_from(d.iter().fold(0u32, |n, c| n * 8 + u32::from(c - b'0'))).ok()
            });
        match code {
            Some(c) => {
                out.push(c);
                rest = &tail[3..];
            }
            None => {
                out.push(b);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn real_drives(mountinfo: &str, sys: &Path) -> Vec<Drive> {
    let mounts: Vec<_> = mountinfo.lines().filter_map(parse_mount).collect();
    // A later mount on the same folder hides the earlier one.
    let visible: HashMap<&str, usize> = mounts
        .iter()
        .enumerate()
        .map(|(i, m)| (m.mount.as_str(), i))
        .collect();
    let mut found: Vec<((bool, bool, usize), Drive)> = Vec::new();
    for (i, m) in mounts.iter().enumerate() {
        if !REAL_FS.contains(&m.fs.as_str())
            || !m.source.starts_with("/dev/")
            || m.source.starts_with("/dev/loop")
            || visible.get(m.mount.as_str()) != Some(&i)
        {
            continue;
        }
        let drive = Drive {
            mount: m.mount.clone(),
            source: m.source.clone(),
            fs: m.fs.clone(),
            block: block_name(m, sys),
        };
        // The mount to show for a device: `/`, else the whole filesystem over a bind mount of one
        // folder, else the shortest path. btrfs subvolumes never have `/` as their root.
        let rank = (
            m.mount != "/",
            m.root != "/" && m.fs != "btrfs",
            m.mount.len(),
        );
        match found.iter_mut().find(|(_, d)| d.block == drive.block) {
            Some(best) if best.0 <= rank => {}
            Some(best) => *best = (rank, drive),
            None => found.push((rank, drive)),
        }
    }
    found.into_iter().map(|f| f.1).collect()
}

fn block_name(m: &MountLine, sys: &Path) -> String {
    // btrfs reports an invented device number with major 0.
    if m.major != 0
        && let Ok(target) = fs::read_link(sys.join(format!("dev/block/{}:{}", m.major, m.minor)))
        && let Some(name) = target.file_name()
    {
        return name.to_string_lossy().into_owned();
    }
    let name = m.source.trim_start_matches("/dev/");
    let mapped = name.strip_prefix("mapper/").and_then(|mapper| {
        entries(&sys.join("class/block"))
            .into_iter()
            .find(|b| read(&b.join("dm/name")).is_ok_and(|n| n.trim_end() == mapper))
    });
    match mapped.as_deref().and_then(Path::file_name) {
        Some(n) => n.to_string_lossy().into_owned(),
        None => name.replace('/', "!"),
    }
}

/// Bytes read and written since boot, per kernel block name.
pub fn parse_diskstats(text: &str) -> HashMap<&str, (u64, u64)> {
    // Always 512, whatever the sector size of the drive.
    const SECTOR: u64 = 512;
    text.lines()
        .filter_map(|line| {
            let mut f = line.split_ascii_whitespace().skip(2);
            let name = f.next()?;
            let read: u64 = f.nth(2)?.parse().ok()?;
            let written: u64 = f.nth(3)?.parse().ok()?;
            Some((name, (read * SECTOR, written * SECTOR)))
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Space {
    pub total: u64,
    pub available: u64,
}

fn statvfs(mount: &str) -> io::Result<Space> {
    let path = CString::new(mount)?;
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` is a valid C string and `st` has room for the result.
    if unsafe { libc::statvfs(path.as_ptr(), st.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so it filled `st`.
    let st = unsafe { st.assume_init() };
    Ok(Space {
        total: st.f_blocks * st.f_frsize,
        available: st.f_bavail * st.f_frsize,
    })
}

type Probe = Arc<dyn Fn(&str) -> io::Result<Space> + Send + Sync>;

#[derive(Default)]
struct Slot {
    started: Option<Instant>,
    busy: bool,
    reported: bool,
    /// Kept when a later probe fails or hangs: the last known size beats hiding the drive.
    space: Option<Space>,
}

#[derive(Default)]
struct Slots {
    by_drive: Mutex<HashMap<Drive, Slot>>,
    done: Condvar,
}

/// Asks for free space on a thread per drive, because the call can hang on a sleeping or broken
/// disk. Callers never wait for it, a drive never has two calls at once, and the number of calls
/// in flight is capped.
pub struct SpaceProber {
    probe: Probe,
    slots: Arc<Slots>,
}

const PROBE_EVERY: Duration = Duration::from_secs(10);
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_IN_FLIGHT: usize = 16;

impl SpaceProber {
    pub fn new() -> Self {
        Self::with(Arc::new(statvfs))
    }

    fn with(probe: Probe) -> Self {
        Self {
            probe,
            slots: Arc::default(),
        }
    }

    pub fn refresh(&self, drives: &[Drive], now: Instant) {
        let mut slots = self
            .slots
            .by_drive
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        slots.retain(|d, s| s.busy || drives.contains(d));
        let mut in_flight = slots.values().filter(|s| s.busy).count();
        for drive in drives {
            let slot = slots.entry(drive.clone()).or_default();
            let age = slot.started.map(|t| now.saturating_duration_since(t));
            if slot.busy {
                if age > Some(PROBE_TIMEOUT) && !slot.reported {
                    slot.reported = true;
                    tracing::warn!(mount = %drive.mount, "drive does not answer; its free space is stale");
                }
                continue;
            }
            if age.is_some_and(|a| a < PROBE_EVERY) || in_flight >= MAX_IN_FLIGHT {
                continue;
            }
            let (probe, shared, target) = (self.probe.clone(), self.slots.clone(), drive.clone());
            let spawned = std::thread::Builder::new()
                .name("deskroost-statvfs".into())
                .stack_size(128 * 1024)
                .spawn(move || {
                    let result = probe(&target.mount);
                    let mut slots = shared
                        .by_drive
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    if let Some(slot) = slots.get_mut(&target) {
                        slot.busy = false;
                        match result {
                            Ok(space) => {
                                slot.space = Some(space);
                                slot.reported = false;
                            }
                            Err(e) if !slot.reported => {
                                slot.reported = true;
                                tracing::warn!(mount = %target.mount, "cannot read free space: {e}");
                            }
                            Err(_) => {}
                        }
                    }
                    drop(slots);
                    shared.done.notify_all();
                });
            slot.started = Some(now);
            match spawned {
                Ok(_) => {
                    slot.busy = true;
                    in_flight += 1;
                }
                Err(e) => tracing::warn!("cannot start a free space probe: {e}"),
            }
        }
    }

    /// Only for the very first reading, so that it is not without drives.
    pub fn settle(&self, limit: Duration) {
        let slots = self
            .slots
            .by_drive
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        drop(
            self.slots
                .done
                .wait_timeout_while(slots, limit, |s| s.values().any(|s| s.busy)),
        );
    }

    pub fn space(&self, drive: &Drive) -> Option<Space> {
        self.slots
            .by_drive
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(drive)?
            .space
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::files::testing::Tree;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn shown(mountinfo: &str, sys: &Tree) -> Vec<(String, String)> {
        real_drives(mountinfo, sys.path())
            .into_iter()
            .map(|d| (d.mount, d.block))
            .collect()
    }

    #[test]
    fn keeps_real_drives_once() {
        let sys = Tree::new();
        sys.link("dev/block/253:1", "../../devices/virtual/block/dm-1");
        sys.link("dev/block/8:1", "../../devices/pci/block/sda/sda1");
        sys.link("dev/block/8:17", "../../devices/pci/block/sdb/sdb1");
        let text = "\
30 1 253:1 / / rw shared:1 - ext4 /dev/mapper/vg-root rw
31 30 0:20 / /tmp rw - tmpfs tmpfs rw
32 30 7:3 / /snap/thing/5 ro - squashfs /dev/loop3 ro
33 30 7:4 / /mnt/image rw - ext4 /dev/loop4 rw
34 30 0:44 / /var/lib/box/merged rw - overlay overlay rw,lowerdir=/x
35 30 0:45 / /net/share rw - nfs4 server.invalid:/x rw
36 30 0:46 / /net/ssh rw - fuse.sshfs me@server.invalid: rw
37 30 253:1 /srv/data /data rw - ext4 /dev/mapper/vg-root rw
38 30 8:1 / /boot/efi rw shared:2 master:1 - vfat /dev/sda1 rw
39 30 8:17 / /media/My\\040Disk rw - fuseblk /dev/sdb1 rw
40 30 8:17 /sub /m rw - fuseblk /dev/sdb1 rw
garbage line
";
        assert_eq!(
            shown(text, &sys),
            [
                ("/".into(), "dm-1".into()),
                ("/boot/efi".into(), "sda1".into()),
                ("/media/My Disk".into(), "sdb1".into()),
            ]
        );
    }

    #[test]
    fn btrfs_subvolumes_on_luks_are_one_drive() {
        let sys = Tree::new();
        sys.file("class/block/dm-0/dm/name", "luks-1234\n");
        sys.file("class/block/sda/size", "1\n");
        let text = "\
30 1 0:33 /home /home rw - btrfs /dev/mapper/luks-1234 rw,subvol=/home
31 1 0:33 / /mnt/top rw - btrfs /dev/mapper/luks-1234 rw,subvol=/
32 1 0:33 /root / rw - btrfs /dev/mapper/luks-1234 rw,subvol=/root
33 1 0:40 / /games rw - btrfs /dev/nvme9n1p2 rw,subvol=/
34 1 259:9 / /win rw - ntfs3 /dev/nvme9n1p3 rw
35 1 8:9 / /old rw - xfs /dev/sdz9 rw
";
        assert_eq!(
            shown(text, &sys),
            [
                ("/".into(), "dm-0".into()),
                ("/games".into(), "nvme9n1p2".into()),
                ("/win".into(), "nvme9n1p3".into()),
                ("/old".into(), "sdz9".into()),
            ]
        );
    }

    #[test]
    fn a_hidden_mount_is_not_listed() {
        let text = "\
30 1 8:1 / /data rw - ext4 /dev/sda1 rw
31 1 0:9 / /data rw - tmpfs tmpfs rw
";
        assert!(shown(text, &Tree::new()).is_empty());
    }

    #[test]
    fn diskstats_bytes() {
        let d = parse_diskstats(
            " 8 0 sda 10 1 200 5 20 2 400 6 0 7 8 0 0 0 0 0 0\n 8 1 sda1 1 1 2 5 2 2 4 6 0 7 8\n",
        );
        assert_eq!(d["sda"], (200 * 512, 400 * 512));
        assert_eq!(d["sda1"], (1024, 2048));
    }

    #[test]
    fn a_hanging_disk_blocks_nobody_and_does_not_pile_up() {
        let calls = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (c, g) = (calls.clone(), gate.clone());
        let prober = SpaceProber::with(Arc::new(move |mount| {
            if mount == "/stuck" {
                c.fetch_add(1, Ordering::SeqCst);
                drop(g.1.wait_while(g.0.lock().unwrap(), |open| !*open));
            }
            Ok(Space {
                total: 10,
                available: 4,
            })
        }));
        let drive = |mount: &str| Drive {
            mount: mount.into(),
            source: "/dev/x".into(),
            fs: "ext4".into(),
            block: mount.into(),
        };
        let (good, stuck) = (drive("/good"), drive("/stuck"));
        let both = [good.clone(), stuck.clone()];
        let start = Instant::now();
        for round in 0..20 {
            prober.refresh(&both, start + PROBE_EVERY * round);
        }
        // Also when the drive is unplugged and comes back while the call hangs.
        prober.refresh(&[], start + PROBE_EVERY * 21);
        prober.refresh(&both, start + PROBE_EVERY * 22);
        assert!(start.elapsed() < Duration::from_secs(1));
        prober.settle(Duration::from_millis(100));
        assert!(prober.space(&good).is_some());
        assert!(prober.space(&stuck).is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        prober.settle(Duration::from_secs(5));
        assert!(prober.space(&stuck).is_some());
    }
}
