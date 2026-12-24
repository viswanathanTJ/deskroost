//! What fills a drive, and cleaning it up.
//!
//! Sizes are the space taken on the drive, not the length of the files.

use serde::{Deserialize, Serialize};

use crate::Millis;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Req {
    State,
    /// One folder out of the newest scan that holds it. `None` is the home folder.
    Folder {
        path: Option<String>,
    },
    /// Measures everything below a folder, on its own drive only.
    Scan {
        path: Option<String>,
    },
    CancelScan,
    /// Finds what can be cleaned up. `days` is how long something must be unused to count as old.
    Look {
        days: u32,
    },
    /// Writes down everything that would be removed from these groups.
    DryRun {
        groups: Vec<String>,
        days: u32,
    },
    /// A part of the list of the last dry run.
    Plan {
        id: Millis,
        from: usize,
    },
    DropPlan,
    /// Removes what the dry run listed, except the items with these numbers.
    Remove {
        id: Millis,
        skip: Vec<u32>,
    },
    /// Stops looking, a dry run or a removal.
    CancelClean,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", content = "data", rename_all = "snake_case")]
pub enum Reply {
    State(Box<State>),
    /// `None` when no scan holds this folder.
    Folder(Option<Folder>),
    Plan(PlanPage),
    Done,
}

/// Pushed whole on every change while someone watches this PC. Keep it small.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub home: String,
    pub scan: Option<Box<Scan>>,
    /// Why the last scan gave no result.
    pub scan_error: Option<String>,
    /// Finished scans, newest first.
    pub scans: Vec<Scanned>,
    pub clean: Box<Clean>,
}

/// A running scan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scan {
    pub root: String,
    pub started: Millis,
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
    /// About how many bytes there are in total, when that can be known.
    pub expected: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scanned {
    pub root: String,
    pub at: Millis,
    pub took_ms: u64,
    pub bytes: u64,
    pub files: u64,
    pub folders: u64,
    /// Folders that could not be read, so their contents are not counted.
    pub denied: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    pub path: String,
    pub scan: Scanned,
    pub bytes: u64,
    pub files: u64,
    pub folders: u64,
    /// Largest first.
    pub entries: Vec<Entry>,
    /// What `entries` leaves out.
    pub other_folders: Rest,
    pub other_files: Rest,
    /// The first folders of the whole scan that could not be read.
    pub denied: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rest {
    pub count: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Folder,
    File,
    /// Another drive starts here; its contents are not counted.
    Drive,
    /// No permission to look inside.
    Denied,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
    pub bytes: u64,
    /// Files below a folder.
    pub files: u64,
    /// Sizes of the largest things inside a large folder, for the picture.
    pub inside: Vec<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Clean {
    /// `None` until someone looks.
    pub found: Option<Found>,
    pub work: Option<Work>,
    pub plan: Option<PlanInfo>,
    pub result: Option<Removed>,
    /// Why the last step gave no result.
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub at: Millis,
    pub days: u32,
    pub groups: Vec<Group>,
    /// Only an administrator can clean these, so they are shown with the command.
    pub manual: Vec<Manual>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub place: String,
    /// What happens after removal.
    pub after: String,
    /// Selected at first. Never for anything that may hold the user's own work.
    pub preselect: bool,
    pub items: u64,
    pub files: u64,
    pub bytes: u64,
    /// Items that will not be touched, for example because a program uses them.
    pub left_out: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manual {
    pub name: String,
    pub about: String,
    pub command: String,
    /// `None` when the size cannot be read.
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Looking,
    DryRun,
    Removing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Work {
    pub step: Step,
    pub files: u64,
    pub bytes: u64,
    pub of_files: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanInfo {
    pub id: Millis,
    pub groups: Vec<String>,
    pub days: u32,
    pub items: u64,
    pub files: u64,
    /// What removal gives back.
    pub bytes: u64,
    /// Taken by files that also have a name elsewhere, so removal does not give it back.
    pub shared: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanPage {
    pub items: Vec<PlanItem>,
    pub total: usize,
    /// The first things that stay, and why.
    pub left_out: Vec<Kept>,
    pub left_out_total: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanItem {
    pub number: u32,
    pub group: String,
    pub path: String,
    pub files: u64,
    pub bytes: u64,
    /// Newest change that was found, for groups that depend on age.
    pub last_used: Option<Millis>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    pub path: String,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Removed {
    pub at: Millis,
    pub items: u64,
    pub files: u64,
    /// Counted from the files whose last name was removed.
    pub freed: u64,
    pub cancelled: bool,
    pub kept: Vec<Kept>,
    pub kept_total: u64,
}
