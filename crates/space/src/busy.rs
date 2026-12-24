//! Which files and folders running programs use.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Only programs of this user can be looked into, and only they matter in this user's home.
pub struct Busy(BTreeSet<PathBuf>);

impl Busy {
    pub fn now() -> Self {
        let mut paths = BTreeSet::new();
        let Ok(all) = std::fs::read_dir("/proc") else {
            return Self(paths);
        };
        let me = std::process::id().to_string();
        for process in all.flatten() {
            let name = process.file_name();
            let number = name.as_bytes().iter().all(u8::is_ascii_digit);
            if !number || name == me.as_str() {
                continue;
            }
            // Any of these fails when the program ends meanwhile or belongs to somebody else.
            let at = process.path();
            paths.extend(["exe", "cwd"].iter().flat_map(|l| at.join(l).read_link()));
            if let Ok(open) = std::fs::read_dir(at.join("fd")) {
                paths.extend(open.flatten().flat_map(|f| f.path().read_link()));
            }
            let words = std::fs::read(at.join("cmdline")).unwrap_or_default();
            let words = words.split(|b| *b == 0).filter(|w| w.starts_with(b"/"));
            paths.extend(words.map(|w| PathBuf::from(OsStr::from_bytes(w))));
            let maps = std::fs::read(at.join("maps")).unwrap_or_default();
            let mapped = maps.split(|b| *b == b'\n').filter_map(|line| {
                let start = line.iter().position(|b| *b == b'/')?;
                Some(PathBuf::from(OsStr::from_bytes(&line[start..])))
            });
            paths.extend(mapped);
        }
        Self(paths)
    }

    /// Something at or below `path` is in use.
    pub fn uses(&self, path: &Path) -> bool {
        // Paths sort by their parts, so everything below `path` follows it directly.
        let next = self.0.range(path.to_path_buf()..).next();
        next.is_some_and(|p| p.starts_with(path))
    }
}
