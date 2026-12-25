//! Everything here runs on temporary folders with an invented home.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use deskroost_proto::ApiError;
use deskroost_proto::space::*;
use tempfile::TempDir;

use crate::{Space, SpaceConfig, manual};

struct Lab {
    _tmp: TempDir,
    base: PathBuf,
    home: PathBuf,
    space: Arc<Space>,
}

async fn lab(fill: impl FnOnce(&Path)) -> Lab {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let home = base.join("home");
    fs::create_dir(&home).unwrap();
    fs::create_dir(base.join("data")).unwrap();
    fill(&home);
    let space = start(&base).await;
    Lab {
        _tmp: tmp,
        base,
        home,
        space,
    }
}

async fn start(base: &Path) -> Arc<Space> {
    let cfg = SpaceConfig {
        home: base.join("home"),
        data: base.join("data"),
    };
    Space::start(cfg).await.unwrap()
}

fn put(path: impl AsRef<Path>, len: usize) {
    let path = path.as_ref();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![b'x'; len]).unwrap();
}

/// Makes everything below `path` look untouched for so many days.
fn age(path: &Path, days: u64) {
    if path.is_dir() && !path.is_symlink() {
        for n in fs::read_dir(path).unwrap() {
            age(&n.unwrap().path(), days);
        }
    }
    if !path.is_symlink() {
        let then = SystemTime::now() - Duration::from_secs(days * 86_400);
        let times = fs::FileTimes::new().set_modified(then).set_accessed(then);
        fs::File::open(path).unwrap().set_times(times).unwrap();
    }
}

fn du(path: &Path) -> u64 {
    let out = Command::new("du")
        .args(["-sx", "--block-size=1"])
        .arg(path)
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    text.split_whitespace().next().unwrap().parse().unwrap()
}

impl Lab {
    async fn ask(&self, req: Req) -> Result<Reply, ApiError> {
        self.space.request(req).await
    }

    async fn until(&self, done: impl Fn(&State) -> bool) -> State {
        let mut watch = self.space.watch();
        let wait = watch.wait_for(|s| done(s));
        let state = tokio::time::timeout(Duration::from_secs(30), wait).await;
        state.unwrap().unwrap().clone()
    }

    async fn scan(&self, path: Option<&Path>) -> State {
        let path = path.map(|p| p.to_str().unwrap().to_owned());
        self.ask(Req::Scan { path }).await.unwrap();
        self.until(|s| s.scan.is_none()).await
    }

    async fn folder(&self, path: Option<&Path>) -> Option<Folder> {
        let path = path.map(|p| p.to_str().unwrap().to_owned());
        match self.ask(Req::Folder { path }).await.unwrap() {
            Reply::Folder(f) => f,
            other => panic!("{other:?}"),
        }
    }

    async fn look(&self, days: u32) -> Found {
        self.ask(Req::Look { days }).await.unwrap();
        let state = self.until(|s| s.clean.work.is_none()).await;
        assert_eq!(state.clean.error, None);
        state.clean.found.unwrap()
    }

    async fn dry_run(&self, groups: &[&str]) -> (PlanInfo, PlanPage) {
        let groups = groups.iter().map(|g| (*g).into()).collect();
        self.ask(Req::DryRun { groups, days: 30 }).await.unwrap();
        let state = self.until(|s| s.clean.work.is_none()).await;
        assert_eq!(state.clean.error, None);
        let info = state.clean.plan.unwrap();
        let (id, from) = (info.id, 0);
        match self.ask(Req::Plan { id, from }).await.unwrap() {
            Reply::Plan(page) => (info, page),
            other => panic!("{other:?}"),
        }
    }

    async fn remove(&self, id: i64, skip: &[u32]) -> Removed {
        let skip = skip.to_vec();
        self.ask(Req::Remove { id, skip }).await.unwrap();
        let state = self.until(|s| s.clean.work.is_none()).await;
        assert_eq!(state.clean.error, None);
        state.clean.result.unwrap()
    }

    fn data_files(&self) -> Vec<String> {
        let names = fs::read_dir(self.base.join("data")).unwrap();
        names
            .map(|n| n.unwrap().file_name().into_string().unwrap())
            .collect()
    }
}

fn paths(page: &PlanPage) -> Vec<&str> {
    page.items.iter().map(|i| i.path.as_str()).collect()
}

// ------------------------------------------------------------ scan

#[tokio::test]
async fn sizes_match_du() {
    let lab = lab(|home| {
        for i in 0..60 {
            put(home.join(format!("many/{i}")), i * 700);
        }
        put(home.join("deep/a/b/c/d/file"), 300_000);
        put(home.join("one"), 50_000);
        fs::hard_link(home.join("one"), home.join("deep/again")).unwrap();
        fs::hard_link(home.join("one"), home.join("many/again")).unwrap();
        // Long, but nearly empty on the drive.
        fs::File::create(home.join("sparse"))
            .unwrap()
            .set_len(1 << 30)
            .unwrap();
        put(home.join("../outside/huge"), 5_000_000);
        symlink("../outside", home.join("link")).unwrap();
        symlink("../outside/huge", home.join("many/link")).unwrap();
    })
    .await;
    let state = lab.scan(None).await;
    let scan = &state.scans[0];
    assert_eq!(scan.bytes, du(&lab.home));
    assert_eq!(
        (scan.files, scan.folders, scan.denied),
        (60 + 1 + 1 + 2 + 1 + 2, 6, 0)
    );

    let top = lab.folder(None).await.unwrap();
    assert_eq!(top.bytes, scan.bytes);
    let deep = top.entries.iter().find(|e| e.name == "deep").unwrap();
    assert_eq!(deep.kind, EntryKind::Folder);
    assert!(top.entries.is_sorted_by(|a, b| a.bytes >= b.bytes));
    let c = lab
        .folder(Some(&lab.home.join("deep/a/b/c")))
        .await
        .unwrap();
    assert_eq!(c.bytes, du(&lab.home.join("deep/a/b/c")));

    // Too small to be kept, so it is read again.
    fs::create_dir(lab.home.join("tiny")).unwrap();
    put(lab.home.join("tiny/in/file"), 5_000);
    lab.scan(None).await;
    let tiny = lab.folder(Some(&lab.home.join("tiny/in"))).await.unwrap();
    assert_eq!(tiny.bytes, du(&lab.home.join("tiny/in")));
    assert_eq!(tiny.entries[0].name, "file");
    assert_eq!(tiny.scan.root, lab.home.to_str().unwrap());

    let many = lab.folder(Some(&lab.home.join("many"))).await.unwrap();
    assert_eq!(many.entries.len(), 20);
    assert_eq!(many.other_files.count, 42);
    let own = fs::metadata(lab.home.join("many")).unwrap().blocks() * 512;
    let named: u64 = many.entries.iter().map(|e| e.bytes).sum();
    assert_eq!(named + many.other_files.bytes + own, many.bytes);
    assert_eq!(lab.folder(Some(&lab.base)).await, None);
    assert_eq!(lab.folder(Some(&lab.home.join("link"))).await, None);
}

#[tokio::test]
async fn unreadable_folders_are_counted_and_named() {
    let lab = lab(|home| {
        put(home.join("open/secret/file"), 10_000);
        put(home.join("open/file"), 10_000);
    })
    .await;
    let secret = lab.home.join("open/secret");
    // Root reads everything, so there is nothing to test then.
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o000)).unwrap();
    let refused = fs::read_dir(&secret).is_err();
    let state = lab.scan(None).await;
    let folder = lab.folder(Some(&lab.home.join("open"))).await.unwrap();
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(refused, "run this test as a normal user");
    assert_eq!(state.scans[0].denied, 1);
    assert_eq!(folder.denied, [secret.to_str().unwrap()]);
    let kinds: Vec<_> = folder
        .entries
        .iter()
        .map(|e| (e.name.as_str(), e.kind))
        .collect();
    assert!(kinds.contains(&("secret", EntryKind::Denied)), "{kinds:?}");
}

#[tokio::test]
async fn a_scan_is_there_after_a_restart_and_a_rescan_replaces_it() {
    let mut lab = lab(|home| put(home.join("a/file"), 100_000)).await;
    lab.scan(None).await;
    lab.space = start(&lab.base).await;
    let before = lab.folder(None).await.unwrap();
    assert_eq!(before.bytes, du(&lab.home));
    put(lab.home.join("b/file"), 200_000);
    let state = lab.scan(None).await;
    assert_eq!(state.scans.len(), 1);
    assert!(state.scans[0].bytes >= before.bytes + 200_000);
    // A smaller scan is newer, so it answers for its own folder only.
    put(lab.home.join("a/more"), 400_000);
    lab.scan(Some(&lab.home.join("a"))).await;
    let a = lab.folder(Some(&lab.home.join("a"))).await.unwrap();
    assert_eq!(a.bytes, du(&lab.home.join("a")));
    assert_eq!(
        lab.folder(None).await.unwrap().scan.root,
        lab.home.to_str().unwrap()
    );

    let names = lab.data_files();
    fs::write(lab.base.join("data").join(&names[0]), b"broken").unwrap();
    lab.space = start(&lab.base).await;
    assert_eq!(lab.space.watch().borrow().scans.len(), 1);
}

#[tokio::test]
async fn what_was_deleted_since_the_scan_is_left_out() {
    let lab = lab(|home| {
        put(home.join("a/big"), 900_000);
        put(home.join("a/small"), 100_000);
        put(home.join("b/sub/file"), 300_000);
        put(home.join("b/kept"), 200_000);
    })
    .await;
    lab.scan(None).await;
    let names = |f: &Folder| -> Vec<String> { f.entries.iter().map(|e| e.name.clone()).collect() };
    fs::remove_file(lab.home.join("a/big")).unwrap();
    fs::remove_dir_all(lab.home.join("b/sub")).unwrap();
    let a = lab.folder(Some(&lab.home.join("a"))).await.unwrap();
    assert_eq!((names(&a), a.files), (vec!["small".to_owned()], 1));
    assert_eq!(a.bytes, du(&lab.home.join("a")));
    let b = lab.folder(Some(&lab.home.join("b"))).await.unwrap();
    assert_eq!(
        (names(&b), b.files, b.folders),
        (vec!["kept".to_owned()], 1, 0)
    );
    // The folder above knows too, and shows the larger one first.
    let home = lab.folder(None).await.unwrap();
    assert_eq!(
        (names(&home), home.files),
        (vec!["b".to_owned(), "a".to_owned()], 2)
    );
    assert_eq!(home.bytes, du(&lab.home));
    // A drive that is not connected keeps its sizes.
    fs::rename(lab.home.join("b"), lab.base.join("away")).unwrap();
    let b = lab.folder(Some(&lab.home.join("b"))).await.unwrap();
    assert_eq!(names(&b).len(), 2);
}

#[tokio::test]
async fn a_cancelled_scan_keeps_the_last_one() {
    let lab = lab(|home| {
        for d in 0..200 {
            for f in 0..100 {
                put(home.join(format!("{d}/{f}")), 0);
            }
        }
    })
    .await;
    let first = lab.scan(None).await.scans;
    let path = None;
    lab.ask(Req::Scan { path: path.clone() }).await.unwrap();
    let second = lab.ask(Req::Scan { path }).await;
    lab.ask(Req::CancelScan).await.unwrap();
    let state = lab.until(|s| s.scan.is_none()).await;
    assert!(
        matches!(second, Err(ApiError::Unavailable(_))),
        "{second:?}"
    );
    assert_eq!(state.scans, first);
    assert_eq!(state.scan_error, None);
    assert_eq!(lab.data_files().len(), 1);
}

#[tokio::test]
async fn a_folder_that_is_not_there_is_refused() {
    let lab = lab(|_| {}).await;
    for path in ["/no/such/folder", "relative"] {
        let path = Some(path.into());
        let answer = lab.ask(Req::Scan { path }).await;
        assert!(matches!(answer, Err(ApiError::BadRequest(_))), "{answer:?}");
    }
}

// ------------------------------------------------------------ clean up

fn caches(home: &Path) {
    put(home.join(".npm/_cacache/content/aa/one"), 40_000);
    put(home.join(".npm/_cacache/content/bb/two"), 60_000);
    put(home.join(".npm/settings"), 10);
    put(home.join(".cache/pip/http/x"), 30_000);
    put(home.join(".ssh/key"), 100);
    put(home.join(".claude/projects/chat"), 100);
}

#[tokio::test]
async fn only_what_exists_is_offered_and_own_work_is_never_preselected() {
    let lab = lab(|home| {
        caches(home);
        put(home.join(".local/share/Trash/files/draft"), 5_000);
        put(home.join(".local/share/Trash/info/draft.trashinfo"), 50);
    })
    .await;
    let found = lab.look(30).await;
    let groups: Vec<_> = found
        .groups
        .iter()
        .map(|g| (g.id.as_str(), g.preselect))
        .collect();
    assert_eq!(groups, [("npm", true), ("pip", true), ("trash", false)]);
    assert_eq!(found.groups[0].bytes, du(&lab.home.join(".npm/_cacache")));
    assert_eq!(found.groups[0].files, 2);
}

#[tokio::test]
async fn exactly_the_list_is_removed() {
    let lab = lab(caches).await;
    let size = du(&lab.home.join(".npm/_cacache"));
    let before = du(&lab.home);
    let (info, page) = lab.dry_run(&["npm"]).await;
    assert_eq!(paths(&page), ["~/.npm/_cacache"]);
    assert_eq!((info.items, info.files, info.bytes), (1, 2, size));
    assert!(lab.home.join(".npm/_cacache/content/aa/one").exists());

    let done = lab.remove(info.id, &[]).await;
    assert_eq!((done.items, done.files, done.freed), (1, 2, size));
    assert_eq!((done.kept_total, done.cancelled), (0, false));
    assert_eq!(du(&lab.home), before - size);
    assert!(!lab.home.join(".npm/_cacache").exists());
    for stays in [
        ".npm/settings",
        ".cache/pip/http/x",
        ".ssh/key",
        ".claude/projects/chat",
    ] {
        assert!(lab.home.join(stays).exists(), "{stays}");
    }
    let (id, skip) = (info.id, Vec::new());
    let again = lab.ask(Req::Remove { id, skip }).await;
    assert!(matches!(again, Err(ApiError::Unavailable(_))), "{again:?}");
    assert!(lab.data_files().is_empty());
    let found = lab.space.watch().borrow().clean.found.clone().unwrap();
    assert_eq!(found.groups.len(), 1, "sizes are looked up again");
}

#[tokio::test]
async fn files_changed_or_added_after_the_dry_run_stay() {
    let lab = lab(caches).await;
    let (info, _) = lab.dry_run(&["npm"]).await;
    let base = lab.home.join(".npm/_cacache/content");
    put(base.join("aa/one"), 40_001);
    put(base.join("cc/new"), 10);
    let done = lab.remove(info.id, &[]).await;
    assert_eq!((done.items, done.files), (0, 1));
    assert!(base.join("aa/one").exists() && base.join("cc/new").exists());
    assert!(!base.join("bb").exists());
    let kept: Vec<_> = done.kept.iter().map(|k| k.path.as_str()).collect();
    assert_eq!(kept, ["~/.npm/_cacache/content/aa/one"]);
    assert_eq!(done.kept_total, 1);
}

#[tokio::test]
async fn a_new_file_alone_is_reported() {
    let lab = lab(caches).await;
    let (info, _) = lab.dry_run(&["npm"]).await;
    put(lab.home.join(".npm/_cacache/content/aa/new"), 10);
    let done = lab.remove(info.id, &[]).await;
    assert_eq!(done.kept[0].path, "~/.npm/_cacache/content/aa");
    assert!(done.kept[0].why.contains("new files"), "{:?}", done.kept);
    assert!(lab.home.join(".npm/_cacache/content/aa/new").exists());
}

/// Moves `path` away, puts something else there and checks that nothing behind it is touched.
async fn swapped(path: &str, with: impl FnOnce(&Path, &Path)) -> Removed {
    let lab = lab(caches).await;
    let outside = lab.base.join("outside");
    let (info, _) = lab.dry_run(&["npm"]).await;
    let path = lab.home.join(path);
    // The same names, sizes and times as in the list.
    let copied = Command::new("cp")
        .arg("-a")
        .arg(&path)
        .arg(&outside)
        .status();
    assert!(copied.unwrap().success());
    let before = du(&outside);
    fs::rename(&path, lab.base.join("moved")).unwrap();
    with(&outside, &path);
    let done = lab.remove(info.id, &[]).await;
    if outside.exists() {
        assert_eq!(du(&outside), before);
    } else {
        assert_eq!(du(&path), before);
    }
    assert!(done.kept_total > 0);
    assert_eq!(done.items, 0);
    done
}

#[tokio::test]
async fn a_folder_swapped_for_a_link_leads_nowhere() {
    let link = |to: &Path, at: &Path| symlink(to, at).unwrap();
    for path in [".npm", ".npm/_cacache", ".npm/_cacache/content"] {
        let done = swapped(path, link).await;
        assert_eq!(done.files, 0, "{path}: {done:?}");
    }
    let done = swapped(".npm/_cacache/content/aa", link).await;
    assert_eq!(done.files, 1, "only the untouched neighbour goes: {done:?}");
}

#[tokio::test]
async fn a_folder_swapped_for_another_folder_stays() {
    for path in [".npm", ".npm/_cacache", ".npm/_cacache/content"] {
        let done = swapped(path, |from, to| fs::rename(from, to).unwrap()).await;
        assert_eq!(done.files, 0, "{path}: {done:?}");
    }
}

#[tokio::test]
async fn links_are_removed_but_not_followed() {
    let lab = lab(|home| {
        put(home.join("work/thesis"), 9_000);
        put(home.join(".npm/_cacache/x"), 10);
        symlink("../../work", home.join(".npm/_cacache/link")).unwrap();
        // A cache that itself is a link is not offered at all.
        put(home.join("elsewhere/x"), 10);
        fs::create_dir(home.join(".cache")).unwrap();
        symlink("../elsewhere", home.join(".cache/pip")).unwrap();
    })
    .await;
    let (info, page) = lab.dry_run(&["npm", "pip"]).await;
    assert_eq!(paths(&page), ["~/.npm/_cacache"]);
    let done = lab.remove(info.id, &[]).await;
    assert_eq!((done.items, done.files), (1, 2));
    assert!(lab.home.join("work/thesis").exists());
    assert!(lab.home.join("elsewhere/x").exists());
}

#[tokio::test]
async fn shared_files_count_only_when_the_last_name_goes() {
    let lab = lab(|home| {
        let store = home.join(".local/share/pnpm/store/v10");
        put(store.join("files/kept"), 100_000);
        put(store.join("files/twice"), 50_000);
        fs::create_dir(home.join("app")).unwrap();
        fs::hard_link(store.join("files/kept"), home.join("app/kept")).unwrap();
        fs::hard_link(store.join("files/twice"), store.join("again")).unwrap();
    })
    .await;
    let before = du(&lab.home);
    let (info, _) = lab.dry_run(&["pnpm"]).await;
    assert_eq!(info.files, 3);
    assert_eq!(info.shared, du(&lab.home.join("app/kept")));
    let done = lab.remove(info.id, &[]).await;
    assert_eq!(done.freed, info.bytes);
    assert_eq!(done.freed, before - du(&lab.home));
    assert!(lab.home.join("app/kept").exists());
}

#[tokio::test]
async fn a_pnpm_store_that_projects_link_into_is_not_offered() {
    let lab = lab(|home| {
        put(
            home.join(".local/share/pnpm/store/v10/links/a/index.js"),
            10,
        );
        put(home.join(".local/share/pnpm/store/v9/files/a"), 10);
    })
    .await;
    let (_, page) = lab.dry_run(&["pnpm"]).await;
    assert_eq!(paths(&page), ["~/.local/share/pnpm/store/v9"]);
}

fn project(home: &Path, name: &str, file: &str, output: &str, days: u64) {
    let at = home.join(name);
    put(at.join(file), 100);
    put(at.join("src/main"), 100);
    put(at.join(output), 80_000);
    age(&at, days);
}

#[tokio::test]
async fn build_output_needs_a_project_file_and_rest() {
    let lab = lab(|home| {
        project(
            home,
            "src/old",
            "package.json",
            "node_modules/a/index.js",
            90,
        );
        project(
            home,
            "src/new",
            "package.json",
            "node_modules/a/index.js",
            3,
        );
        project(
            home,
            "src/alone",
            "notes.txt",
            "node_modules/a/index.js",
            90,
        );
        project(
            home,
            "src/rust",
            "Cargo.toml",
            "target/.rustc_info.json",
            90,
        );
        project(home, "src/word", "Cargo.toml", "target/my-results.txt", 90);
        project(
            home,
            "src/a-snake",
            "pyproject.toml",
            ".venv/pyvenv.cfg",
            90,
        );
        project(
            home,
            ".tools/app",
            "package.json",
            "node_modules/a/index.js",
            90,
        );
        project(
            home,
            "src/edited",
            "package.json",
            "node_modules/a/index.js",
            90,
        );
        put(home.join("src/edited/src/main"), 101);
        project(
            home,
            "src/pulled",
            "package.json",
            "node_modules/a/index.js",
            90,
        );
        put(home.join("src/pulled/.git/HEAD"), 10);
        project(
            home,
            "src/patched",
            "package.json",
            "node_modules/a/.git/HEAD",
            90,
        );
    })
    .await;
    let found = lab.look(30).await;
    assert!(found.groups.iter().all(|g| !g.preselect));
    let counts: Vec<_> = found
        .groups
        .iter()
        .map(|g| (g.id.as_str(), g.items))
        .collect();
    assert_eq!(counts, [("node_modules", 1), ("target", 1), ("venv", 1)]);
    let (info, page) = lab.dry_run(&["node_modules", "target", "venv"]).await;
    let mut all = paths(&page);
    all.sort_unstable();
    let expected = [
        "~/src/a-snake/.venv",
        "~/src/old/node_modules",
        "~/src/rust/target",
    ];
    assert_eq!(all, expected);
    assert_eq!(page.left_out.len(), 1);
    assert_eq!(page.left_out[0].path, "~/src/patched/node_modules");
    let days = (info.id - page.items[0].last_used.unwrap()) / 86_400_000;
    assert_eq!(days, 90);

    let old = page
        .items
        .iter()
        .find(|i| i.path == expected[1])
        .unwrap()
        .number;
    fs::remove_file(lab.home.join("src/rust/Cargo.toml")).unwrap();
    let done = lab.remove(info.id, &[old]).await;
    assert_eq!(done.items, 1);
    assert!(lab.home.join("src/old/node_modules/a/index.js").exists());
    assert!(lab.home.join("src/rust/target").exists());
    assert!(!lab.home.join("src/a-snake/.venv").exists());
    assert!(lab.home.join("src/a-snake/src/main").exists());
}

#[tokio::test]
async fn old_caches_go_only_as_a_whole() {
    let lab = lab(|home| {
        let cache = home.join(".cache");
        for (name, days) in [("dusty", 90), ("half", 90), ("claude-cli", 90), ("pip", 90)] {
            put(cache.join(name).join("a"), 20_000);
            put(cache.join(name).join("b"), 20_000);
            age(&cache.join(name), days);
        }
        put(cache.join("half/b"), 20_001);
    })
    .await;
    let (_, page) = lab.dry_run(&["old_cache"]).await;
    assert_eq!(paths(&page), ["~/.cache/dusty"]);
    assert!(page.items[0].last_used.is_some());
}

#[tokio::test]
async fn trash_goes_with_its_notes_and_keeps_git_folders() {
    let lab = lab(|home| {
        let trash = home.join(".local/share/Trash");
        for name in ["draft", "repo"] {
            put(trash.join(format!("info/{name}.trashinfo")), 50);
        }
        put(trash.join("files/draft"), 5_000);
        put(trash.join("files/repo/deep/.git/HEAD"), 10);
    })
    .await;
    let (info, page) = lab.dry_run(&["trash"]).await;
    assert_eq!(paths(&page), ["~/.local/share/Trash/files/draft"]);
    assert_eq!(page.left_out[0].why, "it contains a git folder");
    let done = lab.remove(info.id, &[]).await;
    assert_eq!((done.items, done.files), (1, 2));
    let trash = lab.home.join(".local/share/Trash");
    assert!(!trash.join("info/draft.trashinfo").exists());
    assert!(trash.join("info/repo.trashinfo").exists());
    assert!(trash.join("files/repo/deep/.git/HEAD").exists());
}

#[tokio::test]
async fn what_a_program_uses_is_left_alone() {
    let lab = lab(caches).await;
    let (info, _) = lab.dry_run(&["npm", "pip"]).await;
    let mut program = Command::new("sleep")
        .arg("60")
        .current_dir(lab.home.join(".npm/_cacache/content"))
        .spawn()
        .unwrap();
    let done = lab.remove(info.id, &[]).await;
    let (_, page) = lab.dry_run(&["npm"]).await;
    program.kill().unwrap();
    program.wait().unwrap();
    assert_eq!(done.items, 1);
    assert_eq!(done.kept[0].path, "~/.npm/_cacache");
    assert!(lab.home.join(".npm/_cacache/content/aa/one").exists());
    assert!(page.items.is_empty());
    assert_eq!(page.left_out[0].why, "a running program uses it");
}

#[tokio::test]
async fn a_cancelled_removal_says_what_is_gone() {
    let lab = lab(|home| {
        for d in 0..300 {
            for f in 0..100 {
                put(home.join(format!(".npm/_cacache/{d}/{f}")), 0);
            }
        }
    })
    .await;
    let (info, _) = lab.dry_run(&["npm"]).await;
    let (id, skip) = (info.id, Vec::new());
    lab.ask(Req::Remove { id, skip }).await.unwrap();
    lab.ask(Req::CancelClean).await.unwrap();
    let state = lab.until(|s| s.clean.work.is_none()).await;
    let done = state.clean.result.unwrap();
    assert!(done.cancelled);
    assert_eq!(done.items, 0);
    let left = state.clean.found.unwrap().groups[0].files;
    assert_eq!(done.files + left, 30_000);
    assert!(left > 0);
}

#[tokio::test]
async fn unknown_groups_are_refused() {
    let lab = lab(caches).await;
    for groups in [vec![], vec!["../.ssh".to_owned()]] {
        let answer = lab.ask(Req::DryRun { groups, days: 30 }).await;
        assert!(matches!(answer, Err(ApiError::BadRequest(_))), "{answer:?}");
    }
}

#[test]
fn system_things_are_only_shown() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root.join("var/cache/apt/archives/tool.deb"), 70_000);
    for version in ["6.8.0-9-generic", "6.8.0-10-generic", "6.8.0-11-generic"] {
        put(
            root.join("lib/modules").join(version).join("driver"),
            10_000,
        );
    }
    put(root.join("etc/debian_version"), 5);
    put(root.join("boot/vmlinuz-6.8.0-9-generic"), 50_000);
    put(root.join("boot/vmlinuz-6.8.0-11-generic"), 50_000);
    let all = manual::manual(root, &root.join("home"), "6.8.0-10-generic");
    let shown: Vec<_> = all
        .iter()
        .map(|m| (m.name.as_str(), m.command.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            ("Downloaded system packages (apt)", "sudo apt clean"),
            ("Old kernels", "sudo apt autoremove --purge"),
        ]
    );
    let apt = fs::metadata(root.join("var/cache/apt/archives/tool.deb")).unwrap();
    assert_eq!(all[0].bytes, Some(apt.blocks() * 512));
    let kernel = all[1].bytes.unwrap();
    assert!((60_000..80_000).contains(&kernel), "{kernel}");
}

/// `SPACE_MEASURE=/some/folder cargo test --release -p deskroost-space -- --ignored --nocapture measure`
/// Reads only, and prints only totals.
#[tokio::test]
#[ignore = "needs a large folder"]
async fn measure() {
    let folder = PathBuf::from(std::env::var_os("SPACE_MEASURE").unwrap());
    let lab = lab(|_| {}).await;
    let peak = || {
        let status = fs::read_to_string("/proc/self/status").unwrap();
        let line = status.lines().find(|l| l.starts_with("VmHWM")).unwrap();
        line.split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u64>()
            .unwrap()
            / 1024
    };
    let before = peak();
    let path = folder.to_str().unwrap().to_owned();
    lab.ask(Req::Scan { path: Some(path) }).await.unwrap();
    let mut watch = lab.space.watch();
    let long = Duration::from_secs(3600);
    let wait = watch.wait_for(|s| s.scan.is_none());
    let state = tokio::time::timeout(long, wait)
        .await
        .unwrap()
        .unwrap()
        .clone();
    let s = &state.scans[0];
    let kept = fs::read_dir(lab.base.join("data"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    println!(
        "{} files, {} folders, {} denied, {} MB in {} ms; memory {before} -> {} MB; saved {} KB",
        s.files,
        s.folders,
        s.denied,
        s.bytes >> 20,
        s.took_ms,
        peak(),
        kept.metadata().unwrap().len() / 1024,
    );
}
