//! Large things that only an administrator can clean. They are measured where that is allowed and
//! shown with the command. Nothing here is ever run or removed.

use std::path::{Path, PathBuf};

use deskroost_proto::space::Manual;

/// `root` is `/` except in tests; `running` is the kernel in use.
pub fn manual(root: &Path, home: &Path, running: &str) -> Vec<Manual> {
    let mut all = Vec::new();
    let mut add = |name: &str, about: &str, command: &str, paths: &[PathBuf]| {
        if paths.iter().any(|p| p.is_dir()) {
            all.push(Manual {
                name: name.into(),
                about: about.into(),
                command: command.into(),
                bytes: size(paths),
            });
        }
    };
    add(
        "Downloaded system packages (apt)",
        "Installed programs stay. Packages are downloaded again when needed.",
        "sudo apt clean",
        &[root.join("var/cache/apt/archives")],
    );
    add(
        "Downloaded system packages (dnf)",
        "Installed programs stay. Package lists are downloaded again when needed.",
        "sudo dnf clean all",
        &[root.join("var/cache/libdnf5"), root.join("var/cache/dnf")],
    );
    add(
        "System log",
        "Removes log entries older than two weeks.",
        "sudo journalctl --vacuum-time=2weeks",
        &[root.join("var/log/journal")],
    );
    let old = old_kernels(root, running);
    if !old.is_empty() {
        let command = if root.join("etc/debian_version").exists() {
            "sudo apt autoremove --purge"
        } else {
            "sudo dnf remove --oldinstallonly"
        };
        let about = format!(
            "{} besides the running and the newest one. Your system may keep one as a spare.",
            old.len()
        );
        let mut paths: Vec<_> = old
            .iter()
            .map(|v| root.join("lib/modules").join(v))
            .collect();
        let boot = std::fs::read_dir(root.join("boot")).into_iter().flatten();
        paths.extend(boot.flatten().map(|n| n.path()).filter(|p| {
            let name = p.to_string_lossy();
            old.iter().any(|v| name.contains(&format!("-{v}")))
        }));
        add("Old kernels", &about, command, &paths);
    }
    add(
        "Docker",
        "Removes stopped containers, unused networks and images without a name.",
        "sudo docker system prune",
        &[root.join("var/lib/docker")],
    );
    add(
        "Podman",
        "Removes stopped containers, unused networks and images without a name.",
        "podman system prune",
        &[home.join(".local/share/containers/storage")],
    );
    all
}

/// `None` when nothing could be read.
fn size(paths: &[PathBuf]) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    let (mut bytes, mut files, mut refused) = (0, 0_u64, false);
    let mut todo = paths.to_vec();
    while let Some(path) = todo.pop() {
        if let Ok(meta) = path.symlink_metadata()
            && !meta.is_dir()
        {
            files += 1;
            bytes += meta.blocks() * 512;
            continue;
        }
        let Ok(names) = std::fs::read_dir(&path) else {
            refused |= path.exists();
            continue;
        };
        todo.extend(names.flatten().map(|n| n.path()));
    }
    (files > 0 || !refused).then_some(bytes)
}

fn old_kernels(root: &Path, running: &str) -> Vec<String> {
    let Ok(names) = std::fs::read_dir(root.join("lib/modules")) else {
        return Vec::new();
    };
    let names = names
        .flatten()
        .filter_map(|n| n.file_name().into_string().ok());
    let mut all: Vec<String> = names.collect();
    all.sort_by_key(|v| numbers(v));
    all.pop();
    all.retain(|v| v != running);
    all
}

fn numbers(version: &str) -> Vec<u64> {
    let parts = version.split(|c: char| !c.is_ascii_digit());
    parts.filter_map(|p| p.parse().ok()).collect()
}
