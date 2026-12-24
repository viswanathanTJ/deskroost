//! The trash of the desktop: <https://specifications.freedesktop.org/trash-spec/1.0/>.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::guard::Item;
use crate::names::{percent, show, why};
use crate::sys::{self, Mount};

pub struct Trash {
    home: PathBuf,
    user: u32,
}

/// An item that is in the trash now.
pub struct Trashed {
    from: PathBuf,
    now: PathBuf,
    info: PathBuf,
}

impl Trashed {
    pub fn undo(self) {
        match sys::rename_new(&self.now, &self.from) {
            Ok(()) => drop(fs::remove_file(self.info)),
            Err(e) => tracing::warn!("an item stays in the trash: {e}"),
        }
    }
}

impl Trash {
    pub fn new(home: PathBuf) -> Self {
        Self {
            home,
            user: sys::user(),
        }
    }

    /// Every folder with deleted items that exists; the one of the home folder in any case.
    pub fn folders(&self, mounts: &[Mount]) -> Vec<PathBuf> {
        let others = mounts
            .iter()
            .filter(|m| !sys::is_virtual(&m.fs))
            .flat_map(|m| self.on_drive(&m.point))
            .map(|t| t.join("files"))
            .filter(|f| f.is_dir());
        let mut all = vec![self.home.join("files")];
        for folder in others {
            if !all.contains(&folder) {
                all.push(folder);
            }
        }
        all
    }

    fn on_drive(&self, top: &Path) -> [PathBuf; 2] {
        [
            top.join(".Trash").join(self.user.to_string()),
            top.join(format!(".Trash-{}", self.user)),
        ]
    }

    /// Whether `path` is one of the trash folders or in one.
    pub fn holds(&self, path: &Path, mounts: &[Mount]) -> bool {
        let real = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        let home = self
            .home
            .canonicalize()
            .unwrap_or_else(|_| self.home.clone());
        real.starts_with(&home)
            || sys::mount_of(mounts, &real)
                .is_some_and(|m| self.on_drive(&m.point).iter().any(|t| real.starts_with(t)))
    }

    /// Takes the note about a deleted item away once the item itself has left the trash.
    pub fn forget(&self, item: &Item) {
        let trash = item.folder.parent().filter(|t| {
            item.folder.ends_with("files")
                && (self.home.canonicalize().is_ok_and(|h| h == **t)
                    || t.file_name() == Some(OsStr::new(&format!(".Trash-{}", self.user)))
                    || t.ends_with(format!(".Trash/{}", self.user)))
        });
        if let Some(trash) = trash {
            let _ = fs::remove_file(trash.join("info").join(info_name(&item.name)));
        }
    }

    pub fn put(&self, item: &Item, mounts: &[Mount]) -> Result<Trashed, String> {
        let from = item.path();
        let (trash, noted) = self.for_item(&from, item, mounts)?;
        let folder = show(&trash);
        let fail = |e: io::Error| format!("the trash in {folder} cannot be used: {}", why(&e));
        let noted = percent(noted.as_os_str().as_bytes(), b"/");
        for number in 1..10_000 {
            let name = if number == 1 {
                item.name.clone()
            } else {
                crate::names::beside(&item.name, number, false)
            };
            let info = trash.join("info").join(info_name(&name));
            // Making the note first reserves the name, as the specification asks.
            let mut note = match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&info)
            {
                Ok(note) => note,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(fail(e)),
            };
            let text = format!(
                "[Trash Info]\nPath={noted}\nDeletionDate={}\n",
                sys::local_time()
            );
            let now = trash.join("files").join(&name);
            let moved = note
                .write_all(text.as_bytes())
                .and_then(|()| sys::rename_new(&from, &now));
            match moved {
                Ok(()) => return Ok(Trashed { from, now, info }),
                Err(e) => {
                    let _ = fs::remove_file(&info);
                    if e.kind() != io::ErrorKind::AlreadyExists {
                        return Err(why(&e));
                    }
                }
            }
        }
        Err("the trash has too many items with this name".into())
    }

    /// The trash on the drive of the item, and the path to note in it.
    fn for_item(
        &self,
        from: &Path,
        item: &Item,
        mounts: &[Mount],
    ) -> Result<(PathBuf, PathBuf), String> {
        let drive = sys::mount_of(mounts, &item.folder).ok_or("its drive is not known")?;
        // The home trash may not exist yet, so its drive is that of the folder that will hold it.
        let known = self.home.ancestors().find_map(|p| p.canonicalize().ok());
        let home_drive = known.and_then(|p| sys::mount_of(mounts, &p));
        if home_drive.is_some_and(|m| m.id == drive.id) {
            make(&self.home).map_err(|e| format!("the trash cannot be made: {}", why(&e)))?;
            return Ok((self.home.clone(), from.to_owned()));
        }
        let noted = from.strip_prefix(&drive.point).unwrap_or(from).to_owned();
        let [shared, own] = self.on_drive(&drive.point);
        // A shared trash folder counts only when nobody can take away what others put there.
        let safe = fs::symlink_metadata(drive.point.join(".Trash"))
            .is_ok_and(|m| m.is_dir() && m.mode() & 0o1000 != 0);
        if safe && make(&shared).is_ok() && self.is_mine(&shared) {
            return Ok((shared, noted));
        }
        if make(&own).is_ok() && self.is_mine(&own) {
            return Ok((own, noted));
        }
        Err(format!(
            "there is no trash you can use on the drive {}, so it can only be deleted permanently",
            show(&drive.point)
        ))
    }

    fn is_mine(&self, trash: &Path) -> bool {
        fs::symlink_metadata(trash).is_ok_and(|m| m.is_dir() && m.uid() == self.user)
    }
}

fn info_name(name: &OsStr) -> OsString {
    let mut info = name.to_owned();
    info.push(".trashinfo");
    info
}

fn make(trash: &Path) -> io::Result<()> {
    for part in ["files", "info"] {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(trash.join(part))?;
    }
    Ok(())
}
