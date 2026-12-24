use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// Kernel files can hold any bytes, for example in process names.
pub fn read(path: &Path) -> io::Result<String> {
    Ok(match String::from_utf8(fs::read(path)?) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    })
}

pub fn number<T: FromStr>(path: &Path) -> Option<T> {
    read(path).ok()?.trim().parse().ok()
}

/// Sorted, and empty when the folder does not exist, which is normal for hardware a PC lacks.
pub fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
        .collect();
    found.sort();
    found
}

#[cfg(test)]
pub mod testing {
    #![allow(clippy::unwrap_used)]
    use std::path::Path;

    /// An invented /proc or /sys.
    pub struct Tree(tempfile::TempDir);

    impl Tree {
        pub fn new() -> Self {
            Self(tempfile::tempdir().unwrap())
        }
        pub fn path(&self) -> &Path {
            self.0.path()
        }
        pub fn file(&self, path: &str, content: impl AsRef<[u8]>) {
            let p = self.0.path().join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, content).unwrap();
        }
        pub fn link(&self, path: &str, target: &str) {
            let p = self.0.path().join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            let _ = std::fs::remove_file(&p);
            std::os::unix::fs::symlink(target, p).unwrap();
        }
        pub fn remove(&self, path: &str) {
            let p = self.0.path().join(path);
            if p.is_dir() {
                std::fs::remove_dir_all(p).unwrap();
            } else {
                std::fs::remove_file(p).unwrap();
            }
        }
    }
}
