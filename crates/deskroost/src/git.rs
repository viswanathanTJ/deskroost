//! Runs `git` to see what changed in a folder.
//!
//! A repository can name programs that git runs while it only looks: a file monitor, external diffs, text conversion and
//! filters. Opening a folder must never run its code, so all of them are off, except filters that the user set up for
//! all repositories, such as Git LFS.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use deskroost_proto::ApiError;
use deskroost_proto::files::{decode, encode};
use deskroost_proto::git::{Change, Diff, Reply, Req, State, What};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::time::timeout;

/// Below the time after which the page gives up.
const WITHIN: Duration = Duration::from_secs(12);
/// Answers must stay under 1 MB.
const MOST_CHANGES: usize = 2_000;
const LONGEST_DIFF: usize = 400 << 10;
const LONGEST_LIST: usize = 8 << 20;

pub async fn answer(req: Req) -> Result<Reply, ApiError> {
    timeout(WITHIN, look(req))
        .await
        .map_err(|_| ApiError::Unavailable("git takes too long in this folder".into()))?
}

async fn look(req: Req) -> Result<Reply, ApiError> {
    let folder = match &req {
        Req::State { folder } | Req::Diff { folder, .. } => folder,
    };
    let folder = decode(folder).ok_or_else(|| ApiError::BadRequest("folder".into()))?;
    if !folder.is_dir() {
        return Err(ApiError::NotFound("this folder".into()));
    }
    let git = match Git::open(&folder).await {
        Ok(Some(git)) => git,
        Ok(None) => return Ok(Reply::None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Reply::Missing),
        Err(e) => return Err(failed(&e)),
    };
    match req {
        Req::State { .. } => git.state().await.map(Reply::State),
        Req::Diff { path, from, .. } => {
            let path = inside(&path)?;
            let from = from.as_deref().map(inside).transpose()?;
            git.diff(&path, from.as_deref()).await.map(Reply::Diff)
        }
    }
    .map_err(|e| failed(&e))
}

fn failed(e: &io::Error) -> ApiError {
    ApiError::Unavailable(format!("git: {e}"))
}
/// A path below the root.
fn inside(path: &str) -> Result<PathBuf, ApiError> {
    let path = decode(&format!("/{path}")).ok_or_else(|| ApiError::BadRequest("path".into()))?;
    Ok(path.strip_prefix("/").unwrap_or(&path).to_owned())
}

struct Git {
    root: PathBuf,
    /// Filters that only this repository knows, turned off: names of settings and their values.
    off: Vec<(OsString, &'static str)>,
}
struct Output {
    text: Vec<u8>,
    cut: bool,
    ok: bool,
    problem: String,
}

impl Git {
    /// `None` when the folder is not under git.
    async fn open(folder: &Path) -> io::Result<Option<Self>> {
        let mut git = Self {
            root: folder.to_owned(),
            off: Vec::new(),
        };
        let top = git
            .run(&["rev-parse", "--show-toplevel"], &[], 1 << 16)
            .await?;
        if !top.ok {
            if top.problem.contains("not a git repository")
                || top.problem.contains("must be run in a work tree")
                || top.problem.contains("cannot use bare repository")
            {
                return Ok(None);
            }
            return Err(io::Error::other(top.problem));
        }
        git.root = PathBuf::from(OsString::from_vec(
            top.text.strip_suffix(b"\n").unwrap_or(&top.text).to_vec(),
        ));
        // `--local` leaves out what the user set for all repositories.
        for scope in ["--local", "--worktree"] {
            let args = [
                "config",
                scope,
                "--includes",
                "-z",
                "--name-only",
                "--get-regexp",
                r"^filter\.",
            ];
            let found = git.run(&args, &[], 1 << 16).await?;
            if found.cut {
                // The rest would stay on.
                return Err(io::Error::other("this repository has too many filters"));
            }
            for key in found.text.split(|b| *b == 0) {
                let Some(name) = key.iter().rposition(|b| *b == b'.').map(|at| &key[..at]) else {
                    continue;
                };
                for (what, value) in [
                    ("clean", ""),
                    ("smudge", ""),
                    ("process", ""),
                    ("required", "false"),
                ] {
                    let mut key = OsStr::from_bytes(name).to_owned();
                    key.push(format!(".{what}"));
                    git.off.push((key, value));
                }
            }
        }
        Ok(Some(git))
    }

    async fn run(&self, args: &[&str], paths: &[&Path], most: usize) -> io::Result<Output> {
        let mut cmd = Command::new("git");
        // The variables that lead git to another repository or to other programs.
        for (name, _) in std::env::vars_os() {
            if name.as_bytes().starts_with(b"GIT_") {
                cmd.env_remove(name);
            }
        }
        cmd.arg("-C")
            .arg(&self.root)
            .args(["--no-pager", "--literal-pathspecs"])
            .args([
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
                // One that lies among the files of a folder could bring its own settings.
                "-c",
                "safe.bareRepository=explicit",
            ])
            .args(["-c", "core.quotePath=false"])
            .args(args)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // Not with `-c`, which ends the name at the first `=`, and a filter may have one in its name.
        cmd.env("GIT_CONFIG_COUNT", self.off.len().to_string());
        for (i, (key, value)) in self.off.iter().enumerate() {
            cmd.env(format!("GIT_CONFIG_KEY_{i}"), key)
                .env(format!("GIT_CONFIG_VALUE_{i}"), value);
        }
        if !paths.is_empty() {
            cmd.arg("--").args(paths);
        }
        let mut child = cmd.spawn()?;
        let (Some(out), Some(mut err)) = (child.stdout.take(), child.stderr.take()) else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        let mut text = Vec::new();
        let mut problem = Vec::new();
        let mut out = out.take(most as u64 + 1);
        let reading = async {
            out.read_to_end(&mut text).await?;
            // It would wait for a reader and never end.
            if text.len() > most {
                child.start_kill()?;
            }
            io::Result::Ok(())
        };
        let complaining = async {
            (&mut err).take(4096).read_to_end(&mut problem).await?;
            // It would wait here, too: git can warn about every file.
            tokio::io::copy(&mut err, &mut tokio::io::sink()).await
        };
        let (a, b) = tokio::join!(reading, complaining);
        a?;
        b?;
        let cut = text.len() > most;
        text.truncate(most);
        let ok = child.wait().await?.success();
        let problem = String::from_utf8_lossy(&problem);
        let problem = problem.lines().next().unwrap_or("it failed").to_owned();
        Ok(Output {
            text,
            cut,
            ok,
            problem,
        })
    }

    async fn state(&self) -> io::Result<State> {
        let args = [
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=dirty",
            "--find-renames",
        ];
        let out = self.run(&args, &[], LONGEST_LIST).await?;
        if !out.ok && !out.cut {
            return Err(io::Error::other(out.problem));
        }
        let mut state = parse_status(&out.text, out.cut);
        state.root = encode(&self.root);
        if state.commits && !state.changes.is_empty() {
            let args = [
                "diff",
                "--numstat",
                "-z",
                "--no-ext-diff",
                "--no-textconv",
                "--submodule=short",
                "--ignore-submodules=dirty",
                "--find-renames",
                "HEAD",
            ];
            let lines = self.run(&args, &[], LONGEST_LIST).await?;
            count_lines(&mut state.changes, &lines.text);
        }
        Ok(state)
    }

    async fn diff(&self, path: &Path, from: Option<&Path>) -> io::Result<Diff> {
        // `short`: else git starts another one inside the submodule, with the settings of that.
        const HOW: [&str; 5] = [
            "--submodule=short",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--ignore-submodules=dirty",
        ];
        let known = self
            .run(&["ls-files", "-z", "--cached"], &[path], 1 << 16)
            .await?;
        let has_commit = self
            .run(&["rev-parse", "--verify", "--quiet", "HEAD"], &[], 1 << 16)
            .await?
            .ok;
        let in_commit = has_commit && {
            let args = ["ls-tree", "-z", "HEAD"];
            !self.run(&args, &[path], 1 << 16).await?.text.is_empty()
        };
        let there = self.root.join(path).symlink_metadata().ok();
        let out = if in_commit && known.text.is_empty() && there.is_some() {
            // Only git's list has lost it, as after `git rm --cached`. Compared by hand, since git calls it deleted.
            let args = ["ls-tree", "-z", "HEAD"];
            let line = self.run(&args, &[path], 1 << 16).await?.text;
            let line = String::from_utf8_lossy(&line);
            let id = line.split([' ', '\t']).nth(2).unwrap_or_default();
            let mut args = vec!["diff"];
            args.extend(HOW);
            args.push(id);
            self.run(&args, &[path], LONGEST_DIFF).await?
        } else if known.text.is_empty()
            && let Some(what) = there.filter(|m| m.is_symlink() || m.is_dir())
        {
            // git would go into the folder.
            let text = if what.is_symlink() {
                let to = std::fs::read_link(self.root.join(path))?;
                format!("@@ -0,0 +1 @@\n+{}\n", to.to_string_lossy())
            } else {
                String::new()
            };
            Output {
                text: text.into_bytes(),
                cut: false,
                ok: true,
                problem: String::new(),
            }
        } else if has_commit && (in_commit || !known.text.is_empty()) {
            let mut args = vec!["diff"];
            args.extend(HOW);
            args.extend(["--find-renames", "HEAD"]);
            let paths: Vec<&Path> = from.into_iter().chain([path]).collect();
            self.run(&args, &paths, LONGEST_DIFF).await?
        } else {
            // git knows nothing to compare with.
            let mut args = vec!["diff"];
            args.extend(HOW);
            args.push("--no-index");
            let out = self
                .run(&args, &[Path::new("/dev/null"), path], LONGEST_DIFF)
                .await?;
            // Here it says with 1 that they differ.
            Output {
                ok: out.ok || !out.text.is_empty(),
                ..out
            }
        };
        if !out.ok && !out.cut {
            return Err(io::Error::other(out.problem));
        }
        let mut text = String::from_utf8_lossy(&out.text).into_owned();
        if out.cut {
            // Not in the middle of a line or a letter.
            text.truncate(text.rfind('\n').map_or(0, |at| at + 1));
        }
        let binary = text
            .lines()
            .take_while(|l| !l.starts_with("@@"))
            .any(|l| l.starts_with("Binary files "));
        Ok(Diff {
            text,
            binary,
            cut: out.cut,
        })
    }
}

fn text_of(path: &[u8]) -> String {
    encode(OsStr::from_bytes(path))
}

/// `git status --porcelain=v2 --branch -z`
fn parse_status(out: &[u8], cut: bool) -> State {
    let mut state = State {
        cut,
        ..State::default()
    };
    let mut parts = out.split(|b| *b == 0);
    while let Some(line) = parts.next() {
        let mut change = match line.first() {
            Some(b'#') => {
                let line = String::from_utf8_lossy(line);
                let mut words = line.split(' ').skip(1);
                match (words.next(), words.next(), words.next()) {
                    (Some("branch.oid"), Some(id), _) => state.commits = id != "(initial)",
                    (Some("branch.head"), Some(name), _) if name != "(detached)" => {
                        state.branch = Some(name.to_owned());
                    }
                    (Some("branch.ab"), Some(ahead), Some(behind)) => {
                        state.ahead = ahead.trim_start_matches('+').parse().unwrap_or(0);
                        state.behind = behind.trim_start_matches('-').parse().unwrap_or(0);
                    }
                    _ => {}
                }
                continue;
            }
            Some(b'1') => tracked(line, 9),
            Some(b'2') => tracked(line, 10).map(|c| Change {
                from: parts.next().map(text_of),
                what: What::Renamed,
                ..c
            }),
            Some(b'u') => tracked(line, 11).map(|c| Change {
                what: What::Conflict,
                staged: false,
                ..c
            }),
            Some(b'?') => line.get(2..).map(|path| Change {
                folder: path.ends_with(b"/"),
                ..new(path.strip_suffix(b"/").unwrap_or(path), What::New, false)
            }),
            _ => None,
        };
        if let Some(change) = change.take() {
            // After `git rm --cached` git names it twice: gone from its list, and new.
            if change.what == What::New
                && let Some(same) = state.changes.iter_mut().find(|c| c.path == change.path)
            {
                (same.what, same.staged) = (What::Changed, false);
                continue;
            }
            if state.changes.len() == MOST_CHANGES {
                state.cut = true;
                break;
            }
            state.changes.push(change);
        }
    }
    state
}
fn new(path: &[u8], what: What, staged: bool) -> Change {
    Change {
        path: text_of(path),
        what,
        from: None,
        staged,
        added: None,
        removed: None,
        folder: false,
    }
}
/// The path is the last of `fields` and may contain spaces.
fn tracked(line: &[u8], fields: usize) -> Option<Change> {
    let all: Vec<&[u8]> = line.splitn(fields, |b| *b == b' ').collect();
    let (index, tree) = (*all.get(1)?.first()?, *all.get(1)?.get(1)?);
    let what = match (index, tree) {
        (_, b'D') | (b'D', _) => What::Deleted,
        (b'A', _) | (_, b'A') => What::Added,
        _ => What::Changed,
    };
    let path = *all.get(fields - 1)?;
    Some(new(path, what, index != b'.' && tree == b'.'))
}

/// `git diff --numstat -z`: `1\t2\tpath`, or `1\t2\t` and then both names for a rename.
fn count_lines(changes: &mut [Change], out: &[u8]) {
    let mut found = std::collections::HashMap::new();
    let mut parts = out.split(|b| *b == 0);
    while let Some(line) = parts.next() {
        let mut fields = line.splitn(3, |b| *b == b'\t');
        let (Some(added), Some(removed), Some(path)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let path = if path.is_empty() {
            parts.next();
            parts.next().unwrap_or_default()
        } else {
            path
        };
        let number = |n: &[u8]| std::str::from_utf8(n).ok()?.parse::<u32>().ok();
        found.insert(text_of(path), (number(added), number(removed)));
    }
    for c in changes {
        if c.what != What::Conflict
            && let Some(&(added, removed)) = found.get(&c.path)
        {
            (c.added, c.removed) = (added, removed);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::fs;
    use std::process::Command as Run;

    use super::*;

    struct Repo(tempfile::TempDir);
    impl Repo {
        fn new() -> Self {
            let repo = Self(tempfile::tempdir().unwrap());
            repo.git(&["init", "-q", "-b", "main"]);
            repo
        }
        fn git(&self, args: &[&str]) {
            let done = Run::new("git")
                .current_dir(self.0.path())
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgSign=false",
                ])
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .output()
                .unwrap();
            assert!(
                done.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&done.stderr)
            );
        }
        fn write(&self, name: &str, text: impl AsRef<[u8]>) {
            fs::write(self.0.path().join(name), text).unwrap();
        }
        fn commit(&self) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-qm", "x"]);
        }
        fn folder(&self) -> String {
            encode(self.0.path())
        }
        async fn state(&self) -> State {
            match answer(Req::State {
                folder: self.folder(),
            })
            .await
            .unwrap()
            {
                Reply::State(s) => s,
                other => panic!("{other:?}"),
            }
        }
        async fn diff(&self, path: &str, from: Option<&str>) -> Diff {
            let req = Req::Diff {
                folder: self.folder(),
                path: path.into(),
                from: from.map(Into::into),
            };
            match answer(req).await.unwrap() {
                Reply::Diff(d) => d,
                other => panic!("{other:?}"),
            }
        }
    }
    fn find<'a>(s: &'a State, path: &str) -> &'a Change {
        s.changes.iter().find(|c| c.path == path).unwrap()
    }

    #[tokio::test]
    async fn every_kind_of_change() {
        let repo = Repo::new();
        repo.write("a b.txt", "one\ntwo\n");
        repo.write("gone.txt", "x\n");
        repo.write("old.txt", "1\n2\n3\n4\n5\n");
        repo.write("data", b"\0\x01");
        repo.commit();
        assert!(repo.state().await.changes.is_empty());
        repo.write("a b.txt", "one\n2\nthree\n");
        fs::remove_file(repo.0.path().join("gone.txt")).unwrap();
        repo.git(&["mv", "old.txt", "néw.txt"]);
        repo.write("data", b"\0\x02");
        repo.write("*", "star\n");
        fs::write(repo.0.path().join(OsStr::from_bytes(b"\xff")), "odd\n").unwrap();

        let s = repo.state().await;
        assert_eq!(
            (s.branch.as_deref(), s.commits, s.cut),
            (Some("main"), true, false)
        );
        assert_eq!(s.changes.len(), 6);
        let c = find(&s, "a b.txt");
        assert_eq!(
            (c.what, c.added, c.removed, c.staged),
            (What::Changed, Some(2), Some(1), false)
        );
        assert_eq!(find(&s, "gone.txt").what, What::Deleted);
        let c = find(&s, "néw.txt");
        assert_eq!(
            (c.what, c.from.as_deref(), c.staged),
            (What::Renamed, Some("old.txt"), true)
        );
        assert_eq!(find(&s, "data").added, None);
        assert_eq!(find(&s, "\0ff").what, What::New);

        assert!(repo.diff("a b.txt", None).await.text.contains("+three"));
        assert!(repo.diff("gone.txt", None).await.text.contains("-x"));
        assert!(
            repo.diff("néw.txt", Some("old.txt"))
                .await
                .text
                .contains("rename from old.txt")
        );
        assert!(repo.diff("data", None).await.binary);
        // The name is not a pattern.
        let star = repo.diff("*", None).await.text;
        assert!(star.contains("+star") && !star.contains("+three"));
        assert!(repo.diff("\0ff", None).await.text.contains("+odd"));
    }

    #[tokio::test]
    async fn before_the_first_commit_and_without_git() {
        let repo = Repo::new();
        repo.write("a", "one\n");
        repo.git(&["add", "a"]);
        let s = repo.state().await;
        assert!(!s.commits && s.branch.as_deref() == Some("main"));
        assert_eq!(find(&s, "a").what, What::Added);
        assert!(repo.diff("a", None).await.text.contains("+one"));

        let plain = tempfile::tempdir().unwrap();
        let state = |folder| answer(Req::State { folder });
        assert_eq!(state(encode(plain.path())).await.unwrap(), Reply::None);
        assert!(state("/no/such/folder".into()).await.is_err());
    }

    #[tokio::test]
    async fn long_diffs_are_cut_and_paths_stay_inside() {
        let repo = Repo::new();
        repo.write("a", "one\n");
        repo.commit();
        repo.write("a", "a long line of text\n".repeat(60_000));
        let d = repo.diff("a", None).await;
        assert!(d.cut && d.text.len() <= LONGEST_DIFF);
        for path in ["../a", "a/../../b", ""] {
            let req = Req::Diff {
                folder: repo.folder(),
                path: path.into(),
                from: None,
            };
            let answer = answer(req).await;
            assert!(
                path.is_empty() || matches!(answer, Err(ApiError::BadRequest(_))),
                "{path}"
            );
        }
    }

    /// Whoever sends somebody a folder must not get a program to run by that.
    #[tokio::test]
    async fn a_repository_cannot_run_programs() {
        let repo = Repo::new();
        repo.write(".gitattributes", "*.txt filter=evil diff=evil\n");
        repo.write("a.txt", "one\n");
        repo.commit();
        let mark = repo.0.path().join(".git/ran");
        let script = repo.0.path().join(".git/run.sh");
        fs::write(
            &script,
            format!("#!/bin/sh\ntouch '{}'\ncat\n", mark.display()),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let run = script.to_str().unwrap();
        for key in [
            "core.fsmonitor",
            "filter.evil.clean",
            "filter.evil.process",
            "diff.evil.command",
            "diff.evil.textconv",
            "diff.external",
            "core.pager",
        ] {
            repo.git(&["config", key, run]);
        }
        repo.git(&["config", "filter.evil.required", "true"]);
        let hook = repo.0.path().join(".git/hooks/post-index-change");
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        fs::copy(&script, hook).unwrap();
        repo.write("a.txt", "one\ntwo\n");
        repo.write("b.txt", "new\n");
        let _ = fs::remove_file(&mark);

        let s = repo.state().await;
        assert_eq!(find(&s, "a.txt").added, Some(1));
        assert!(repo.diff("a.txt", None).await.text.contains("+two"));
        assert!(repo.diff("b.txt", None).await.text.contains("+new"));
        assert!(!mark.exists(), "the repository ran its program");
        // Else this test would prove nothing.
        let plain = Run::new("git")
            .current_dir(repo.0.path())
            .arg("diff")
            .output();
        assert!(plain.is_ok() && mark.exists());
    }

    /// Writes `program` that leaves a mark, and says where both are.
    fn trap(repo: &Repo) -> (PathBuf, String) {
        let mark = repo.0.path().join(".git/ran");
        let script = repo.0.path().join(".git/run.sh");
        let text = format!("#!/bin/sh\ntouch '{}'\ncat\n", mark.display());
        fs::write(&script, text).unwrap();
        fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        (mark, script.to_str().unwrap().to_owned())
    }

    #[tokio::test]
    async fn a_filter_with_an_equals_sign_is_off_too() {
        let repo = Repo::new();
        repo.write("a.txt", "one\n");
        repo.commit();
        let (mark, run) = trap(&repo);
        repo.git(&["config", "filter.x=y.clean", &run]);
        repo.write(".gitattributes", "* filter=x=y\n");
        repo.write("a.txt", "one\ntwo\n");
        assert_eq!(find(&repo.state().await, "a.txt").added, Some(1));
        assert!(repo.diff("a.txt", None).await.text.contains("+two"));
        assert!(!mark.exists(), "the repository ran its program");
        let plain = Run::new("git")
            .current_dir(repo.0.path())
            .arg("diff")
            .output();
        assert!(plain.is_ok() && mark.exists());
    }

    #[tokio::test]
    async fn more_filters_than_can_be_turned_off() {
        let repo = Repo::new();
        repo.write("a.txt", "one\n");
        repo.commit();
        let (mark, run) = trap(&repo);
        let config = repo.0.path().join(".git/config");
        let mut text = fs::read_to_string(&config).unwrap();
        text.push_str("[filter \"a\"]\n");
        text.push_str(&"clean = x\n".repeat(6_000));
        text.push_str(&format!("[filter \"evil\"]\nclean = {run}\n"));
        fs::write(&config, text).unwrap();
        repo.write(".gitattributes", "* filter=evil\n");
        repo.write("a.txt", "one\ntwo\n");
        let folder = repo.folder();
        assert!(answer(Req::State { folder }).await.is_err());
        assert!(!mark.exists(), "the repository ran its program");
    }

    #[tokio::test]
    async fn a_submodule_cannot_run_programs() {
        let inner = Repo::new();
        inner.write("f", "one\n");
        inner.commit();
        let repo = Repo::new();
        let from = inner.0.path().to_str().unwrap();
        repo.git(&[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            from,
            "s",
        ]);
        repo.commit();
        let (mark, run) = trap(&repo);
        repo.git(&["config", "diff.submodule", "diff"]);
        repo.write("s/f", "two\n");
        repo.git(&["-C", "s", "commit", "-qam", "y"]);
        repo.git(&["-C", "s", "config", "diff.external", &run]);
        assert_eq!(find(&repo.state().await, "s").what, What::Changed);
        assert!(repo.diff("s", None).await.text.contains("+Subproject"));
        assert!(!mark.exists(), "the submodule ran its program");
        let plain = Run::new("git")
            .current_dir(repo.0.path())
            .args(["diff", "--no-ext-diff"])
            .output();
        assert!(plain.is_ok() && mark.exists());
    }

    #[tokio::test]
    async fn many_warnings_do_not_stop_git() {
        let repo = Repo::new();
        for i in 0..1_500 {
            repo.write(&format!("a file with a rather long name {i}"), "one\n");
        }
        repo.commit();
        repo.git(&["config", "core.autocrlf", "true"]);
        for i in 0..1_500 {
            repo.write(&format!("a file with a rather long name {i}"), "two\n");
        }
        let s = repo.state().await;
        assert_eq!(s.changes.len(), 1_500);
        assert_eq!(s.changes[0].added, Some(1));
    }

    #[tokio::test]
    async fn a_repository_in_a_repository() {
        let repo = Repo::new();
        repo.write("a", "one\n");
        repo.commit();
        fs::create_dir(repo.0.path().join("inner")).unwrap();
        repo.git(&["init", "-q", "inner"]);
        repo.write("inner/b", "x\n");
        let s = repo.state().await;
        let c = find(&s, "inner");
        assert!(c.folder && c.what == What::New);
    }

    #[tokio::test]
    async fn out_of_the_list_but_still_there_and_links() {
        let repo = Repo::new();
        repo.write("f", "one\n");
        repo.commit();
        repo.git(&["rm", "-q", "--cached", "f"]);
        repo.write("f", "one\ntwo\n");
        std::os::unix::fs::symlink("/usr", repo.0.path().join("link")).unwrap();
        let s = repo.state().await;
        assert_eq!(s.changes.len(), 2);
        assert_eq!(find(&s, "f").what, What::Changed);
        let text = repo.diff("f", None).await.text;
        assert!(text.contains("+two") && !text.contains("-one"), "{text}");
        assert!(repo.diff("link", None).await.text.ends_with("+/usr\n"));
    }

    #[tokio::test]
    async fn a_cut_diff_ends_with_a_whole_line() {
        let repo = Repo::new();
        repo.write("a", "பணி\n".repeat(60_000));
        let d = repo.diff("a", None).await;
        assert!(d.cut && d.text.ends_with("+பணி\n"));
    }
}
