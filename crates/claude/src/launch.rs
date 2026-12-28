//! How a running chat can be opened again just as it was.

use std::fs;

use deskroost_proto::ChatId;

/// Options that only choose the chat, which its id does from now on. Claude Code itself goes on with the model of the chat.
const CHOOSE: &[&str] = &["--resume", "-r", "--session-id", "--from-pr", "--model"];
const CHOOSE_ALONE: &[&str] = &["--continue", "-c", "--fork-session"];
/// Read off the screen instead: the user may have changed it since.
const MODE: &str = "--permission-mode";
const SKIP: &str = "--dangerously-skip-permissions";
const WITH_VALUE: &[&str] = &[
    "--add-dir",
    "--agent",
    "--agents",
    "--allowedTools",
    "--allowed-tools",
    "--append-system-prompt",
    "--autocompact",
    "--betas",
    "--debug-file",
    "--disallowedTools",
    "--disallowed-tools",
    "--effort",
    "--fallback-model",
    "--mcp-config",
    "--plugin-dir",
    "--plugin-url",
    "--setting-sources",
    "--settings",
    "--system-prompt",
    "--tools",
];
/// Of those above, the ones that take all words up to the next option.
const WITH_MANY: &[&str] = &[
    "--add-dir",
    "--allowedTools",
    "--allowed-tools",
    "--betas",
    "--disallowedTools",
    "--disallowed-tools",
    "--mcp-config",
    "--tools",
];
const ALONE: &[&str] = &[
    "--allow-dangerously-skip-permissions",
    "--ax-screen-reader",
    "--bare",
    "--brief",
    "--chrome",
    SKIP,
    "--disable-slash-commands",
    "--ide",
    "--no-chrome",
    "--restricted",
    "--safe-mode",
    "--strict-mcp-config",
    "--verbose",
];

const UNKNOWN: &str = "it was started with options that DeskRoost does not know";

/// The options to keep. A first message among them was sent long ago.
fn kept(args: &[String]) -> Result<Vec<&str>, &'static str> {
    let mut out = Vec::new();
    let mut args = args.iter().map(String::as_str).peekable();
    while let Some(arg) = args.next() {
        if arg == "--" {
            break;
        }
        if !arg.starts_with('-') {
            continue;
        }
        let (name, joined) = match arg.split_once('=') {
            Some((name, _)) => (name, true),
            None => (arg, false),
        };
        let choose = name == MODE || CHOOSE.contains(&name);
        if choose || WITH_VALUE.contains(&name) {
            if !choose {
                out.push(arg);
            }
            let mut left = match (joined, WITH_MANY.contains(&name)) {
                (true, _) => 0,
                (_, true) => usize::MAX,
                _ => 1,
            };
            // A text may start with a dash, but then Claude Code itself wants it joined with `=`.
            while left > 0
                && let Some(value) = args.next_if(|v| !v.starts_with('-'))
            {
                if !choose {
                    out.push(value);
                }
                left -= 1;
            }
        } else if ALONE.contains(&arg) {
            out.push(arg);
        } else if !CHOOSE_ALONE.contains(&arg) {
            return Err(UNKNOWN);
        }
    }
    Ok(out)
}

/// The line for the shell that opens the chat again.
pub(crate) fn command(
    args: &[String],
    chat: &ChatId,
    mode: Option<&str>,
) -> Result<String, &'static str> {
    let (program, rest) = args.split_first().ok_or(UNKNOWN)?;
    let mut words = vec![if program.starts_with('/') {
        program
    } else {
        "claude"
    }];
    words.extend(kept(rest)?);
    if mode.is_some_and(|m| m != "bypassPermissions") {
        // It would win over the mode. This one only leaves the choice.
        for w in words.iter_mut().filter(|w| **w == SKIP) {
            *w = "--allow-dangerously-skip-permissions";
        }
    }
    if let Some(mode) = mode {
        words.extend([MODE, mode]);
    }
    words.extend(["--resume", &chat.0]);
    let words: Vec<String> = words.into_iter().map(quoted).collect::<Result<_, _>>()?;
    Ok(words.join(" "))
}

/// The line that opens a chat in the background again. `viewer` is the command line of the program that showed it.
pub(crate) fn attach(viewer: &[String], job: &str) -> Result<String, &'static str> {
    let program = viewer.first().filter(|p| p.starts_with('/'));
    let program = quoted(program.map_or("claude", String::as_str))?;
    Ok(format!("{program} attach {}", quoted(job)?))
}

/// For bash, zsh and fish alike. Only fish gives a backslash a meaning between single quotes.
pub fn quoted(word: &str) -> Result<String, &'static str> {
    if word.contains(|c: char| c == '\\' || c.is_control()) {
        return Err(UNKNOWN);
    }
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:,@%+=".contains(c);
    if !word.is_empty() && word.chars().all(plain) {
        return Ok(word.to_owned());
    }
    Ok(format!("'{}'", word.replace('\'', r"'\''")))
}

/// Settings that only this Claude Code got, not the shell it was typed into, would be lost. The names stay out of messages and
/// logs, and so do the values.
pub(crate) fn same_settings(pid: u32, shell: u32) -> bool {
    let of = |pid: u32| {
        let raw = fs::read(format!("/proc/{pid}/environ")).ok()?;
        let ours = |v: &&[u8]| v.starts_with(b"ANTHROPIC_") || v.starts_with(b"CLAUDE_");
        let mut all: Vec<Vec<u8>> = raw
            .split(|b| *b == 0)
            .filter(ours)
            .map(<[u8]>::to_vec)
            .collect();
        all.sort();
        Some(all)
    };
    matches!((of(pid), of(shell)), (Some(a), Some(b)) if a == b)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn line(args: &[&str], mode: Option<&str>) -> Result<String, &'static str> {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        command(&args, &ChatId("new-id".into()), mode)
    }

    #[test]
    fn a_chat_is_opened_again_as_it_was() {
        for (args, wanted) in [
            (&["claude"][..], "claude --resume new-id"),
            (
                &["claude", "--resume", "old", "--model", "opus"],
                "claude --resume new-id",
            ),
            (
                &["/home/a/.local/bin/claude", "-c"],
                "/home/a/.local/bin/claude --resume new-id",
            ),
            (
                &["claude", "fix the bug in it's file"],
                "claude --resume new-id",
            ),
            (
                &[
                    "claude",
                    "--dangerously-skip-permissions",
                    "--effort",
                    "high",
                    "do it",
                ],
                "claude --dangerously-skip-permissions --effort high --resume new-id",
            ),
            (
                &[
                    "claude",
                    "--add-dir",
                    "/a b",
                    "/c",
                    "--resume=old",
                    "--fork-session",
                ],
                "claude --add-dir '/a b' /c --resume new-id",
            ),
            (
                &["claude", "--append-system-prompt", "it's $HOME", "--", "-x"],
                r"claude --append-system-prompt 'it'\''s $HOME' --resume new-id",
            ),
        ] {
            assert_eq!(line(args, None).unwrap(), wanted);
        }
    }

    #[test]
    fn the_mode_is_the_one_of_now() {
        let args = ["claude", "--permission-mode", "auto", "--resume", "old"];
        let wanted = "claude --permission-mode plan --resume new-id";
        assert_eq!(line(&args, Some("plan")).unwrap(), wanted);
        // Else a chat that only plans would come back with all permissions.
        let args = ["claude", "--dangerously-skip-permissions"];
        let wanted =
            "claude --allow-dangerously-skip-permissions --permission-mode plan --resume new-id";
        assert_eq!(line(&args, Some("plan")).unwrap(), wanted);
        let wanted = "claude --dangerously-skip-permissions --permission-mode bypassPermissions --resume new-id";
        assert_eq!(line(&args, Some("bypassPermissions")).unwrap(), wanted);
    }

    #[test]
    fn what_cannot_be_repeated_is_left_alone() {
        assert!(line(&["claude", "--worktree", "x"], None).is_err());
        assert!(line(&["claude", "--some-new-option"], None).is_err());
        assert!(line(&["claude", "--settings", r"C:\x"], None).is_err());
        assert!(line(&["claude", "--system-prompt", "two\nlines"], None).is_err());
    }
}
