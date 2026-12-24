//! Unfinished copies and uploads. Each has a hidden name next to its final place, and a note in
//! DeskRoost's own folder, so that whatever a crash leaves behind is removed at the next start.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use crate::sys::Dir;
use crate::tree;

const PREFIX: &str = ".deskroost-part-";

pub struct Parts {
    notes: PathBuf,
}

/// Removes what it stands for when dropped, unless [`Part::placed`] was called.
pub struct Part {
    pub folder: Dir,
    pub name: OsString,
    note: PathBuf,
    placed: bool,
}

impl Parts {
    pub fn open(data: &Path) -> io::Result<Self> {
        let notes = data.join("files-parts");
        fs::create_dir_all(&notes)?;
        let left: Vec<_> = fs::read_dir(&notes)?
            .map(|e| Ok(e?.path()))
            .collect::<io::Result<_>>()?;
        if !left.is_empty() {
            std::thread::Builder::new()
                .name("files-tidy".into())
                .spawn(move || left.iter().for_each(|note| tidy(note)))?;
        }
        Ok(Self { notes })
    }

    /// `folder` has no links in it.
    pub fn claim(&self, folder: &Path) -> io::Result<Part> {
        let id = format!("{:016x}", rand::random::<u64>());
        let name = OsString::from(format!("{PREFIX}{id}"));
        let dir = Dir::open(folder)?;
        let note = self.notes.join(id);
        fs::write(&note, folder.join(&name).as_os_str().as_bytes())?;
        Ok(Part {
            folder: dir,
            name,
            note,
            placed: false,
        })
    }
}

impl Part {
    pub fn path(&self) -> PathBuf {
        self.folder.at(&self.name)
    }

    /// It has its final name now.
    pub fn placed(mut self) {
        self.placed = true;
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if !self.placed && !gone(tree::discard(&self.folder, &self.name)) {
            // The note stays, so the next start tries again.
            tracing::warn!("an unfinished file could not be removed");
            return;
        }
        let _ = fs::remove_file(&self.note);
    }
}

fn gone(removed: io::Result<()>) -> bool {
    match removed {
        Ok(()) => true,
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    }
}

fn tidy(note: &Path) {
    let Ok(bytes) = fs::read(note) else { return };
    let path = PathBuf::from(OsString::from_vec(bytes));
    let ours = path
        .file_name()
        .filter(|n| n.as_bytes().starts_with(PREFIX.as_bytes()));
    let done = match (path.parent(), ours) {
        // A missing folder can be a drive that is not attached now, so the note stays.
        (Some(folder), Some(name)) => {
            Dir::open(folder).is_ok_and(|folder| gone(tree::discard(&folder, name)))
        }
        _ => true,
    };
    if done {
        let _ = fs::remove_file(note);
    }
}
