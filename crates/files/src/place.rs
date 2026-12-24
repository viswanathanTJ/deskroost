//! Giving something its final name without ever overwriting.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::Path;

use crate::guard::{Guard, Item};
use crate::names::{show, why};
use crate::sys::{self, Dir};
use crate::trash::Trash;
use crate::tree;

/// What every part that changes files needs.
pub struct Tools {
    pub guard: Guard,
    pub trash: Trash,
    pub parts: crate::parts::Parts,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum How {
    /// Only when the name is free.
    New,
    Replace,
    Beside,
}

pub enum Failed {
    /// Source and target are on different drives. Nothing was changed.
    OtherDrive,
    /// A whole sentence.
    Because(String),
}

impl Tools {
    /// Renames `from` to `name` in `folder` and returns the name it got, or `None` when the name is
    /// taken. With `Replace` the old item goes to the trash, and comes back if the rename fails.
    pub fn put(
        &self,
        from: &Path,
        folder: &Path,
        name: &OsStr,
        is_folder: bool,
        how: How,
    ) -> Result<Option<OsString>, Failed> {
        let text = |e: io::Error| Failed::Because(format!("“{}”: {}", show(name), why(&e)));
        let dir = Dir::open(folder).map_err(text)?;
        let mut new = name.to_owned();
        let mut trashed = None;
        if sys::exists(&dir.at(&new)) {
            match how {
                How::New => return Ok(None),
                How::Beside => {
                    new = tree::free_name(&dir, name, is_folder)
                        .ok_or_else(|| text(io::ErrorKind::AlreadyExists.into()))?;
                }
                How::Replace => {
                    let old = Item {
                        folder: folder.to_owned(),
                        name: new.clone(),
                    };
                    trashed = Some(self.to_trash(&old.path()).map_err(Failed::Because)?);
                }
            }
        }
        match sys::rename_new(from, &dir.at(&new)) {
            Ok(()) => {
                if let Err(e) = dir.sync() {
                    tracing::debug!("cannot sync a folder: {e}");
                }
                Ok(Some(new))
            }
            Err(e) => {
                if let Some(t) = trashed {
                    t.undo();
                }
                match e.kind() {
                    io::ErrorKind::AlreadyExists => Ok(None),
                    io::ErrorKind::CrossesDevices => Err(Failed::OtherDrive),
                    _ => Err(text(e)),
                }
            }
        }
    }

    pub fn to_trash(&self, path: &Path) -> Result<crate::trash::Trashed, String> {
        let mounts = sys::mounts().map_err(|e| format!("cannot read the list of drives: {e}"))?;
        let item = self.guard.changeable(path, &mounts)?;
        self.trash
            .put(&item, &mounts)
            .map_err(|e| format!("“{}”: {e}", show(&item.name)))
    }
}
