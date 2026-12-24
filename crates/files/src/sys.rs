//! The few things Linux offers that the standard library does not.

use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// A folder held open. Paths made with [`Dir::at`] stay inside it even when someone swaps a folder
/// above for a link meanwhile, so walking a tree never leaves it.
pub struct Dir(File);

impl Dir {
    /// Follows links.
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::with(path, 0)
    }

    /// Fails when `name` is a link.
    pub fn enter(&self, name: &OsStr) -> io::Result<Self> {
        Self::with(&self.at(name), libc::O_NOFOLLOW)
    }

    fn with(path: &Path, flags: i32) -> io::Result<Self> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_DIRECTORY | flags)
            .open(path)
            .map(Self)
    }

    pub fn path(&self) -> PathBuf {
        format!("/proc/self/fd/{}", self.0.as_raw_fd()).into()
    }

    pub fn at(&self, name: &OsStr) -> PathBuf {
        self.path().join(name)
    }

    pub fn names(&self) -> io::Result<Vec<OsString>> {
        fs::read_dir(self.path())?
            .map(|e| Ok(e?.file_name()))
            .collect()
    }

    /// Writes everything on this drive that is still in memory.
    pub fn sync_drive(&self) -> io::Result<()> {
        let real = File::open(self.path())?;
        // SAFETY: the descriptor is open for the whole call.
        check(unsafe { libc::syncfs(real.as_raw_fd()) })
    }

    pub fn sync(&self) -> io::Result<()> {
        File::open(self.path())?.sync_all()
    }
}

fn check(result: libc::c_int) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn c_path(path: &Path) -> io::Result<CString> {
    Ok(CString::new(path.as_os_str().as_bytes())?)
}

/// Fails with `AlreadyExists` instead of overwriting.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let (a, b) = (c_path(from)?, c_path(to)?);
    // SAFETY: both are valid C strings.
    let done = check(unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    });
    match done {
        // Some drivers, such as FUSE ones, cannot do it in one step.
        Err(e) if matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS)) => {
            if exists(to) {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(from, to)
        }
        done => done,
    }
}

pub fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

pub fn writable(path: &Path) -> bool {
    c_path(path).is_ok_and(|p| {
        // SAFETY: a valid C string.
        unsafe { libc::access(p.as_ptr(), libc::W_OK) == 0 }
    })
}

/// The next stretch of `file` from `at` that holds data, so that holes stay holes in a copy.
/// `None` when only a hole is left.
pub fn next_data(file: &File, at: u64, len: u64) -> io::Result<Option<(u64, u64)>> {
    let seek = |from: u64, whence| {
        let from = i64::try_from(from).map_err(|_| io::ErrorKind::InvalidInput)?;
        // SAFETY: the descriptor is open for the whole call.
        let found = unsafe { libc::lseek(file.as_raw_fd(), from, whence) };
        u64::try_from(found).map_err(|_| io::Error::last_os_error())
    };
    let start = match seek(at, libc::SEEK_DATA) {
        Ok(start) => start,
        Err(e) if e.raw_os_error() == Some(libc::ENXIO) => return Ok(None),
        // This drive does not know about holes.
        Err(e) if e.raw_os_error() == Some(libc::EINVAL) => return Ok(Some((at, len))),
        Err(e) => return Err(e),
    };
    let end = seek(start, libc::SEEK_HOLE)?.min(len);
    Ok((start < end).then_some((start, end)))
}

/// Free bytes for this user on the drive of `path`.
pub fn free_space(path: &Path) -> io::Result<u64> {
    let path = c_path(path)?;
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: a valid C string, and `st` has room for the result.
    check(unsafe { libc::statvfs(path.as_ptr(), st.as_mut_ptr()) })?;
    // SAFETY: the call succeeded, so it filled `st`.
    let st = unsafe { st.assume_init() };
    Ok(st.f_bavail.saturating_mul(st.f_frsize))
}

pub fn user() -> u32 {
    // SAFETY: cannot fail and has no arguments.
    unsafe { libc::geteuid() }
}

/// Local time as `2026-12-23T18:30:00`.
pub fn local_time() -> String {
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: `now` and `tm` outlive the calls; a null result is checked before `tm` is read.
    let tm = unsafe {
        let now = libc::time(std::ptr::null_mut());
        if libc::localtime_r(&now, tm.as_mut_ptr()).is_null() {
            return "1970-01-01T00:00:00".into();
        }
        tm.assume_init()
    };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

pub struct Mount {
    pub id: u32,
    pub point: PathBuf,
    pub fs: String,
}

pub fn mounts() -> io::Result<Vec<Mount>> {
    Ok(parse_mounts(&fs::read("/proc/self/mountinfo")?))
}

fn parse_mounts(text: &[u8]) -> Vec<Mount> {
    let line = |line: &[u8]| {
        let mut words = line.split(|b| *b == b' ');
        let id = std::str::from_utf8(words.next()?).ok()?.parse().ok()?;
        let point = unescape(words.nth(3)?);
        let fs = words.skip_while(|w| *w != b"-").nth(1)?;
        Some(Mount {
            id,
            point: OsString::from_vec(point).into(),
            fs: String::from_utf8_lossy(fs).into_owned(),
        })
    };
    text.split(|b| *b == b'\n').filter_map(line).collect()
}

/// The kernel writes space, tab, newline and backslash as `\ooo`.
fn unescape(mut rest: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rest.len());
    while let Some((&b, tail)) = rest.split_first() {
        match tail {
            [a @ b'0'..=b'3', c @ b'0'..=b'7', d @ b'0'..=b'7', more @ ..] if b == b'\\' => {
                out.push((a - b'0') * 64 + (c - b'0') * 8 + (d - b'0'));
                rest = more;
            }
            _ => {
                out.push(b);
                rest = tail;
            }
        }
    }
    out
}

/// The mount that holds `path`, which has no links in it.
pub fn mount_of<'a>(mounts: &'a [Mount], path: &Path) -> Option<&'a Mount> {
    mounts
        .iter()
        .filter(|m| path.starts_with(&m.point))
        // Of two on the same folder the later one hides the other.
        .max_by_key(|m| m.point.as_os_str().len())
}

/// Not real files: looking through them is useless and can hang.
pub fn is_virtual(fs: &str) -> bool {
    matches!(
        fs,
        "proc"
            | "sysfs"
            | "devtmpfs"
            | "devpts"
            | "cgroup"
            | "cgroup2"
            | "securityfs"
            | "debugfs"
            | "tracefs"
            | "configfs"
            | "fusectl"
            | "pstore"
            | "bpf"
            | "mqueue"
            | "hugetlbfs"
            | "autofs"
            | "binfmt_misc"
            | "efivarfs"
            | "nsfs"
            | "fuse.portal"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounts_are_read() {
        let all = parse_mounts(
            b"30 1 253:1 / / rw shared:1 - ext4 /dev/mapper/vg-root rw
39 30 8:17 / /media/My\\040Disk\\134 rw - fuseblk /dev/sdb1 rw
40 30 0:5 / /proc rw,nosuid shared:2 master:1 - proc proc rw
41 39 8:18 / /media/My\\040Disk\\134 rw - ext4 /dev/sdc1 rw
garbage
",
        );
        assert_eq!(all.len(), 4);
        let of = |p: &str| mount_of(&all, Path::new(p)).map(|m| m.id);
        assert_eq!(of("/home/a"), Some(30));
        assert_eq!(of("/media/My Disk\\/x"), Some(41));
        assert_eq!(of("/process"), Some(30));
        assert_eq!(all[2].fs, "proc");
    }
}
