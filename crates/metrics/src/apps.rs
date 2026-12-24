//! Decides which app a process belongs to.
//!
//! Only names of programs, packages and scripts leave this module. Command lines can hold secrets,
//! so they are never kept.

/// The app a cgroup path names, following the systemd desktop naming (`app-<launcher>-<id>-<n>.scope`)
/// and snap. `None` for services, terminals' per-tab scopes and everything else.
pub fn from_cgroup(cgroup: &str) -> Option<String> {
    let path = cgroup
        .lines()
        .find_map(|l| l.strip_prefix("0::"))
        .or_else(|| {
            cgroup
                .lines()
                .find_map(|l| l.split_once(":name=systemd:").map(|p| p.1))
        })?;
    // A terminal's tab can run anything, so the terminal around it says nothing about it.
    let in_tab = |unit: &str| unit.starts_with("tmux-spawn-") || unit.starts_with("vte-spawn-");
    if path.split('/').any(in_tab) {
        return None;
    }
    path.rsplit('/').find_map(from_unit)
}

fn from_unit(unit: &str) -> Option<String> {
    if let Some(snap) = unit.strip_prefix("snap.") {
        return snap.split('.').next().map(friendly);
    }
    let (body, suffix) = unit.strip_prefix("app-")?.rsplit_once('.')?;
    let body = match suffix {
        "scope" => body.rsplit_once('-').map_or(body, |p| p.0),
        "service" => body.split('@').next()?,
        "slice" => body,
        _ => return None,
    };
    // A dash inside a name is escaped, so the last dash separates the launcher from the id.
    let id = unescape(body.rsplit('-').next()?);
    // D-Bus activation: `dbus-:1.2-org.example.App`.
    let id = match id.strip_prefix("dbus-:") {
        Some(rest) => rest.split_once('-')?.1,
        None => &id,
    };
    (!id.is_empty()).then(|| friendly(id))
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find("\\x") {
        out.push_str(&rest[..at]);
        let hex = rest.get(at + 2..at + 4);
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(b) if b.is_ascii() => {
                out.push(char::from(b));
                rest = &rest[at + 4..];
            }
            _ => {
                out.push_str("\\x");
                rest = &rest[at + 2..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// `com.example.Editor` becomes `editor`, so that an app started from a menu and the same program
/// started from a shell land in one group.
fn friendly(id: &str) -> String {
    let id = id.strip_suffix(".desktop").unwrap_or(id);
    let name = id
        .rsplit('.')
        .find(|p| {
            !matches!(
                *p,
                "" | "desktop" | "Desktop" | "app" | "App" | "client" | "Client"
            )
        })
        .unwrap_or(id)
        .to_lowercase();
    match name.as_str() {
        "vscode" => "code".into(),
        "google-chrome" => "chrome".into(),
        _ => name,
    }
}

/// File name of the executable, or the kernel's short name when it is unreadable or useless.
pub fn program<'a>(comm: &'a str, exe: Option<&'a str>) -> &'a str {
    let Some(exe) = exe else { return comm };
    let exe = exe.strip_suffix(" (deleted)").unwrap_or(exe);
    let file = exe.rsplit('/').next().unwrap_or(exe);
    // Some programs install themselves as `versions/1.2.3`.
    let is_version = file.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    if is_version { comm } else { file }
}

pub fn is_interpreter(program: &str) -> bool {
    interpreter(program).is_some()
}

fn interpreter(program: &str) -> Option<&'static str> {
    let base = program.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    [
        "node", "python", "java", "ruby", "perl", "php", "deno", "bun",
    ]
    .into_iter()
    .find(|i| *i == base)
}

/// Tells programs run by the same interpreter apart, such as `node: vite` and `python: http.server`.
pub fn from_command_line(program: &str, args: &[&str]) -> String {
    let Some(lang) = interpreter(program) else {
        return program.to_owned();
    };
    let Some((first, rest)) = args.split_first() else {
        return lang.to_owned();
    };
    // Programs can replace their whole command line with a title, such as `npm exec thing`.
    let first = first.split(' ').next().unwrap_or(first);
    let name = if interpreter(file_name(first)).is_none() {
        Some(file_name(first).to_owned())
    } else if lang == "java" {
        java_target(rest)
    } else {
        script_target(lang, rest)
    };
    match name {
        Some(n) if !n.is_empty() => format!("{lang}: {n}"),
        _ => lang.to_owned(),
    }
}

fn file_name(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
}

fn script_target(lang: &str, args: &[&str]) -> Option<String> {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match (lang, *arg) {
            ("python", "-m") => return args.next().map(|m| (*m).to_owned()),
            (
                "node" | "bun",
                "-r" | "--require" | "--import" | "--loader" | "-C" | "--conditions",
            )
            | ("python", "-W" | "-X")
            | ("ruby" | "perl", "-I")
            | ("php", "-d" | "-c") => {
                args.next();
            }
            ("deno" | "bun", "run" | "x") => {}
            (_, a) if holds_code(lang, a) => return None,
            (_, a) if a.starts_with('-') => {}
            (_, script) => return Some(script_name(script)),
        }
    }
    None
}

/// Whether the program text itself follows (or standard input holds it), as in `perl -lane '...'`.
/// It can contain secrets, so when in doubt the answer is yes and only the script name is lost.
fn holds_code(lang: &str, arg: &str) -> bool {
    if matches!(arg, "-" | "--eval" | "--print" | "--run") {
        return true;
    }
    let letters: &[char] = match lang {
        "python" => &['c'],
        "php" => &['r', 'B', 'R', 'E'],
        "ruby" | "perl" => &['e', 'E'],
        _ => &['e', 'p'],
    };
    arg.starts_with('-') && !arg.starts_with("--") && arg.contains(letters)
}

fn script_name(script: &str) -> String {
    if let Some((_, inside)) = script.rsplit_once("node_modules/") {
        let mut parts = inside.split('/');
        let package = parts.next().unwrap_or(inside);
        if package.starts_with('@')
            && let Some(name) = parts.next()
        {
            return format!("{package}/{name}");
        }
        if package != ".bin" {
            return package.to_owned();
        }
    }
    const GENERIC: [&str; 17] = [
        "index", "main", "__main__", "cli", "server", "app", "start", "run", "manage", "dist",
        "build", "bin", "src", "lib", "out", "scripts", ".",
    ];
    let stem = |part: &str| {
        part.rsplit_once('.')
            .map_or(part, |p| if p.0.is_empty() { part } else { p.0 })
            .to_owned()
    };
    script
        .rsplit('/')
        .filter(|p| !p.is_empty())
        .map(stem)
        .find(|s| !GENERIC.contains(&s.as_str()))
        .unwrap_or_else(|| stem(file_name(script)))
}

fn java_target(args: &[&str]) -> Option<String> {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match *arg {
            "-jar" => {
                let jar = file_name(args.next()?);
                return Some(jar.strip_suffix(".jar").unwrap_or(jar).to_owned());
            }
            "-m" | "--module" => return args.next().map(|m| main_class(m)),
            "-cp" | "-classpath" | "--class-path" | "-p" | "--module-path" | "--add-modules"
            | "--add-opens" | "--add-exports" => {
                args.next();
            }
            a if a.starts_with('-') || a.starts_with('@') => {}
            a => return Some(main_class(a)),
        }
    }
    None
}

fn main_class(name: &str) -> String {
    name.rsplit(['.', '/']).next().unwrap_or(name).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cgroups_that_name_an_app() {
        let base = "0::/user.slice/user-1.slice/user@1.service/app.slice";
        for (unit, app) in [
            ("app-com.example.Paint-1234.scope", "paint"),
            ("app-flatpak-org.example.Notes-99.scope", "notes"),
            (r"app-gnome-super\x2deditor-12.scope", "super-editor"),
            (r"app-org.example.my\x2dtool@autostart.service", "my-tool"),
            (r"app-dbus\x2d:1.2\x2dorg.example.Clock@0.service", "clock"),
            ("app-org.example.Terminal.slice/tab-1.scope", "terminal"),
            ("snap.reader.reader-0a1b-22.scope", "reader"),
            ("app-org.example.chat.desktop-5.scope", "chat"),
            ("app-com.microsoft.VSCode-7.scope", "code"),
        ] {
            assert_eq!(
                from_cgroup(&format!("{base}/{unit}\n")).as_deref(),
                Some(app),
                "{unit}"
            );
        }
    }

    #[test]
    fn cgroups_that_do_not() {
        for path in [
            "0::/",
            "0::/system.slice/thing.service",
            "0::/user.slice/user-1.slice/user@1.service/session.slice/tmux-spawn-1-2.scope",
            "0::/user.slice/user-1.slice/user@1.service/session.slice/org.gnome.Shell@x.service",
            "0::/user.slice/user-1.slice/session-2.scope",
            "0::/app.slice/app-org.example.Terminal.slice/vte-spawn-1-2.scope",
            "0::/app.slice/app-org.example.Terminal.slice/tmux-spawn-1-2.scope",
            "",
        ] {
            assert_eq!(from_cgroup(path), None, "{path}");
        }
    }

    #[test]
    fn program_names() {
        assert_eq!(program("tool", Some("/opt/tool/tool (deleted)")), "tool");
        assert_eq!(
            program("a-very-long-nam", Some("/usr/bin/a-very-long-name")),
            "a-very-long-name"
        );
        assert_eq!(program("helper", Some("/x/versions/2.1.90")), "helper");
        assert_eq!(program("rootd", None), "rootd");
        assert_eq!(program("Web (x) y", None), "Web (x) y");
    }

    #[test]
    fn interpreters() {
        for (prog, args, app) in [
            (
                "node",
                &["node", "/w/node_modules/vite/bin/vite.js"][..],
                "node: vite",
            ),
            (
                "node",
                &["node", "/w/node_modules/@acme/kit/cli.js", "x"],
                "node: @acme/kit",
            ),
            ("node", &["node", "/w/node_modules/.bin/lint"], "node: lint"),
            (
                "node",
                &["/usr/bin/node", "-r", "hook", "/w/shop/dist/index.js"],
                "node: shop",
            ),
            ("node", &["node", "--inspect", "job.mjs"], "node: job"),
            ("node", &["node", "-e", "secret()"], "node"),
            ("node", &["npm exec thing --token=1"], "node: npm"),
            ("node", &["node"], "node"),
            (
                "python3.12",
                &["python3", "-m", "http.server"],
                "python: http.server",
            ),
            (
                "python3.12",
                &["python3", "-u", "/srv/bot/main.py"],
                "python: bot",
            ),
            (
                "python3",
                &["/usr/bin/python3", "/usr/bin/some-applet"],
                "python: some-applet",
            ),
            ("python3", &["python3", "-c", "import x"], "python"),
            (
                "java",
                &["java", "-Xmx1g", "-cp", "/a:/b", "org.example.Main"],
                "java: Main",
            ),
            (
                "java",
                &["java", "-jar", "/x/ci-tool.jar", "--p"],
                "java: ci-tool",
            ),
            ("bash", &["bash", "/x/y.sh"], "bash"),
            ("node", &[], "node"),
        ] {
            assert_eq!(from_command_line(prog, args), app, "{args:?}");
        }
    }

    #[test]
    fn program_text_is_never_a_name() {
        for args in [
            &["python3", "-uc", "SECRET"][..],
            &["python3", "-Ic", "SECRET"],
            &["perl", "-pe", "SECRET"],
            &["perl", "-lane", "SECRET", "file"],
            &["perl", "-E", "SECRET"],
            &["ruby", "-ne", "SECRET"],
            &["node", "-pe", "SECRET"],
            &["node", "--eval", "SECRET"],
            &["node", "--eval=SECRET"],
            &["bun", "-e", "SECRET"],
            &["php", "-r", "SECRET"],
            &["php", "-d", "key=SECRET", "-r", "SECRET"],
        ] {
            let lang = args[0].trim_end_matches('3');
            assert_eq!(from_command_line(args[0], args), lang, "{args:?}");
        }
        assert_eq!(
            from_command_line("php", &["php", "-d", "a=SECRET", "/srv/shop.php"]),
            "php: shop"
        );
    }
}
