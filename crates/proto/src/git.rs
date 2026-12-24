//! What changed in a folder under git. Only looks: nothing here changes a repository.
//!
//! Paths are written as in [`crate::files`]. Those of changes are relative to the root.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Req {
    State {
        folder: String,
    },
    /// All that changed in one file since the last commit, staged or not.
    Diff {
        folder: String,
        path: String,
        /// Its name before, as in [`Change::from`].
        #[serde(default)]
        from: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", content = "data", rename_all = "snake_case")]
pub enum Reply {
    State(State),
    /// The folder is not under git.
    None,
    /// git is not installed.
    Missing,
    Diff(Diff),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// Absolute.
    pub root: String,
    /// `None` when no branch is checked out.
    pub branch: Option<String>,
    /// Commits that the branch it follows does not have, and the other way round.
    pub ahead: u32,
    pub behind: u32,
    /// There is a commit to compare with.
    pub commits: bool,
    pub changes: Vec<Change>,
    /// There are more changes than these.
    pub cut: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub path: String,
    pub what: What,
    /// The name before a rename.
    pub from: Option<String>,
    /// All of it is staged.
    pub staged: bool,
    /// Lines. `None` for data, new files and conflicts.
    pub added: Option<u32>,
    pub removed: Option<u32>,
    /// A repository of its own that this one does not know. git names only the folder.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub folder: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Changed,
    Added,
    Deleted,
    Renamed,
    /// Not known to git yet.
    New,
    Conflict,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Diff {
    /// As `git diff` writes it. Empty when nothing changed.
    pub text: String,
    pub binary: bool,
    /// The rest is too long to show.
    pub cut: bool,
}
