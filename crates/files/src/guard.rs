//! What may not be moved, renamed or deleted.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use deskroost_proto::ApiError;

use crate::names::{show, why};
use crate::sys::{self, Mount};

/// An item by its real folder, so that links in the path cannot hide what it is. The item itself
/// may be a link.
#[derive(Debug, Clone)]
pub struct Item {
    pub folder: PathBuf,
    pub name: OsString,
}

impl Item {
    pub fn at(path: &Path) -> Result<Self, String> {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return Err("“/” holds the whole PC and cannot be changed".into());
        };
        let folder = folder
            .canonicalize()
            .map_err(|e| format!("“{}”: {}", show(name), why(&e)))?;
        Ok(Self {
            folder,
            name: name.into(),
        })
    }

    pub fn path(&self) -> PathBuf {
        self.folder.join(&self.name)
    }
}

pub struct Guard {
    /// As given and without links.
    homes: Vec<PathBuf>,
}

impl Guard {
    pub fn new(home: &Path) -> Self {
        let mut homes = vec![home.to_owned()];
        homes.extend(home.canonicalize());
        Self { homes }
    }

    pub fn changeable(&self, path: &Path, mounts: &[Mount]) -> Result<Item, String> {
        let item = Item::at(path)?;
        let path = item.path();
        let name = show(&item.name);
        if self.homes.contains(&path) {
            return Err(format!(
                "“{name}” is your home folder and cannot be moved or deleted"
            ));
        }
        if self.homes.iter().any(|h| h.starts_with(&path)) {
            return Err(format!(
                "“{name}” contains your home folder and cannot be moved or deleted"
            ));
        }
        if mounts.iter().any(|m| m.point == path) {
            return Err(format!(
                "“{name}” is a drive and cannot be moved or deleted"
            ));
        }
        if mounts.iter().any(|m| m.point.starts_with(&path)) {
            return Err(format!(
                "“{name}” contains a drive and cannot be moved or deleted"
            ));
        }
        Ok(item)
    }

    /// For one item, with the drives as they are now.
    pub fn check(&self, path: &Path) -> Result<Item, String> {
        let mounts = sys::mounts().map_err(|e| format!("cannot read the list of drives: {e}"))?;
        self.changeable(path, &mounts)
    }

    pub fn check_all(&self, paths: &[PathBuf]) -> Result<(), ApiError> {
        let mounts = sys::mounts().map_err(|e| {
            tracing::error!("cannot read the list of drives: {e}");
            ApiError::Internal
        })?;
        for path in paths {
            self.changeable(path, &mounts)
                .map_err(ApiError::BadRequest)?;
        }
        Ok(())
    }
}
