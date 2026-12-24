//! Browsing and changing files, and moving them between the PC and a browser.
//!
//! **Paths** are absolute, without `.` and `..`. Linux names are bytes, so a path is sent as text in
//! which every byte that is not part of valid UTF-8 is written as NUL and two hex digits (`\0ff`).
//! NUL cannot occur in a real path, so this never clashes and ordinary paths stay as they are.
//! [`encode`] and [`decode`] do it. Show such a byte as `�`.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Millis;

/// The most bytes one `Read` or `Write` carries.
pub const PIECE: u64 = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Req {
    State,
    /// Answered with `Places`.
    Places,
    /// `None` is the home folder. Answered with `Folder`; the rest of a large one comes with `More`.
    List {
        folder: Option<String>,
    },
    More {
        id: u64,
        from: usize,
    },
    /// Size of files and whole folders, within a few seconds. Answered with `Sizes`.
    Measure {
        paths: Vec<String>,
    },
    /// Names below `folder` that contain `text`. Answered with `Id`. Ends by itself when nobody
    /// asks for `Found` any more.
    Search {
        folder: String,
        text: String,
        hidden: bool,
    },
    /// Waits up to a second for something new after the first `from` hits.
    Found {
        id: u64,
        from: usize,
    },
    StopSearch {
        id: u64,
    },
    /// Answered with `Path`, like `Rename`.
    NewFolder {
        folder: String,
        name: String,
    },
    Rename {
        path: String,
        name: String,
    },
    /// Starts a job and answers with its `Id`, like `Move` and `Delete`.
    Copy {
        paths: Vec<String>,
        to: String,
    },
    Move {
        paths: Vec<String>,
        to: String,
    },
    Delete {
        paths: Vec<String>,
        /// Otherwise to the trash.
        permanent: bool,
    },
    /// For a job that is `Asking`.
    Answer {
        job: u64,
        clash: OnClash,
        /// Also for every later clash in this job.
        all: bool,
    },
    /// Stops a running job, or takes a finished one off the list.
    Cancel {
        job: u64,
    },
    /// Answered with `File`.
    Open {
        path: String,
    },
    /// Answered with `Data`. Fails when `path` is no longer the file that was opened.
    Read {
        path: String,
        file: FileId,
        offset: u64,
        len: u64,
    },
    /// Answered with `Upload`.
    Upload {
        folder: String,
        name: String,
        size: u64,
    },
    /// Base64. A piece that was already written is not written again. Answered with `Received`.
    Write {
        id: u64,
        offset: u64,
        data: String,
    },
    /// Gives the complete file its name. Answered with `Path`, or `Exists` when `clash` is `Ask`
    /// and the name is taken.
    Finish {
        id: u64,
        clash: OnClash,
    },
    StopUpload {
        id: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", content = "data", rename_all = "snake_case")]
pub enum Reply {
    State(State),
    Done,
    Id(u64),
    Path(String),
    Places(Places),
    Folder(Folder),
    More(Vec<Entry>),
    Sizes(Sizes),
    Found(Found),
    File(OpenFile),
    Data(String),
    Upload { id: u64, exists: bool },
    Received(u64),
    Exists,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnClash {
    Ask,
    /// The item that is there goes to the trash.
    Replace,
    KeepBoth,
    Skip,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Places {
    pub home: String,
    /// The folders with the deleted items, the one of the home folder first.
    pub trash: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    pub path: String,
    /// For `More`.
    pub id: u64,
    pub total: usize,
    /// The folder holds more than DeskRoost lists.
    pub cut: bool,
    pub writable: bool,
    /// Deleting here is always permanent.
    pub trash: bool,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Folder,
    File,
    /// A link whose target is missing or cannot be reached.
    Broken,
    /// A device, pipe or socket.
    Other,
}

/// `kind`, `size` and `modified` of a link are those of its target.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    pub size: u64,
    pub modified: Millis,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    pub writable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sizes {
    /// In the order of the paths, `None` where nothing could be read.
    pub each: Vec<Option<u64>>,
    /// Everything was counted in time. Otherwise the numbers are too low.
    pub complete: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Found {
    /// `name` is the path below the searched folder.
    pub hits: Vec<Entry>,
    pub looked_at: u64,
    pub done: bool,
    /// Stopped at the limit.
    pub cut: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenFile {
    pub name: String,
    pub size: u64,
    pub file: FileId,
}

/// Not for a browser: the numbers can be too large for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileId {
    pub device: u64,
    pub inode: u64,
}

/// Pushed whole on every change while someone watches this PC. Keep it small.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// Running ones and the last finished ones, oldest first.
    pub jobs: Vec<Job>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: u64,
    pub kind: JobKind,
    /// The name of the first item.
    pub first: String,
    pub items: usize,
    /// The folder the items come from.
    pub from: String,
    pub to: Option<String>,
    /// `done` and `total` are bytes. Otherwise they count files and folders.
    pub bytes: bool,
    pub done: u64,
    pub total: Option<u64>,
    pub status: JobStatus,
    /// Items that were left alone, and why. The first few; `failed` counts all.
    pub problems: Vec<String>,
    pub failed: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Copy,
    Move,
    Trash,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum JobStatus {
    Counting,
    Running,
    /// `to` already has an item with this name.
    Asking {
        name: String,
        folder: bool,
        /// Replacing is not possible, for example because it is the same item.
        only_beside: bool,
    },
    Done,
    Cancelled,
}

pub fn encode(path: impl AsRef<OsStr>) -> String {
    let mut out = String::new();
    for part in path.as_ref().as_bytes().utf8_chunks() {
        out.push_str(part.valid());
        for b in part.invalid() {
            out.push_str(&format!("\0{b:02x}"));
        }
    }
    out
}

/// The bytes of one name or path, or `None` when nothing encodes to this text.
fn decode_bytes(text: &str) -> Option<Vec<u8>> {
    let mut parts = text.split('\0');
    let mut out = parts.next()?.as_bytes().to_vec();
    for part in parts {
        let byte = u8::from_str_radix(part.get(..2)?, 16).ok()?;
        out.push(byte);
        out.extend_from_slice(part.get(2..)?.as_bytes());
    }
    (encode(OsStr::from_bytes(&out)) == text).then_some(out)
}

/// Refuses relative paths and `..`.
pub fn decode(text: &str) -> Option<PathBuf> {
    let bytes = decode_bytes(text)?;
    let path = Path::new(OsStr::from_bytes(&bytes));
    let plain = path
        .components()
        .all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
    // Collected again, so that `/a//b/` and `/a/b` are the same.
    (path.is_absolute() && plain).then(|| path.components().collect())
}

/// One name, without a folder.
pub fn decode_name(text: &str) -> Option<std::ffi::OsString> {
    let bytes = decode_bytes(text)?;
    let good = !matches!(bytes.as_slice(), b"" | b"." | b"..") && !bytes.contains(&b'/');
    good.then(|| OsStr::from_bytes(&bytes).to_owned())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn every_path_survives() {
        for bytes in [
            &b"/home/a/plain.txt"[..],
            b"/caf\xc3\xa9/\xff\xfe.txt",
            b"/half \xe2\x82",
            b"/new\nline/\xf0\x9f\xa6\x80",
        ] {
            let path = Path::new(OsStr::from_bytes(bytes));
            assert_eq!(decode(&encode(path)).unwrap(), path);
        }
        assert_eq!(encode("/a b/é"), "/a b/é");
        assert_eq!(encode(OsStr::from_bytes(b"\xff1")), "\0ff1");
    }

    #[test]
    fn other_texts_are_refused() {
        for bad in [
            "",
            "a/b",
            "/a/../b",
            "/a/./../b",
            "/\0",
            "/\0f",
            "/\0zz",
            "/\x0041",
            "/\0é",
        ] {
            assert_eq!(decode(bad), None, "{bad:?}");
        }
        for bad in ["", ".", "..", "a/b", "\x002f", "\x0000"] {
            assert_eq!(decode_name(bad), None, "{bad:?}");
        }
        assert_eq!(decode("/a//b/").unwrap(), Path::new("/a/b"));
        assert_eq!(decode_name("...").unwrap(), "...");
    }
}
