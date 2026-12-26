#![allow(clippy::unwrap_used)]

use std::ffi::OsStr;
use std::fs::{self, File};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use deskroost_proto::files::*;
use deskroost_proto::{AgentReply, AgentReq, ApiError, PcId, PcInfo, Pcs};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::{Files, FilesConfig, routes};

struct Pc {
    files: Arc<Files>,
    root: TempDir,
}

impl Pc {
    async fn new() -> Self {
        let root = TempDir::new().unwrap();
        for d in ["home", "data"] {
            fs::create_dir(root.path().join(d)).unwrap();
        }
        let files = Self::open(root.path());
        Self { files, root }
    }

    fn open(root: &Path) -> Arc<Files> {
        let cfg = FilesConfig {
            home: root.join("home"),
            data: root.join("data"),
        };
        Files::with_trash(cfg, root.join("trash")).unwrap()
    }

    fn at(&self, path: &str) -> PathBuf {
        self.root.path().join("home").join(path)
    }

    fn write(&self, path: &str, text: &str) -> PathBuf {
        let p = self.at(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        p
    }

    /// Changes only what lies in this test's own temporary folders, whatever the code under test does.
    async fn ask(&self, req: Req) -> Result<Reply, ApiError> {
        let paths = match &req {
            Req::Delete { paths, .. } | Req::Move { paths, .. } => paths.as_slice(),
            Req::Rename { path, .. } => std::slice::from_ref(path),
            _ => &[],
        };
        for p in paths {
            let p = decode(p).unwrap();
            let own_trash = format!(
                "/dev/shm/.Trash-{}/files/deskroost-test-",
                crate::sys::user()
            );
            let shared =
                |p: &str| p.starts_with("/dev/shm/.tmp-deskroost") || p.starts_with(&own_trash);
            assert!(
                p.starts_with(self.root.path()) || p.to_str().is_some_and(shared),
                "{p:?}"
            );
        }
        self.files.request(req).await
    }

    async fn list(&self, folder: &Path) -> Folder {
        let folder = Some(encode(folder));
        match self.ask(Req::List { folder }).await.unwrap() {
            Reply::Folder(f) => f,
            other => panic!("{other:?}"),
        }
    }

    async fn start(&self, req: Req) -> u64 {
        match self.ask(req).await.unwrap() {
            Reply::Id(id) => id,
            other => panic!("{other:?}"),
        }
    }

    async fn job(&self, id: u64) -> Job {
        match self.ask(Req::State).await.unwrap() {
            Reply::State(s) => s.jobs.into_iter().find(|j| j.id == id).unwrap(),
            other => panic!("{other:?}"),
        }
    }

    async fn until(&self, id: u64, what: impl Fn(&Job) -> bool) -> Job {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let job = self.job(id).await;
            if what(&job) {
                return job;
            }
            assert!(Instant::now() < end, "{job:?}");
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    async fn asking(&self, id: u64) -> JobStatus {
        self.until(id, |j| matches!(j.status, JobStatus::Asking { .. }))
            .await
            .status
    }

    async fn done(&self, req: Req) -> Job {
        let id = self.start(req).await;
        self.ended(id).await
    }

    async fn ended(&self, id: u64) -> Job {
        self.until(id, |j| {
            matches!(j.status, JobStatus::Done | JobStatus::Cancelled)
        })
        .await
    }

    /// No unfinished copy is left in `folder` and nothing is noted about one.
    fn assert_tidy(&self, folder: &Path) {
        let left: Vec<_> = names(folder)
            .into_iter()
            .filter(|n| n.starts_with(".deskroost"))
            .collect();
        assert_eq!(left, [""; 0]);
        assert_eq!(names(&self.root.path().join("data/files-parts")), [""; 0]);
    }
}

fn names(folder: &Path) -> Vec<String> {
    let mut all: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    all.sort();
    all
}

fn text(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

fn copy(paths: &[&Path], to: &Path) -> Req {
    Req::Copy {
        paths: paths.iter().map(encode).collect(),
        to: encode(to),
    }
}
fn moved(paths: &[&Path], to: &Path) -> Req {
    Req::Move {
        paths: paths.iter().map(encode).collect(),
        to: encode(to),
    }
}
fn delete(paths: &[&Path], permanent: bool) -> Req {
    Req::Delete {
        paths: paths.iter().map(encode).collect(),
        permanent,
    }
}

/// A temporary folder on another drive than the usual one.
fn other_drive(pc: &Pc) -> TempDir {
    let other = tempfile::Builder::new()
        .prefix(".tmp-deskroost")
        .tempdir_in("/dev/shm")
        .unwrap();
    let dev = |p: &Path| fs::metadata(p).unwrap().dev();
    assert_ne!(dev(other.path()), dev(pc.root.path()));
    other
}

#[tokio::test]
async fn lists_what_is_there() {
    let pc = Pc::new().await;
    pc.write("notes.txt", "12345");
    pc.write(".hidden", "");
    pc.write("sub/x", "");
    symlink("sub", pc.at("to-folder")).unwrap();
    symlink("/nowhere", pc.at("broken")).unwrap();
    let odd = OsStr::from_bytes(b"caf\xe9\n.txt");
    fs::write(pc.at("").join(odd), "x").unwrap();
    let locked = pc.write("locked", "");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o400)).unwrap();
    let Reply::Folder(f) = pc.ask(Req::List { folder: None }).await.unwrap() else {
        panic!()
    };
    assert_eq!(f.path, encode(pc.root.path().join("home")));
    assert!(f.writable && !f.trash && !f.cut);
    assert_eq!(f.total, 7);
    let of = |n: &str| f.entries.iter().find(|e| e.name == n).unwrap().clone();
    let notes = of("notes.txt");
    assert_eq!(
        (notes.kind, notes.size, notes.link, notes.writable),
        (Kind::File, 5, None, true)
    );
    assert!((notes.modified - now()).abs() < 60_000);
    assert_eq!(
        (of("to-folder").kind, of("to-folder").link.as_deref()),
        (Kind::Folder, Some("sub"))
    );
    assert_eq!(
        (of("broken").kind, of("broken").link.as_deref()),
        (Kind::Broken, Some("/nowhere"))
    );
    assert!(!of("locked").writable);
    // The odd name works in later requests.
    let odd = of("caf\0e9\n.txt");
    let path = format!("{}/{}", f.path, odd.name);
    let Reply::Path(new) = pc
        .ask(Req::Rename {
            path,
            name: "plain".into(),
        })
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(text(decode(&new).unwrap()), "x");
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

#[tokio::test]
async fn folders_that_cannot_be_read_say_why() {
    let pc = Pc::new().await;
    fs::create_dir(pc.at("closed")).unwrap();
    fs::set_permissions(pc.at("closed"), fs::Permissions::from_mode(0o0)).unwrap();
    let why = |p: PathBuf| {
        let req = Req::List {
            folder: Some(encode(p)),
        };
        async { pc.ask(req).await.unwrap_err().to_string() }
    };
    assert!(
        why(pc.at("closed"))
            .await
            .contains("do not have permission")
    );
    assert!(why(pc.at("missing")).await.contains("no longer exists"));
    let bad = pc
        .ask(Req::List {
            folder: Some("../etc".into()),
        })
        .await;
    assert!(matches!(bad, Err(ApiError::BadRequest(_))));
}

#[tokio::test]
async fn a_huge_folder_comes_in_pages() {
    let pc = Pc::new().await;
    fs::create_dir(pc.at("many")).unwrap();
    for i in 0..20_000 {
        File::create(pc.at(&format!("many/file with a longer name {i:06}.txt"))).unwrap();
    }
    let first = pc.list(&pc.at("many")).await;
    assert_eq!(first.total, 20_000);
    let mut all = first.entries;
    assert!(all.len() < 20_000);
    while all.len() < first.total {
        let more = pc
            .ask(Req::More {
                id: first.id,
                from: all.len(),
            })
            .await
            .unwrap();
        assert!(serde_json::to_string(&more).unwrap().len() < 1_000_000);
        let Reply::More(more) = more else { panic!() };
        assert!(!more.is_empty());
        all.extend(more);
    }
    let mut names: Vec<_> = all.into_iter().map(|e| e.name).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), 20_000);
    // The last page was read, so nothing is kept.
    assert!(
        pc.ask(Req::More {
            id: first.id,
            from: 0
        })
        .await
        .is_err()
    );
}

#[tokio::test]
async fn searches_below_a_folder() {
    let pc = Pc::new().await;
    pc.write("a/b/Report.md", "");
    pc.write("report-top", "");
    pc.write(".cache/report", "");
    symlink(pc.at(""), pc.at("a/loop")).unwrap();
    let find = |hidden| {
        let req = Req::Search {
            folder: encode(pc.at("")),
            text: "REPORT".into(),
            hidden,
        };
        async {
            let id = pc.start(req).await;
            let mut hits = Vec::new();
            loop {
                let Reply::Found(f) = pc
                    .ask(Req::Found {
                        id,
                        from: hits.len(),
                    })
                    .await
                    .unwrap()
                else {
                    panic!()
                };
                hits.extend(f.hits.into_iter().map(|h| h.name));
                if f.done {
                    hits.sort();
                    return hits;
                }
            }
        }
    };
    assert_eq!(find(false).await, ["a/b/Report.md", "report-top"]);
    assert_eq!(
        find(true).await,
        [".cache/report", "a/b/Report.md", "report-top"]
    );
}

#[tokio::test]
async fn a_search_stops_at_its_limit_and_when_told() {
    let pc = Pc::new().await;
    for i in 0..1200 {
        pc.write(&format!("hit{i}"), "");
    }
    let req = || Req::Search {
        folder: encode(pc.at("")),
        text: "hit".into(),
        hidden: false,
    };
    let id = pc.start(req()).await;
    let mut n = 0;
    loop {
        let Reply::Found(f) = pc.ask(Req::Found { id, from: n }).await.unwrap() else {
            panic!()
        };
        n += f.hits.len();
        if f.done {
            assert!(f.cut);
            break;
        }
    }
    assert_eq!(n, 1000);
    let id = pc.start(req()).await;
    pc.ask(Req::StopSearch { id }).await.unwrap();
    assert!(matches!(
        pc.ask(Req::Found { id, from: 0 }).await,
        Err(ApiError::NotFound(_))
    ));
}

#[tokio::test]
async fn new_folder_and_rename_never_overwrite() {
    let pc = Pc::new().await;
    let a = pc.write("a", "first");
    pc.write("b", "second");
    let new = |name: &str| Req::NewFolder {
        folder: encode(pc.at("")),
        name: name.into(),
    };
    pc.ask(new("made")).await.unwrap();
    assert!(pc.at("made").is_dir());
    assert!(
        pc.ask(new("made"))
            .await
            .unwrap_err()
            .to_string()
            .contains("already there")
    );
    for bad in ["", "..", "x/y"] {
        assert!(pc.ask(new(bad)).await.is_err());
    }
    let to = |name: &str| Req::Rename {
        path: encode(&a),
        name: name.into(),
    };
    assert!(
        pc.ask(to("b"))
            .await
            .unwrap_err()
            .to_string()
            .contains("already there")
    );
    assert_eq!(
        (text(&a), text(pc.at("b"))),
        ("first".into(), "second".into())
    );
    pc.ask(to("c")).await.unwrap();
    assert_eq!(text(pc.at("c")), "first");
}

#[tokio::test]
async fn deleting_goes_to_the_trash_by_the_standard() {
    let pc = Pc::new().await;
    let a = pc.write("day 1/ü%.txt", "one");
    let link_target = pc.write("keep/me", "stays");
    symlink(pc.at("keep"), pc.at("link")).unwrap();
    let job = pc.done(delete(&[&a, &pc.at("link")], false)).await;
    assert_eq!(
        (job.kind, job.failed, job.done, job.total),
        (JobKind::Trash, 0, 2, Some(2))
    );
    assert!(!a.exists());
    assert_eq!(text(link_target), "stays");
    let trash = pc.root.path().join("trash");
    assert_eq!(names(&trash.join("files")), ["link", "ü%.txt"]);
    let info = text(trash.join("info/ü%.txt.trashinfo"));
    let lines: Vec<_> = info.lines().collect();
    let real = pc.at("").canonicalize().unwrap();
    assert_eq!(lines[0], "[Trash Info]");
    assert_eq!(
        lines[1],
        format!("Path={}/day%201/%C3%BC%25.txt", real.display())
    );
    let date = lines[2].strip_prefix("DeletionDate=").unwrap();
    assert_eq!((date.len(), &date[4..5], &date[10..11]), (19, "-", "T"));
    // The same name again gets another name in the trash.
    let a = pc.write("day 1/ü%.txt", "two");
    pc.done(delete(&[&a], false)).await;
    assert_eq!(text(trash.join("files/ü% (2).txt")), "two");
    assert!(trash.join("info/ü% (2).txt.trashinfo").exists());
    // In the trash only permanently, and then the note goes too.
    let inside = trash.join("files/ü%.txt");
    assert!(pc.ask(delete(&[&inside], false)).await.is_err());
    assert!(pc.list(&trash.join("files")).await.trash);
    pc.done(delete(&[&inside], true)).await;
    assert_eq!(
        names(&trash.join("info")),
        ["link.trashinfo", "ü% (2).txt.trashinfo"]
    );
}

#[tokio::test]
async fn another_drive_has_its_own_trash() {
    let pc = Pc::new().await;
    let other = other_drive(&pc);
    let name = format!("deskroost-test-{}", std::process::id());
    let file = other.path().join(&name);
    fs::write(&file, "x").unwrap();
    let job = pc.done(delete(&[&file], false)).await;
    assert_eq!(job.problems, [""; 0]);
    assert!(!file.exists());
    let trash = PathBuf::from(format!("/dev/shm/.Trash-{}", crate::sys::user()));
    let info = trash.join(format!("info/{name}.trashinfo"));
    let below = other.path().strip_prefix("/dev/shm").unwrap();
    assert!(text(&info).contains(&format!("Path={}/{name}\n", below.display())));
    let Reply::Places(places) = pc.ask(Req::Places).await.unwrap() else {
        panic!()
    };
    assert!(places.trash.contains(&encode(trash.join("files"))));
    pc.done(delete(&[&trash.join("files").join(&name)], true))
        .await;
    assert!(!info.exists());
    // Only when nothing else is in it.
    for d in ["files", "info", ""] {
        let _ = fs::remove_dir(trash.join(d));
    }
}

#[tokio::test]
async fn deleting_for_good_does_not_follow_links() {
    let pc = Pc::new().await;
    pc.write("outside/file", "stays");
    pc.write("tree/deep/er/file", "");
    symlink(pc.at("outside"), pc.at("tree/deep/link")).unwrap();
    symlink(pc.at("outside/file"), pc.at("tree/file-link")).unwrap();
    let job = pc.done(delete(&[&pc.at("tree")], true)).await;
    assert_eq!((job.failed, job.done, job.total), (0, 6, Some(6)));
    assert!(!pc.at("tree").exists());
    assert_eq!(text(pc.at("outside/file")), "stays");
}

#[tokio::test]
async fn what_may_not_be_deleted_is_reported() {
    let pc = Pc::new().await;
    pc.write("tree/closed/file", "");
    pc.write("fine", "");
    fs::set_permissions(pc.at("tree/closed"), fs::Permissions::from_mode(0o500)).unwrap();
    let job = pc
        .done(delete(&[&pc.at("tree"), &pc.at("fine")], true))
        .await;
    assert_eq!(job.failed, 1);
    assert_eq!(
        job.problems,
        ["“tree/closed/file”: you do not have permission"]
    );
    assert!(pc.at("tree/closed/file").exists() && !pc.at("fine").exists());
}

/// Asks the guard only: nothing here can delete anything.
#[test]
fn home_drives_and_what_holds_them_are_protected() {
    let root = TempDir::new().unwrap();
    let home = root.path().join("home");
    fs::create_dir(&home).unwrap();
    symlink(root.path(), home.join("way-round")).unwrap();
    let guard = crate::guard::Guard::new(&home);
    let round = home.join("way-round/home");
    for path in [
        Path::new("/"),
        Path::new("/proc"),
        Path::new("/dev/shm"),
        Path::new("/dev"),
        &home,
        &round,
        root.path(),
    ] {
        assert!(guard.check(path).is_err(), "{path:?}");
        let all = guard.check_all(&[home.join("way-round"), path.to_owned()]);
        assert!(matches!(all, Err(ApiError::BadRequest(_))), "{path:?}");
    }
    // The link itself is an ordinary item.
    assert!(guard.check(&home.join("way-round")).is_ok());
}

#[tokio::test]
async fn every_change_asks_the_guard() {
    let pc = Pc::new().await;
    let (home, to) = (pc.at(""), pc.root.path().join("to"));
    fs::create_dir(&to).unwrap();
    for req in [
        delete(&[&home], true),
        delete(&[&home], false),
        moved(&[&home], &to),
        Req::Rename {
            path: encode(&home),
            name: "x".into(),
        },
    ] {
        let refused = pc.ask(req).await.unwrap_err();
        assert!(
            refused.to_string().contains("is your home folder"),
            "{refused}"
        );
    }
    assert!(home.is_dir());
}

#[tokio::test]
async fn copies_a_tree_as_it_is() {
    let pc = Pc::new().await;
    let run = pc.write("src/bin/run", "#!/bin/sh");
    fs::set_permissions(&run, fs::Permissions::from_mode(0o750)).unwrap();
    pc.write("src/readonly/file", "r");
    symlink("bin/run", pc.at("src/link")).unwrap();
    let old = SystemTime::now() - Duration::from_secs(100_000);
    File::open(&run).unwrap().set_modified(old).unwrap();
    fs::set_permissions(pc.at("src/readonly"), fs::Permissions::from_mode(0o500)).unwrap();
    fs::create_dir(pc.at("to")).unwrap();
    let job = pc.done(copy(&[&pc.at("src")], &pc.at("to"))).await;
    assert_eq!(
        (job.failed, job.bytes, job.total, job.done),
        (0, true, Some(17), 17)
    );
    let new = fs::metadata(pc.at("to/src/bin/run")).unwrap();
    assert_eq!(new.mode() & 0o7777, 0o750);
    assert_eq!(new.modified().unwrap(), old);
    assert_eq!(
        fs::read_link(pc.at("to/src/link")).unwrap(),
        Path::new("bin/run")
    );
    assert_eq!(
        fs::metadata(pc.at("to/src/readonly")).unwrap().mode() & 0o777,
        0o500
    );
    assert_eq!(text(pc.at("src/readonly/file")), "r");
    pc.assert_tidy(&pc.at("to"));
}

#[tokio::test]
async fn holes_stay_holes() {
    let pc = Pc::new().await;
    let f = File::create(pc.at("sparse")).unwrap();
    std::os::unix::fs::FileExt::write_all_at(&f, b"middle", 50 << 20).unwrap();
    f.set_len(100 << 20).unwrap();
    fs::create_dir(pc.at("to")).unwrap();
    let job = pc.done(copy(&[&pc.at("sparse")], &pc.at("to"))).await;
    assert_eq!((job.failed, job.done), (0, 100 << 20));
    let new = fs::metadata(pc.at("to/sparse")).unwrap();
    assert_eq!(new.len(), 100 << 20);
    assert!(new.blocks() * 512 < 1 << 20, "{}", new.blocks());
    assert!(fs::read(pc.at("sparse")).unwrap() == fs::read(pc.at("to/sparse")).unwrap());
}

#[tokio::test]
async fn a_clash_is_the_users_choice() {
    let pc = Pc::new().await;
    for n in ["a.txt", "b.txt", "c.txt", "d.txt"] {
        pc.write(n, "new");
        pc.write(&format!("to/{n}"), "old");
    }
    let from = ["a.txt", "b.txt", "c.txt", "d.txt"].map(|n| pc.at(n));
    let from: Vec<_> = from.iter().map(PathBuf::as_path).collect();
    let id = pc.start(copy(&from, &pc.at("to"))).await;
    let answer = |clash, all| {
        pc.ask(Req::Answer {
            job: id,
            clash,
            all,
        })
    };
    let asks = |n: &str| JobStatus::Asking {
        name: n.into(),
        folder: false,
        only_beside: false,
    };
    for (n, clash, all) in [
        ("a.txt", OnClash::Skip, false),
        ("b.txt", OnClash::Replace, false),
        ("c.txt", OnClash::KeepBoth, true),
    ] {
        pc.until(id, |j| j.status == asks(n)).await;
        answer(clash, all).await.unwrap();
    }
    assert_eq!(pc.ended(id).await.failed, 0);
    let to = |n: &str| text(pc.at("to").join(n));
    assert_eq!((to("a.txt"), to("b.txt")), ("old".into(), "new".into()));
    assert_eq!((to("c.txt"), to("c (2).txt")), ("old".into(), "new".into()));
    assert_eq!((to("d.txt"), to("d (2).txt")), ("old".into(), "new".into()));
    // What was replaced can be had back.
    assert_eq!(text(pc.root.path().join("trash/files/b.txt")), "old");
    pc.assert_tidy(&pc.at("to"));
}

#[tokio::test]
async fn an_item_never_replaces_itself_or_what_holds_it() {
    let pc = Pc::new().await;
    let a = pc.write("x/x/file", "1");
    let id = pc.start(copy(&[&a], &pc.at("x/x"))).await;
    assert!(matches!(
        pc.asking(id).await,
        JobStatus::Asking {
            only_beside: true,
            ..
        }
    ));
    let refused = pc
        .ask(Req::Answer {
            job: id,
            clash: OnClash::Replace,
            all: true,
        })
        .await;
    assert!(refused.is_err());
    pc.ask(Req::Answer {
        job: id,
        clash: OnClash::KeepBoth,
        all: false,
    })
    .await
    .unwrap();
    pc.ended(id).await;
    assert_eq!(names(&pc.at("x/x")), ["file", "file (2)"]);
    // `x/x` to where `x` is.
    let id = pc.start(moved(&[&pc.at("x/x")], &pc.at(""))).await;
    assert!(matches!(
        pc.asking(id).await,
        JobStatus::Asking {
            only_beside: true,
            folder: true,
            ..
        }
    ));
    pc.ask(Req::Answer {
        job: id,
        clash: OnClash::Skip,
        all: false,
    })
    .await
    .unwrap();
    pc.ended(id).await;
    assert_eq!(text(a), "1");
    let job = pc.done(copy(&[&pc.at("x")], &pc.at("x/x"))).await;
    assert_eq!(job.problems, ["“x”: a folder cannot be put into itself"]);
}

#[tokio::test]
async fn moves_on_one_drive_and_to_another() {
    let pc = Pc::new().await;
    let other = other_drive(&pc);
    pc.write("tree/a/file", "content");
    pc.write("outside/file", "stays");
    symlink(pc.at("outside"), pc.at("tree/link")).unwrap();
    fs::create_dir(pc.at("to")).unwrap();
    let job = pc.done(moved(&[&pc.at("tree")], &pc.at("to"))).await;
    assert_eq!((job.failed, job.bytes), (0, false));
    let job = pc.done(moved(&[&pc.at("to/tree")], other.path())).await;
    assert_eq!((job.problems, job.bytes), (vec![], true));
    assert!(!pc.at("to/tree").exists() && !pc.at("tree").exists());
    assert_eq!(text(other.path().join("tree/a/file")), "content");
    assert!(other.path().join("tree/link").is_symlink());
    assert_eq!(text(pc.at("outside/file")), "stays");
    pc.assert_tidy(other.path());
}

fn pipe(path: &Path) {
    assert!(
        std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
}

#[tokio::test]
async fn a_move_to_another_drive_loses_nothing() {
    let pc = Pc::new().await;
    let other = other_drive(&pc);
    pc.write("tree/file", "x");
    pipe(&pc.at("tree/pipe"));
    let job = pc.done(moved(&[&pc.at("tree")], other.path())).await;
    assert_eq!(
        job.problems,
        ["“tree/pipe”: a pipe, socket or device cannot be moved to another drive"]
    );
    assert_eq!(names(&pc.at("tree")), ["file", "pipe"]);
    assert_eq!(names(other.path()), [""; 0]);
    // A copy may go on without it, but says so.
    let job = pc.done(copy(&[&pc.at("tree")], other.path())).await;
    assert_eq!(
        job.problems,
        ["“tree”: copied, but without pipes, sockets and devices (1)"]
    );
    assert_eq!(names(&other.path().join("tree")), ["file"]);
    pc.assert_tidy(other.path());
}

#[test]
fn only_what_was_copied_is_removed() {
    use crate::sys::Dir;
    let root = TempDir::new().unwrap();
    let at = |p: &str| root.path().join(p);
    for (p, t) in [
        ("a/t/same", "1"),
        ("b/t/same", "1"),
        ("a/t/changed", "22"),
        ("b/t/changed", "1"),
        ("a/t/added", "1"),
    ] {
        fs::create_dir_all(at(p).parent().unwrap()).unwrap();
        fs::write(at(p), t).unwrap();
    }
    let (a, b) = (Dir::open(&at("a")).unwrap(), Dir::open(&at("b")).unwrap());
    let name = OsStr::new("t");
    assert!(!crate::tree::remove_copied(&a, name, &b, name).unwrap());
    assert_eq!(names(&at("a/t")), ["added", "changed"]);
}

#[tokio::test]
async fn cancelling_a_copy_leaves_nothing() {
    let pc = Pc::new().await;
    let other = other_drive(&pc);
    // Many small files, so that the cancel comes in the middle on any machine.
    for i in 0..30_000 {
        pc.write(&format!("tree/{}/{i}", i % 50), "some text");
    }
    for req in [
        copy(&[&pc.at("tree")], other.path()),
        moved(&[&pc.at("tree")], other.path()),
    ] {
        let id = pc.start(req).await;
        let job = pc
            .until(id, |j| j.status != JobStatus::Counting && j.done > 0)
            .await;
        assert_eq!(job.status, JobStatus::Running);
        pc.ask(Req::Cancel { job: id }).await.unwrap();
        let job = pc.ended(id).await;
        assert_eq!(job.status, JobStatus::Cancelled);
        assert!(job.done < job.total.unwrap());
        assert_eq!(names(other.path()), [""; 0]);
        pc.assert_tidy(other.path());
    }
    assert_eq!(names(&pc.at("tree")).len(), 50);
    assert_eq!(names(&pc.at("tree/7")).len(), 600);
    // A finished job leaves the list the same way.
    let Reply::State(s) = pc.ask(Req::State).await.unwrap() else {
        panic!()
    };
    for j in s.jobs {
        pc.ask(Req::Cancel { job: j.id }).await.unwrap();
    }
    assert_eq!(
        pc.ask(Req::State).await.unwrap(),
        Reply::State(State::default())
    );
}

#[tokio::test]
async fn cancelling_a_question_keeps_both_sides() {
    let pc = Pc::new().await;
    let a = pc.write("a", "new");
    pc.write("to/a", "old");
    let id = pc.start(moved(&[&a], &pc.at("to"))).await;
    pc.asking(id).await;
    pc.ask(Req::Cancel { job: id }).await.unwrap();
    assert_eq!(pc.ended(id).await.status, JobStatus::Cancelled);
    assert_eq!((text(a), text(pc.at("to/a"))), ("new".into(), "old".into()));
}

#[tokio::test]
async fn failed_copies_leave_nothing() {
    let pc = Pc::new().await;
    pc.write("tree/a", "x");
    let closed = pc.write("tree/closed", "x");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o0)).unwrap();
    fs::create_dir(pc.at("to")).unwrap();
    let job = pc.done(copy(&[&pc.at("tree")], &pc.at("to"))).await;
    assert_eq!(job.problems, ["“tree/closed”: you do not have permission"]);
    assert_eq!(names(&pc.at("to")), [""; 0]);
    pc.assert_tidy(&pc.at("to"));
}

#[tokio::test]
async fn the_state_is_pushed_calmly() {
    let pc = Pc::new().await;
    let mut seen = pc.files.watch();
    for i in 0..5_000 {
        pc.write(&format!("tree/{i}"), "x");
    }
    let started = Instant::now();
    let id = pc.start(delete(&[&pc.at("tree")], true)).await;
    let mut changes = 0;
    loop {
        tokio::time::timeout(Duration::from_secs(20), seen.changed())
            .await
            .unwrap()
            .unwrap();
        changes += 1;
        if seen
            .borrow_and_update()
            .jobs
            .iter()
            .any(|j| j.id == id && j.status == JobStatus::Done)
        {
            break;
        }
    }
    assert!(
        changes <= 2 + started.elapsed().as_millis() / 500,
        "{changes} in {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn sizes_of_items() {
    let pc = Pc::new().await;
    pc.write("t/a", "123");
    pc.write("t/b/c", "4567");
    let one = pc.write("one", "1");
    let paths = [pc.at("t"), one, pc.at("gone")]
        .iter()
        .map(encode)
        .collect();
    let sizes = pc.ask(Req::Measure { paths }).await.unwrap();
    assert_eq!(
        sizes,
        Reply::Sizes(Sizes {
            each: vec![Some(7), Some(1), None],
            complete: true
        })
    );
}

// ---------------------------------------------------------------- uploads

async fn upload(pc: &Pc, name: &str, size: u64) -> (u64, bool) {
    let req = Req::Upload {
        folder: encode(pc.at("")),
        name: name.into(),
        size,
    };
    match pc.ask(req).await.unwrap() {
        Reply::Upload { id, exists } => (id, exists),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn an_upload_appears_only_when_complete() {
    let pc = Pc::new().await;
    pc.write("doc", "old");
    let (id, exists) = upload(&pc, "doc", 6).await;
    assert!(exists);
    let write = |offset, data: &str| {
        pc.ask(Req::Write {
            id,
            offset,
            data: STANDARD.encode(data),
        })
    };
    let finish = |clash| pc.ask(Req::Finish { id, clash });
    assert_eq!(write(0, "abc").await.unwrap(), Reply::Received(3));
    // Twice, because an answer can get lost.
    assert_eq!(write(0, "abc").await.unwrap(), Reply::Received(3));
    assert!(write(4, "x").await.is_err(), "a gap");
    assert!(write(3, "defg").await.is_err(), "too long");
    assert!(finish(OnClash::Replace).await.is_err(), "not complete");
    assert_eq!(write(3, "def").await.unwrap(), Reply::Received(6));
    assert_eq!(text(pc.at("doc")), "old");
    assert_eq!(finish(OnClash::Ask).await.unwrap(), Reply::Exists);
    let path = Reply::Path(encode(pc.at("").canonicalize().unwrap().join("doc (2)")));
    assert_eq!(finish(OnClash::KeepBoth).await.unwrap(), path);
    assert_eq!(finish(OnClash::KeepBoth).await.unwrap(), path);
    assert_eq!(text(pc.at("doc (2)")), "abcdef");
    pc.assert_tidy(&pc.at(""));
}

#[tokio::test]
async fn unfinished_uploads_are_cleaned_up() {
    let pc = Pc::new().await;
    let (stopped, _) = upload(&pc, "a", 5).await;
    upload(&pc, "b", 5).await;
    assert_eq!(names(&pc.at("")).len(), 2);
    pc.ask(Req::StopUpload { id: stopped }).await.unwrap();
    assert_eq!(names(&pc.at("")).len(), 1);
    pc.files.uploads.tidy(Duration::ZERO);
    pc.assert_tidy(&pc.at(""));
    // After a crash the next start does it, for trees too, and touches nothing else.
    pc.write(".deskroost-part-1/x/y", "");
    pc.write("mine", "stays");
    let notes = pc.root.path().join("data/files-parts");
    fs::write(
        notes.join("1"),
        pc.at(".deskroost-part-1").as_os_str().as_bytes(),
    )
    .unwrap();
    fs::write(notes.join("2"), pc.at("mine").as_os_str().as_bytes()).unwrap();
    let _again = Pc::open(pc.root.path());
    let end = Instant::now() + Duration::from_secs(5);
    while names(&notes) != [""; 0] {
        assert!(Instant::now() < end);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(names(&pc.at("")), ["mine"]);
}

// ---------------------------------------------------------------- HTTP

struct OnePc(Arc<Files>);

#[async_trait::async_trait]
impl Pcs for OnePc {
    fn pcs(&self) -> Vec<PcInfo> {
        Vec::new()
    }
    async fn request(&self, _: &PcId, req: AgentReq) -> Result<AgentReply, ApiError> {
        // Every fifth time the PC is busy, as it can be in real life.
        if rand::random::<u8>().is_multiple_of(5) {
            return Err(ApiError::Unavailable("this PC is busy".into()));
        }
        match req {
            AgentReq::Files(req) => self.0.request(req).await.map(AgentReply::Files),
            _ => Err(ApiError::Internal),
        }
    }
}

async fn post(
    app: &axum::Router,
    url: &str,
    body: impl Into<Body>,
) -> (StatusCode, serde_json::Value) {
    let req = Request::post(url)
        .header("content-type", "application/json")
        .body(body.into())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let body = to_bytes(res.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

/// The address of a download, asked for until the PC is not busy.
async fn download_of(app: &axum::Router, path: &Path) -> String {
    let want = serde_json::json!({ "pc": "pc", "path": encode(path) }).to_string();
    loop {
        let (status, body) = post(app, "/api/files/download", want.clone()).await;
        if status == StatusCode::OK {
            return body["url"].as_str().unwrap().to_owned();
        }
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    }
}

#[tokio::test]
async fn files_travel_over_http() {
    let pc = Pc::new().await;
    let app = routes(Arc::new(OnePc(pc.files.clone())));
    let data: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
    let (id, _) = upload(&pc, "ü.html", data.len() as u64).await;
    let mut at = 0;
    while at < data.len() {
        let end = (at + 1_000_000).min(data.len());
        let (status, received) = post(
            &app,
            &format!("/api/files/upload/pc/{id}/{at}"),
            data[at..end].to_vec(),
        )
        .await;
        assert_eq!(
            (status, received.as_u64()),
            (StatusCode::OK, Some(end as u64))
        );
        at = end;
    }
    pc.ask(Req::Finish {
        id,
        clash: OnClash::Ask,
    })
    .await
    .unwrap();
    assert!(fs::read(pc.at("ü.html")).unwrap() == data);
    let too_much = post(
        &app,
        &format!("/api/files/upload/pc/{id}/0"),
        vec![0; 3 << 20],
    )
    .await;
    assert_eq!(too_much.0, StatusCode::PAYLOAD_TOO_LARGE);

    let url = download_of(&app, &pc.at("ü.html")).await;
    let head = app
        .clone()
        .oneshot(Request::head(&url).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(head.status(), StatusCode::METHOD_NOT_ALLOWED);
    let get = || {
        app.clone()
            .oneshot(Request::get(&url).body(Body::empty()).unwrap())
    };
    let res = get().await.unwrap();
    assert_eq!(res.headers()["content-type"], "application/octet-stream");
    assert_eq!(res.headers()["content-length"], "3000000");
    assert_eq!(
        res.headers()["content-disposition"],
        "attachment; filename=\"_.html\"; filename*=UTF-8''%C3%BC.html"
    );
    assert!(to_bytes(res.into_body(), 4_000_000).await.unwrap() == data);
    assert_eq!(
        get().await.unwrap().status(),
        StatusCode::NOT_FOUND,
        "a ticket works once"
    );
}

#[tokio::test]
async fn a_download_of_a_replaced_file_breaks_off() {
    let pc = Pc::new().await;
    let app = routes(Arc::new(OnePc(pc.files.clone())));
    let file = pc.write("f", "first");
    let url = download_of(&app, &file).await;
    fs::rename(pc.write("g", "other"), &file).unwrap();
    let res = app
        .oneshot(Request::get(&url).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert!(to_bytes(res.into_body(), 100).await.is_err());
}

#[tokio::test]
async fn folders_and_pipes_are_not_downloads() {
    let pc = Pc::new().await;
    pipe(&pc.at("pipe"));
    for p in [pc.at(""), pc.at("pipe")] {
        assert!(matches!(
            pc.ask(Req::Open { path: encode(p) }).await,
            Err(ApiError::BadRequest(_))
        ));
    }
}

#[tokio::test]
async fn a_file_has_an_address_to_look_at_it() {
    let pc = Pc::new().await;
    let app = routes(Arc::new(OnePc(pc.files.clone())));
    let get = async |name: &str, range: Option<&str>| {
        let path = encode(pc.at(name)).replace(' ', "%20");
        let mut req = Request::get(format!("/api/files/raw/pc{path}"));
        if let Some(r) = range {
            req = req.header("range", r);
        }
        let req = req.body(Body::empty()).unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        let (head, body) = res.into_parts();
        let text = |n: &str| {
            head.headers
                .get(n)
                .map_or(String::new(), |v| v.to_str().unwrap().to_owned())
        };
        let kept = (
            text("content-type"),
            text("content-security-policy"),
            text("content-range"),
        );
        (head.status, kept, to_bytes(body, 1 << 20).await.unwrap())
    };
    pc.write("a page.html", "<script>1</script>");
    let (status, (kind, policy, _), body) = get("a page.html", None).await;
    assert_eq!(
        (status, &body[..]),
        (StatusCode::OK, &b"<script>1</script>"[..])
    );
    assert_eq!(kind, "text/html; charset=utf-8");
    assert!(policy.starts_with("sandbox ") && !policy.contains("allow-same-origin"));
    assert!(!policy.contains("allow-top-navigation"));

    pc.write("logo.svg", "<svg/>");
    let (_, (kind, policy, _), _) = get("logo.svg", None).await;
    assert_eq!(kind, "image/svg+xml");
    assert!(policy.contains("sandbox;") && !policy.contains("allow-scripts"));

    // In a sandbox it would play inside the app, but not in a tab of its own.
    pc.write("clip.mp4", "x");
    let (_, (kind, policy, _), _) = get("clip.mp4", None).await;
    assert_eq!(kind, "video/mp4");
    assert!(!policy.contains("sandbox") && policy.contains("media-src 'self'"));
    assert!(policy.starts_with("default-src 'none';") && !policy.contains("script"));

    pc.write("Makefile", "all: x");
    let (status, (kind, _, range), body) = get("Makefile", Some("bytes=5-")).await;
    assert_eq!(
        (status, &body[..]),
        (StatusCode::PARTIAL_CONTENT, &b"x"[..])
    );
    assert_eq!(
        (&kind[..], &range[..]),
        ("text/plain; charset=utf-8", "bytes 5-5/6")
    );
    assert_eq!(
        get("Makefile", Some("bytes=6-")).await.0,
        StatusCode::RANGE_NOT_SATISFIABLE
    );

    pc.write("data", "a\0b");
    assert_eq!(get("data", None).await.1.0, "application/octet-stream");
    pc.write("empty", "");
    assert_eq!(get("empty", Some("bytes=0-99")).await.0, StatusCode::OK);
    assert_eq!(get("missing", None).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(get("", None).await.0, StatusCode::BAD_REQUEST);
}
