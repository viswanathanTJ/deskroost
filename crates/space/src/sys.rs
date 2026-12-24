//! Folders as open handles. A name is always looked up inside a handle and links are never followed,
//! so a folder that is swapped while we work cannot lead anywhere else.

use std::ffi::{CStr, CString, OsStr};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Folder,
    File,
    Link,
    Other,
}

#[derive(Debug, Clone, Copy)]
pub struct Meta {
    pub kind: Kind,
    pub dev: u64,
    pub ino: u64,
    pub links: u64,
    /// Length in bytes.
    pub len: u64,
    /// Space taken on the drive.
    pub bytes: u64,
    pub modified_ns: i64,
    pub accessed_ns: i64,
}

impl Meta {
    /// The same file or folder, whatever happened to its contents.
    pub fn is_same(&self, other: &Meta) -> bool {
        (self.kind, self.dev, self.ino) == (other.kind, other.dev, other.ino)
    }
}

pub struct Dir(OwnedFd);

pub struct Named {
    pub name: CString,
    /// As the folder itself says it, when it does.
    pub kind: Option<Kind>,
}

const OPEN: i32 =
    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK;

fn checked(result: i32) -> io::Result<i32> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

pub fn name(text: impl AsRef<OsStr>) -> io::Result<CString> {
    Ok(CString::new(text.as_ref().as_bytes())?)
}

fn meta(st: &libc::stat) -> Meta {
    let ns = |s: i64, n: i64| s.saturating_mul(1_000_000_000).saturating_add(n);
    Meta {
        kind: match st.st_mode & libc::S_IFMT {
            libc::S_IFDIR => Kind::Folder,
            libc::S_IFREG => Kind::File,
            libc::S_IFLNK => Kind::Link,
            _ => Kind::Other,
        },
        dev: st.st_dev,
        ino: st.st_ino,
        links: st.st_nlink,
        len: st.st_size.max(0) as u64,
        bytes: st.st_blocks.max(0) as u64 * 512,
        modified_ns: ns(st.st_mtime, st.st_mtime_nsec),
        accessed_ns: ns(st.st_atime, st.st_atime_nsec),
    }
}

impl Dir {
    /// `path` itself must not be a link; links above it are followed.
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::open_at(libc::AT_FDCWD, &name(path)?)
    }

    fn open_at(at: i32, name: &CStr) -> io::Result<Self> {
        // SAFETY: `name` ends in NUL, and a returned descriptor belongs to nobody else.
        unsafe {
            let fd = checked(libc::openat(at, name.as_ptr(), OPEN))?;
            Ok(Self(OwnedFd::from_raw_fd(fd)))
        }
    }

    pub fn child(&self, name: &CStr) -> io::Result<Self> {
        Self::open_at(self.0.as_raw_fd(), name)
    }

    /// Follows a relative path one real folder at a time.
    pub fn descend(&self, path: &Path) -> io::Result<Self> {
        let mut at = Self(self.0.try_clone()?);
        for part in path.iter() {
            at = at.child(&name(part)?)?;
        }
        Ok(at)
    }

    pub fn meta(&self) -> io::Result<Meta> {
        let mut st = MaybeUninit::<libc::stat>::uninit();
        // SAFETY: fstat fills `st` when it succeeds.
        unsafe {
            checked(libc::fstat(self.0.as_raw_fd(), st.as_mut_ptr()))?;
            Ok(meta(&st.assume_init()))
        }
    }

    pub fn meta_of(&self, name: &CStr) -> io::Result<Meta> {
        let mut st = MaybeUninit::<libc::stat>::uninit();
        let flags = libc::AT_SYMLINK_NOFOLLOW | libc::AT_NO_AUTOMOUNT;
        // SAFETY: `name` ends in NUL and fstatat fills `st` when it succeeds.
        unsafe {
            checked(libc::fstatat(
                self.0.as_raw_fd(),
                name.as_ptr(),
                st.as_mut_ptr(),
                flags,
            ))?;
            Ok(meta(&st.assume_init()))
        }
    }

    /// Hands out the names in this folder, a few thousand at a time, in the order they lie on the
    /// drive. `each` returns false to stop.
    pub fn list(&self, mut each: impl FnMut(Vec<Named>) -> bool) -> io::Result<()> {
        const PART: usize = 4096;
        // A second handle, because reading needs one of its own.
        let own = Self::open_at(self.0.as_raw_fd(), c".")?.0.into_raw_fd();
        // SAFETY: `own` is an open folder. fdopendir takes it over, or we close it on failure.
        let stream = unsafe { libc::fdopendir(own) };
        if stream.is_null() {
            let e = io::Error::last_os_error();
            // SAFETY: fdopendir failed, so the descriptor is still ours.
            drop(unsafe { OwnedFd::from_raw_fd(own) });
            return Err(e);
        }
        struct Stream(*mut libc::DIR);
        impl Drop for Stream {
            fn drop(&mut self) {
                // SAFETY: opened above and closed only here.
                unsafe { libc::closedir(self.0) };
            }
        }
        let stream = Stream(stream);
        let mut part: Vec<(u64, Named)> = Vec::new();
        loop {
            // SAFETY: errno tells the end from an error; the entry is copied before the next call.
            let entry = unsafe {
                *libc::__errno_location() = 0;
                let e = libc::readdir(stream.0);
                if e.is_null() {
                    None
                } else {
                    let name = CStr::from_ptr((*e).d_name.as_ptr());
                    let kind = match (*e).d_type {
                        libc::DT_DIR => Some(Kind::Folder),
                        libc::DT_REG => Some(Kind::File),
                        libc::DT_LNK => Some(Kind::Link),
                        libc::DT_UNKNOWN => None,
                        _ => Some(Kind::Other),
                    };
                    let name = name.to_owned();
                    Some(((*e).d_ino, Named { name, kind }))
                }
            };
            let ended = entry.is_none();
            match entry {
                Some((_, n)) if n.name.as_c_str() == c"." || n.name.as_c_str() == c".." => continue,
                Some(e) => part.push(e),
                None => {
                    let e = io::Error::last_os_error();
                    if e.raw_os_error().is_some_and(|c| c != 0) {
                        return Err(e);
                    }
                }
            }
            if part.len() == PART || (ended && !part.is_empty()) {
                part.sort_unstable_by_key(|(ino, _)| *ino);
                let names = std::mem::take(&mut part);
                if !each(names.into_iter().map(|(_, n)| n).collect()) {
                    return Ok(());
                }
            }
            if ended {
                return Ok(());
            }
        }
    }

    pub fn names(&self) -> io::Result<Vec<Named>> {
        let mut all = Vec::new();
        self.list(|mut part| {
            all.append(&mut part);
            true
        })?;
        Ok(all)
    }

    pub fn has(&self, name: &CStr) -> bool {
        self.meta_of(name).is_ok()
    }

    pub fn unlink(&self, name: &CStr) -> io::Result<()> {
        self.remove(name, 0)
    }

    /// Fails unless the folder is empty.
    pub fn remove_empty(&self, name: &CStr) -> io::Result<()> {
        self.remove(name, libc::AT_REMOVEDIR)
    }

    fn remove(&self, name: &CStr, flags: i32) -> io::Result<()> {
        // SAFETY: `name` ends in NUL.
        checked(unsafe { libc::unlinkat(self.0.as_raw_fd(), name.as_ptr(), flags) }).map(drop)
    }
}

/// Bytes in use on the drive that holds `path`.
pub fn used(path: &Path) -> io::Result<u64> {
    let path = name(path)?;
    let mut st = MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` ends in NUL and statvfs fills `st` when it succeeds.
    let st = unsafe {
        checked(libc::statvfs(path.as_ptr(), st.as_mut_ptr()))?;
        st.assume_init()
    };
    Ok(st.f_blocks.saturating_sub(st.f_bfree) * st.f_frsize)
}

/// Lets everything else on the PC go first. Applies to the calling thread only.
pub fn low_priority() {
    const WHO_PROCESS: i32 = 1;
    const IDLE_CLASS: i32 = 3 << 13;
    // SAFETY: plain system calls on this thread. A refusal only costs politeness.
    unsafe {
        let me = libc::syscall(libc::SYS_gettid) as libc::id_t;
        libc::setpriority(libc::PRIO_PROCESS, me, 19);
        libc::syscall(libc::SYS_ioprio_set, WHO_PROCESS, 0, IDLE_CLASS);
    }
}
