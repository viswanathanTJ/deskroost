//! Names as people read them, and errors as sentences.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};

pub fn show(name: impl AsRef<OsStr>) -> String {
    name.as_ref().to_string_lossy().into_owned()
}

/// Goes after "could not … :".
pub fn why(e: &io::Error) -> String {
    use io::ErrorKind as K;
    match e.kind() {
        K::NotFound => "it no longer exists",
        K::PermissionDenied => "you do not have permission",
        K::StorageFull => "the drive is full",
        K::QuotaExceeded => "your space on this drive is used up",
        K::ReadOnlyFilesystem => "the drive is read only",
        K::NotADirectory => "it is not a folder",
        K::AlreadyExists => "something with this name is already there",
        K::InvalidFilename => "the name is too long",
        K::ResourceBusy => "it is in use",
        K::FileTooLarge => "the file is too large for this drive",
        _ => return e.to_string(),
    }
    .into()
}

const LONGEST: usize = 255;

/// `notes.txt` as `notes (2).txt`. A folder has no ending to keep.
pub fn beside(name: &OsStr, number: u32, folder: bool) -> OsString {
    let bytes = name.as_bytes();
    let dot = |b: &[u8]| b.iter().rposition(|c| *c == b'.').filter(|i| *i > 0);
    let mut cut = if folder { None } else { dot(bytes) }.unwrap_or(bytes.len());
    if bytes[..cut].ends_with(b".tar") && cut > 4 {
        cut -= 4;
    }
    // A long "ending" is just a name with a dot in it.
    if bytes.len() - cut > 20 {
        cut = bytes.len();
    }
    let (stem, ending) = bytes.split_at(cut);
    let mark = format!(" ({number})");
    let mut keep = stem.len().min(LONGEST - mark.len() - ending.len());
    // Not in the middle of a character.
    while keep < stem.len() && keep > 0 && stem[keep] & 0xc0 == 0x80 {
        keep -= 1;
    }
    OsString::from_vec([&stem[..keep], mark.as_bytes(), ending].concat())
}

/// Everything but letters, digits, `-._~` and the bytes in `also` as `%XX`.
pub fn percent(bytes: &[u8], also: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) || also.contains(&b) {
            out.push(b.into());
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_beside() {
        let b = |n: &str, folder| show(beside(OsStr::new(n), 2, folder));
        assert_eq!(b("notes.txt", false), "notes (2).txt");
        assert_eq!(b("a.tar.gz", false), "a (2).tar.gz");
        assert_eq!(b(".bashrc", false), ".bashrc (2)");
        assert_eq!(b("v1.2", true), "v1.2 (2)");
        assert_eq!(b("Makefile", false), "Makefile (2)");
        assert_eq!(b(".tar.gz", false), ".tar (2).gz");
        let long = b(&format!("{}.txt", "é".repeat(125)), false);
        assert!(long.len() <= 255 && long.ends_with("é (2).txt"), "{long}");
    }
}
