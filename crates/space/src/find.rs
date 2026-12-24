//! What can be cleaned up, and where it is. Nothing outside these groups is ever removed.

use std::ffi::{CStr, OsStr, OsString};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::plan::Item;
use crate::sys::{Dir, Kind, Named};

pub struct Rule {
    pub id: &'static str,
    pub name: &'static str,
    pub place: &'static str,
    pub after: &'static str,
    pub preselect: bool,
    what: What,
}

enum What {
    /// These folders as a whole.
    Folders(&'static [&'static str]),
    /// Each folder in here.
    Inside(&'static str),
    PnpmStores,
    Trash,
    OldCache,
    Projects(&'static Build),
}

/// A folder that a build tool makes next to its project file.
struct Build {
    folder: &'static CStr,
    /// One of these must be beside it.
    beside: &'static [&'static CStr],
    /// One of these must be in it, so that a folder with the same name by chance is left alone.
    proof: &'static [&'static CStr],
}

const NODE: Build = Build {
    folder: c"node_modules",
    beside: &[c"package.json"],
    proof: &[],
};
const CARGO: Build = Build {
    folder: c"target",
    beside: &[c"Cargo.toml"],
    proof: &[c".rustc_info.json", c"CACHEDIR.TAG"],
};
const PYTHON: Build = Build {
    folder: c".venv",
    beside: &[
        c"pyproject.toml",
        c"requirements.txt",
        c"setup.py",
        c"setup.cfg",
        c"Pipfile",
    ],
    proof: &[c"pyvenv.cfg"],
};
const BUILDS: [&Build; 3] = [&NODE, &CARGO, &PYTHON];

pub const RULES: &[Rule] = &[
    Rule {
        id: "npm",
        name: "npm packages",
        place: "~/.npm/_cacache",
        after: "npm downloads a package again the next time you install it.",
        preselect: true,
        what: What::Folders(&[".npm/_cacache"]),
    },
    Rule {
        id: "pnpm",
        name: "pnpm packages",
        place: "~/.local/share/pnpm/store",
        after: "Projects keep working. pnpm downloads packages again at the next install.",
        preselect: true,
        what: What::PnpmStores,
    },
    Rule {
        id: "yarn",
        name: "Yarn packages",
        place: "~/.cache/yarn",
        after: "Yarn downloads packages again at the next install.",
        preselect: true,
        what: What::Folders(&[".cache/yarn"]),
    },
    Rule {
        id: "pip",
        name: "pip packages",
        place: "~/.cache/pip",
        after: "Installed packages stay. pip downloads again at the next install.",
        preselect: true,
        what: What::Folders(&[".cache/pip"]),
    },
    Rule {
        id: "uv",
        name: "uv packages",
        place: "~/.cache/uv",
        after: "uv downloads packages again, also for tools that you start with uvx.",
        preselect: true,
        what: What::Inside(".cache/uv"),
    },
    Rule {
        id: "cargo",
        name: "Cargo packages",
        place: "~/.cargo/registry",
        after: "Cargo downloads crates again at the next build.",
        preselect: true,
        what: What::Folders(&[".cargo/registry/cache", ".cargo/registry/src"]),
    },
    Rule {
        id: "go",
        name: "Go build cache",
        place: "~/.cache/go-build",
        after: "The next Go build takes longer, because it compiles everything once.",
        preselect: true,
        what: What::Folders(&[".cache/go-build"]),
    },
    Rule {
        id: "thumbnails",
        name: "Thumbnails",
        place: "~/.cache/thumbnails",
        after: "The file manager makes small pictures again when you open a folder.",
        preselect: true,
        what: What::Folders(&[".cache/thumbnails"]),
    },
    Rule {
        id: "trash",
        name: "Trash",
        place: "~/.local/share/Trash",
        after: "Deleted files are gone for good. Check the list first.",
        preselect: false,
        what: What::Trash,
    },
    Rule {
        id: "old_cache",
        name: "Unused app caches",
        place: "~/.cache",
        after: "Apps build or download this again when they need it. Large downloads, such as models, take time.",
        preselect: false,
        what: What::OldCache,
    },
    Rule {
        id: "node_modules",
        name: "node_modules of unchanged projects",
        place: "node_modules next to package.json",
        after: "Run the install command of the project before you use it again.",
        preselect: false,
        what: What::Projects(&NODE),
    },
    Rule {
        id: "target",
        name: "Rust build output of unchanged projects",
        place: "target next to Cargo.toml",
        after: "The next build compiles everything again. Programs built there are gone too.",
        preselect: false,
        what: What::Projects(&CARGO),
    },
    Rule {
        id: "venv",
        name: "Python environments of unchanged projects",
        place: ".venv next to a project file",
        after: "Create the environment again. Packages that no project file lists must be installed by hand.",
        preselect: false,
        what: What::Projects(&PYTHON),
    },
];

/// Entries of `~/.cache` that have their own group, or belong to Claude or DeskRoost.
const NOT_OLD: [&str; 8] = [
    "pip",
    "uv",
    "yarn",
    "pnpm",
    "go-build",
    "thumbnails",
    "claude",
    "deskroost",
];

/// Everything these rules allow, not measured yet, in the order of the rules. `limit` is the moment, in nanoseconds, after
/// which something counts as used recently.
pub fn items(home: &Dir, rules: &[&'static Rule], limit: i64, stop: &AtomicBool) -> Vec<Item> {
    let mut all = Vec::new();
    let mut builds = Vec::new();
    for rule in rules {
        let mut add = |path: PathBuf| {
            if let Some(item) = whole(rule.id, &path) {
                all.push(item);
            }
        };
        match &rule.what {
            What::Folders(paths) => {
                let there = paths.iter().map(PathBuf::from);
                there.filter(|p| is_folder(home, p)).for_each(add);
            }
            What::Inside(path) => folders(home, Path::new(path)).into_iter().for_each(add),
            What::PnpmStores => {
                for store in folders(home, Path::new(".local/share/pnpm/store")) {
                    // Projects link into `links` when they share one store, and would break.
                    if !is_folder(home, &store.join("links")) {
                        add(store);
                    }
                }
            }
            What::Trash => all.extend(trash(home, rule.id)),
            What::OldCache => {
                for (name, _) in names(home, Path::new(".cache")) {
                    let text = name.to_string_lossy();
                    if NOT_OLD.contains(&&*text) || text.starts_with("claude") {
                        continue;
                    }
                    if let Some(mut item) = whole(rule.id, &Path::new(".cache").join(&name)) {
                        item.unused_since = Some(limit);
                        all.push(item);
                    }
                }
            }
            What::Projects(build) => builds.push((rule.id, *build)),
        }
    }
    if !builds.is_empty() {
        all.extend(projects(home, &builds, limit, stop));
    }
    all
}

fn whole(group: &'static str, path: &Path) -> Option<Item> {
    Some(Item {
        group,
        parent: path.parent()?.into(),
        name: path.file_name()?.into(),
        quiet: path.into(),
        ..Item::default()
    })
}

fn is_folder(home: &Dir, path: &Path) -> bool {
    home.descend(path).is_ok()
}

/// Empty when there is no such folder, or when a link stands in the way.
fn names(home: &Dir, path: &Path) -> Vec<(OsString, Kind)> {
    let read = || -> io::Result<Vec<_>> {
        let dir = home.descend(path)?;
        let mut all = Vec::new();
        for n in dir.names()? {
            if let Ok(meta) = dir.meta_of(&n.name) {
                all.push((OsStr::from_bytes(n.name.to_bytes()).into(), meta.kind));
            }
        }
        all.sort_by(|a: &(OsString, _), b| a.0.cmp(&b.0));
        Ok(all)
    };
    read().unwrap_or_default()
}

fn folders(home: &Dir, path: &Path) -> Vec<PathBuf> {
    let all = names(home, path).into_iter();
    all.filter(|(_, kind)| *kind == Kind::Folder)
        .map(|(name, _)| path.join(name))
        .collect()
}

fn trash(home: &Dir, group: &'static str) -> Vec<Item> {
    let base = Path::new(".local/share/Trash");
    let info = base.join("info");
    let notes = names(home, &info);
    let files = names(home, &base.join("files")).into_iter();
    files
        .filter_map(|(name, _)| {
            let mut note = name.clone();
            note.push(".trashinfo");
            let known = notes.binary_search_by(|(n, _)| n.cmp(&note)).is_ok();
            let mut item = whole(group, &base.join("files").join(&name))?;
            item.note = known.then(|| (info.clone(), note));
            Some(item)
        })
        .collect()
}

struct Place {
    path: PathBuf,
    /// The git project around it: its folder and its last git action.
    git: Option<(PathBuf, i64)>,
}

/// Build output below the home folder. Hidden folders are not searched, so tools and settings that
/// live there are never offered.
fn projects(
    home: &Dir,
    builds: &[(&'static str, &'static Build)],
    limit: i64,
    stop: &AtomicBool,
) -> Vec<Item> {
    const DEEPEST: usize = 12;
    let mut found = Vec::new();
    let Ok(top) = home.meta() else { return found };
    let mut todo = vec![Place {
        path: PathBuf::new(),
        git: None,
    }];
    while let Some(place) = todo.pop() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let Ok(dir) = home.descend(&place.path) else {
            continue;
        };
        if dir.meta().map_or(true, |m| m.dev != top.dev) {
            continue;
        }
        let Ok(names) = dir.names() else { continue };
        // Settings kept in git make the home folder one, but not a project.
        let own = last_git(&dir).filter(|_| place.path != Path::new(""));
        let git = own.map(|at| (place.path.clone(), at)).or(place.git);
        for (group, build) in builds {
            let Some(marker) = marker(&dir, &names, build) else {
                continue;
            };
            let mut newest = git.as_ref().map_or(0, |g| g.1);
            newest = newest.max(outputs(&dir, build));
            if newest <= limit {
                newest = newest.max(sources(&dir, limit, stop));
            }
            if newest > limit {
                continue;
            }
            let folder = OsStr::from_bytes(build.folder.to_bytes());
            found.push(Item {
                group,
                parent: place.path.clone(),
                name: folder.into(),
                quiet: git.as_ref().map_or(&place.path, |g| &g.0).clone(),
                marker: Some(marker),
                last_used: Some(newest),
                ..Item::default()
            });
        }
        if place.path.iter().count() == DEEPEST {
            continue;
        }
        for n in &names {
            if is_searched(&dir, n) {
                todo.push(Place {
                    path: place.path.join(OsStr::from_bytes(n.name.to_bytes())),
                    git: git.clone(),
                });
            }
        }
    }
    let order = |i: &Item| builds.iter().position(|(group, _)| *group == i.group);
    found.sort_by(|a, b| (order(a), &a.parent).cmp(&(order(b), &b.parent)));
    found
}

fn is_searched(dir: &Dir, n: &Named) -> bool {
    let folder = match n.kind {
        Some(kind) => kind == Kind::Folder,
        None => dir.meta_of(&n.name).is_ok_and(|m| m.kind == Kind::Folder),
    };
    let build = BUILDS.iter().any(|b| b.folder == n.name.as_c_str());
    folder && !build && !n.name.to_bytes().starts_with(b".")
}

fn marker(dir: &Dir, names: &[Named], build: &Build) -> Option<&'static CStr> {
    let has = |n: &CStr| names.iter().any(|x| x.name.as_c_str() == n);
    if !has(build.folder) {
        return None;
    }
    let marker = build.beside.iter().find(|n| has(n))?;
    let inside = dir.child(build.folder).ok()?;
    let proven = build.proof.is_empty() || build.proof.iter().any(|n| inside.has(n));
    proven.then_some(*marker)
}

fn newest(dir: &Dir, names: impl IntoIterator<Item = &'static CStr>) -> Option<i64> {
    let times = names.into_iter().filter_map(|n| dir.meta_of(n).ok());
    times.map(|m| m.modified_ns).max()
}

fn last_git(dir: &Dir) -> Option<i64> {
    let git = dir.child(c".git").ok()?;
    let log = git.child(c"logs").ok().and_then(|d| newest(&d, [c"HEAD"]));
    newest(&git, [c"HEAD", c"index", c"FETCH_HEAD"]).max(log)
}

/// When the build output last changed, seen from its top two levels.
fn outputs(dir: &Dir, build: &Build) -> i64 {
    let read = || -> io::Result<i64> {
        let out = dir.child(build.folder)?;
        let mut newest = out.meta()?.modified_ns;
        for n in out.names()? {
            newest = newest.max(out.meta_of(&n.name)?.modified_ns);
        }
        Ok(newest)
    };
    // What cannot be read counts as used.
    read().unwrap_or(i64::MAX)
}

/// The newest change in the project itself. Stops at the first one after `limit`.
fn sources(dir: &Dir, limit: i64, stop: &AtomicBool) -> i64 {
    fn walk(dir: &Dir, depth: usize, limit: i64, stop: &AtomicBool) -> io::Result<i64> {
        let own = dir.meta()?;
        let mut newest = own.modified_ns;
        for n in dir.names()? {
            if newest > limit || depth == 64 || stop.load(Ordering::Relaxed) {
                return Ok(i64::MAX);
            }
            let meta = dir.meta_of(&n.name)?;
            newest = newest.max(match meta.kind {
                Kind::Folder if meta.dev == own.dev && is_searched(dir, &n) => {
                    walk(&dir.child(&n.name)?, depth + 1, limit, stop)?
                }
                Kind::Folder => 0,
                _ => meta.modified_ns,
            });
        }
        Ok(newest)
    }
    walk(dir, 0, limit, stop).unwrap_or(i64::MAX)
}
