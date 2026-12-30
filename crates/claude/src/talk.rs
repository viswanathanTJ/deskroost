//! Reads a chat from the file Claude Code keeps of it. That format is not documented, so anything
//! unexpected is left out.
//!
//! Such a file can have hundreds of megabytes, so it is read from its end and only as far as needed.

use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use deskroost_proto::talk::{
    Command, Earlier, From, Item, More, Page, Place, Recent, Screen, Status, What,
};
use deskroost_proto::{ChatId, Millis};
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

const CHUNK: u64 = 256 << 10;
/// A page ends after this many entries or bytes of text.
const PAGE_ITEMS: usize = 80;
const PAGE_BYTES: usize = 200 << 10;
/// How far to look for the entry a chat went back to.
pub(crate) const BACK: u64 = 64 << 20;
/// More than this at once is read as a new page instead.
const MORE: u64 = 8 << 20;
/// Characters kept of one long text inside a tool call or its result.
const LONG: usize = 6000;

const AGENTS: &str = "subagents";

/// `CHAT`, or `CHAT/AGENT` for an agent that the chat started.
pub fn file<'a>(profiles: impl Iterator<Item = &'a Path>, chat: &ChatId) -> Option<PathBuf> {
    let plain = |s: &str| {
        let ok = |c: char| c.is_ascii_alphanumeric() || c == '-';
        !s.is_empty() && s.chars().all(ok)
    };
    let name = match chat.0.split_once('/') {
        Some((chat, agent)) if plain(chat) && plain(agent) => {
            format!("{chat}/{AGENTS}/{agent}.jsonl")
        }
        None if plain(&chat.0) => format!("{}.jsonl", chat.0),
        _ => return None,
    };
    profiles
        .filter_map(|p| fs::read_dir(p.join("projects")).ok())
        .flatten()
        .flatten()
        .map(|folder| folder.path().join(&name))
        .filter_map(|p| Some((fs::metadata(&p).ok()?.modified().ok()?, p)))
        .max_by_key(|(changed, _): &(SystemTime, _)| *changed)
        .map(|(_, p)| p)
}

/// How far to look for the folder at the start of a chat.
const START: u64 = 1 << 20;
const RECENT: usize = 40;

/// Folders with a chat, the last used first. Those that are gone or temporary are left out.
pub fn folders<'a>(profiles: impl Iterator<Item = &'a Path>) -> Vec<Recent> {
    let newest = |dir: PathBuf| {
        fs::read_dir(dir)
            .ok()?
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .max()
    };
    let mut chats: Vec<_> = profiles
        .filter_map(|p| fs::read_dir(p.join("projects")).ok())
        .flatten()
        .flatten()
        .filter_map(|project| newest(project.path()))
        .collect();
    chats.sort_by(|a, b| b.cmp(a));
    let mut seen = std::collections::HashSet::new();
    chats
        .into_iter()
        .filter_map(|(at, chat)| {
            let path = started_in(&chat)?;
            let since = at.duration_since(SystemTime::UNIX_EPOCH).ok()?;
            Some(Recent {
                path,
                at: since.as_millis() as i64,
            })
        })
        .filter(|r| !Path::new(&r.path).starts_with(std::env::temp_dir()))
        .filter(|r| Path::new(&r.path).is_dir() && seen.insert(r.path.clone()))
        .take(RECENT)
        .collect()
}

const EARLIER: usize = 100;
const EVERYWHERE: usize = 1000;
/// The names of a chat are written again and again, so the last ones are near its end.
const END: u64 = 256 << 10;

/// Chats of one profile that were started in `folder`, the last used first. With an empty one those
/// of every folder, without the folders that are gone or temporary.
pub fn earlier(profile: &Path, folder: &str) -> Vec<Earlier> {
    let projects = profile.join("projects");
    let all = folder.is_empty();
    // As Claude Code names the folder of a project. Others can have the same name.
    let plain = |c: char| if c.is_ascii_alphanumeric() { c } else { '-' };
    let dirs: Vec<PathBuf> = if all {
        let found = fs::read_dir(projects).into_iter().flatten().flatten();
        found.map(|e| e.path()).collect()
    } else {
        vec![projects.join(folder.chars().map(plain).collect::<String>())]
    };
    let mut chats: Vec<_> = dirs
        .iter()
        .filter_map(|dir| fs::read_dir(dir).ok())
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    chats.sort_by(|a, b| b.cmp(a));
    let mut there = std::collections::HashMap::new();
    let mut usable = |path: &str| {
        *there.entry(path.to_owned()).or_insert_with(|| {
            let path = Path::new(path);
            !path.starts_with(std::env::temp_dir()) && path.is_dir()
        })
    };
    chats
        .into_iter()
        .filter_map(|(at, chat)| {
            let from = started_in(&chat)?;
            if !(if all { usable(&from) } else { from == folder }) {
                return None;
            }
            let since = at.duration_since(SystemTime::UNIX_EPOCH).ok()?;
            let (title, unnamed) = title(&chat)?;
            Some(Earlier {
                id: ChatId(chat.file_stem()?.to_str()?.to_owned()),
                title,
                at: since.as_millis() as i64,
                folder: from,
                unnamed,
            })
        })
        .take(if all { EVERYWHERE } else { EARLIER })
        .collect()
}

/// The name the user gave it, else Claude's, else the last message, and whether it is that.
fn title(chat: &Path) -> Option<(String, bool)> {
    let kinds = ["customTitle", "aiTitle", "lastPrompt"];
    let mut found = [None, None, None];
    for line in tail(chat, END).ok()?.split(|b| *b == b'\n') {
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        for (kind, found) in kinds.iter().zip(&mut found) {
            if let Some(t) = text_at(&v, kind).filter(|t| !t.trim().is_empty()) {
                *found = Some(t.trim().chars().take(200).collect::<String>());
            }
        }
    }
    let [own, claude, last] = found;
    let name = own.or(claude).map(|t| (t, false));
    name.or(last.map(|t| (t, true)))
}

fn tail(path: &Path, most: u64) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let from = file.metadata()?.len().saturating_sub(most);
    file.seek(SeekFrom::Start(from))?;
    let mut text = Vec::new();
    file.take(most).read_to_end(&mut text)?;
    Ok(text)
}

const TYPED: usize = 200;
const HISTORY: u64 = 4 << 20;

/// What the up arrow brings back in Claude Code.
pub fn typed(profile: &Path, chat: &ChatId, cwd: &str) -> Vec<String> {
    let text = tail(&profile.join("history.jsonl"), HISTORY).unwrap_or_default();
    let mut all: Vec<_> = text
        .rsplit(|b| *b == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .filter(|v| text_at(v, "project") == Some(cwd))
        .filter_map(|v| Some((text_at(&v, "sessionId") != Some(&chat.0), written(&v)?)))
        .collect();
    all.sort_by_key(|(other, _)| *other);
    let mut seen = std::collections::HashSet::new();
    all.into_iter()
        .map(|(_, text)| text)
        .filter(|t| seen.insert(t.clone()))
        .take(TYPED)
        .collect()
}

/// Long pasted texts are kept apart. `None` when one of them is gone.
fn written(v: &Value) -> Option<String> {
    let mut text = text_at(v, "display")?.to_owned();
    let pasted = v.get("pastedContents").and_then(Value::as_object);
    while let Some(from) = text.find("[Pasted text #") {
        let to = from + text[from..].find(']')?;
        let number: String = text[from + 14..to]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        let whole = text_at(pasted?.get(&number)?, "content")?;
        if whole.contains("[Pasted text #") {
            return None;
        }
        text.replace_range(from..=to, whole);
    }
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn started_in(chat: &Path) -> Option<String> {
    use std::io::BufRead;
    io::BufReader::new(File::open(chat).ok()?.take(START))
        .split(b'\n')
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_slice::<Value>(&line).ok())
        .find_map(|v| Some(text_at(&v, "cwd")?.to_owned()))
}

/// Whole lines from `end` towards the start, each with its position.
pub(crate) struct Backwards {
    file: File,
    /// Where `held` starts in the file.
    start: u64,
    held: Vec<u8>,
}

impl Backwards {
    pub(crate) fn new(file: File, end: u64) -> Self {
        Self {
            file,
            start: end,
            held: Vec::new(),
        }
    }

    pub(crate) fn next(&mut self) -> io::Result<Option<(u64, Vec<u8>)>> {
        // The last byte held is the end of this line itself.
        let mut unread = self.held.len().saturating_sub(1);
        loop {
            if let Some(i) = self.held[..unread].iter().rposition(|b| *b == b'\n') {
                let line = self.held.split_off(i + 1);
                return Ok(Some((self.start + i as u64 + 1, line)));
            }
            if self.start == 0 {
                let line = std::mem::take(&mut self.held);
                return Ok((!line.is_empty()).then_some((0, line)));
            }
            let size = CHUNK.min(self.start);
            self.start -= size;
            self.file.seek(SeekFrom::Start(self.start))?;
            let mut more = vec![0; size as usize];
            self.file.read_exact(&mut more)?;
            unread = more.len() - usize::from(self.held.is_empty());
            more.append(&mut self.held);
            self.held = more;
        }
    }
}

struct Line {
    /// Written by an agent.
    agent: bool,
    uuid: Option<String>,
    parent: Option<String>,
    /// Written by the person, so it can start another branch.
    prompt: bool,
    items: Vec<Item>,
}

/// Position after the last whole line.
pub(crate) fn whole(file: &mut File) -> io::Result<u64> {
    let len = file.metadata()?.len();
    let mut end = len;
    while end > 0 {
        let size = CHUNK.min(end);
        file.seek(SeekFrom::Start(end - size))?;
        let mut part = vec![0; size as usize];
        file.read_exact(&mut part)?;
        if let Some(i) = part.iter().rposition(|b| *b == b'\n') {
            return Ok(end - size + i as u64 + 1);
        }
        end -= size;
    }
    Ok(0)
}

/// The end of the entry `uuid`, looking back from `from`.
fn end_of(path: &Path, from: u64, uuid: &str) -> io::Result<Option<u64>> {
    let mut lines = Backwards::new(File::open(path)?, from);
    while let Some((at, raw)) = lines.next()? {
        if from - at > BACK {
            break;
        }
        // Reading every line as JSON would take much longer.
        let named = raw.windows(uuid.len()).any(|w| w == uuid.as_bytes());
        if named && line(&raw).is_some_and(|l| l.uuid.as_deref() == Some(uuid)) {
            return Ok(Some(at + raw.len() as u64));
        }
    }
    Ok(None)
}

/// How far back the last prompt is looked for. One that worked alone for hours wrote much since.
const PROMPT_BACK: u64 = 256 << 20;

/// When the user last wrote in a chat, looking from its end back to `from`, and how far it was read.
pub fn last_prompt(path: &Path, from: u64) -> io::Result<(Option<Millis>, u64)> {
    let mut file = File::open(path)?;
    let end = whole(&mut file)?;
    let from = from.max(end.saturating_sub(PROMPT_BACK));
    let mut lines = Backwards::new(file, end);
    while let Some((at, raw)) = lines.next()?.filter(|(at, _)| *at >= from) {
        let has = |part: &str| raw.windows(part.len()).any(|w| w == part.as_bytes());
        // Reading every line as JSON would take much longer. Quotes inside a text are escaped.
        let maybe = if has(r#""type":"user""#) {
            !has(r#""type":"tool_result""#)
        } else {
            has(r#""type":"queued_command""#)
        };
        if let Some(when) = maybe.then(|| prompted(&raw)).flatten() {
            return Ok((Some(when), end));
        }
        if at == from {
            break;
        }
    }
    Ok((None, end))
}

/// `None` for all that only looks like a message of the user, such as news of a background task.
fn prompted(raw: &[u8]) -> Option<Millis> {
    let line = line(raw).filter(|l| !l.agent)?;
    let item = line.items.first()?;
    matches!(item.what, What::User { .. }).then_some(item.at)
}

/// How much of a chat is read for the chat that it is a branch of. The first messages tell.
const ORIGIN: u64 = 32 << 20;

/// The chat that this one was made of with `/branch`.
pub fn branch_of(path: &Path) -> Option<ChatId> {
    use std::io::BufRead;
    let mark = br#""forkedFrom""#;
    io::BufReader::new(File::open(path).ok()?.take(ORIGIN))
        .split(b'\n')
        .map_while(Result::ok)
        // Reading every line as JSON would take much longer.
        .filter(|l| l.windows(mark.len()).any(|w| w == mark))
        .filter_map(|l| serde_json::from_slice::<Value>(&l).ok())
        .find_map(|v| {
            Some(ChatId(
                text_at(v.get("forkedFrom")?, "sessionId")?.to_owned(),
            ))
        })
}

/// What the user or Claude called a chat.
pub fn name(path: &Path) -> Option<String> {
    title(path).filter(|(_, unnamed)| !unnamed).map(|(t, _)| t)
}

/// The chat that a command line such as `claude --resume ID --fork-session` copies.
pub fn origin(cmdline: &[u8]) -> Option<ChatId> {
    let args: Vec<&str> = cmdline
        .split(|b| *b == 0)
        .filter_map(|a| std::str::from_utf8(a).ok())
        .collect();
    args.contains(&"--fork-session").then_some(())?;
    let id = args.iter().enumerate().find_map(|(i, a)| match *a {
        "--resume" | "-r" => args.get(i + 1).copied(),
        a => a.strip_prefix("--resume="),
    })?;
    // Claude Code itself gives the file of the chat.
    let id = id.rsplit('/').next()?.trim_end_matches(".jsonl");
    Some(ChatId(id.to_owned()))
}

pub fn page(path: &Path, before: Option<u64>) -> io::Result<Page> {
    let mut file = File::open(path)?;
    let end = whole(&mut file)?;
    let end = before.map_or(end, |b| b.min(end));
    let mut lines = Backwards::new(file, end);
    let agent = of_agent(path);
    let mut last = None;
    let mut parts: Vec<Vec<Item>> = Vec::new();
    let (mut count, mut size) = (0, 0);
    let mut older = None;
    // The entry the newest prompt so far answers.
    let mut follows: Option<String> = None;
    while let Some((at, raw)) = lines.next()? {
        let Some(l) = line(&raw).filter(|l| l.agent == agent) else {
            continue;
        };
        if let (Some(uuid), Some(parent)) = (&l.uuid, &follows) {
            if uuid != parent
                && let Some(back) = end_of(path, at, parent)?
            {
                // What lies between was left behind when the chat went back.
                follows = None;
                lines = Backwards::new(File::open(path)?, back);
                continue;
            }
            follows = None;
        }
        if l.uuid.is_some() {
            last = last.or_else(|| l.uuid.clone());
        }
        if l.prompt {
            follows = l.parent;
        }
        count += l.items.len();
        size += l.items.iter().map(weight).sum::<usize>();
        parts.push(l.items);
        // A page starts with a message of the person when that is not far.
        let full = count >= PAGE_ITEMS || size >= PAGE_BYTES;
        if full && (l.prompt || count >= PAGE_ITEMS * 3 || size >= PAGE_BYTES * 2) {
            older = (at > 0).then_some(at);
            // Going back across the edge of a page.
            if let (Some(at), Some(parent)) = (older, &follows) {
                older = Some(end_of(path, at, parent)?.unwrap_or(at));
            }
            break;
        }
    }
    parts.reverse();
    Ok(Page {
        items: parts.into_iter().flatten().collect(),
        older,
        next: Place { at: end, last },
    })
}

/// `None` when nothing was added.
pub fn more(path: &Path, after: &Place) -> io::Result<Option<More>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    if len == after.at {
        return Ok(None);
    }
    let again = |next: &Place| {
        Ok(Some(More {
            again: true,
            next: next.clone(),
            ..More::default()
        }))
    };
    if len < after.at || len - after.at > MORE {
        return again(after);
    }
    file.seek(SeekFrom::Start(after.at))?;
    let mut raw = Vec::new();
    file.take(len - after.at).read_to_end(&mut raw)?;
    let Some(end) = raw.iter().rposition(|b| *b == b'\n') else {
        return Ok(None);
    };
    raw.truncate(end + 1);
    let mut next = after.clone();
    next.at += raw.len() as u64;
    let mut items = Vec::new();
    let agent = of_agent(path);
    let lines = raw.split(|b| *b == b'\n').filter_map(line);
    for l in lines.filter(|l| l.agent == agent) {
        let elsewhere = l.prompt && l.parent.is_some() && l.parent != next.last;
        if elsewhere && next.last.is_some() {
            return again(after);
        }
        next.last = l.uuid.or(next.last);
        items.extend(l.items);
    }
    Ok(Some(More {
        items,
        next,
        ..More::default()
    }))
}

fn weight(i: &Item) -> usize {
    match &i.what {
        What::User { text, .. }
        | What::Text { text }
        | What::Thinking { text }
        | What::Result { text, .. }
        | What::Note { text }
        | What::Summary { text } => text.len(),
        What::Tool { input, .. } => input.to_string().len(),
    }
}

pub(crate) fn text_at<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)?.as_str()
}

pub(crate) fn millis(time: &str) -> Option<i64> {
    let t = OffsetDateTime::parse(time, &Rfc3339).ok()?;
    Some((t.unix_timestamp_nanos() / 1_000_000) as i64)
}

/// Older chats have lines of agents between their own.
fn of_agent(path: &Path) -> bool {
    path.parent().is_some_and(|p| p.ends_with(AGENTS))
}

/// Claude Code writes this for itself, after something that needs no answer. The terminal does not show it.
const FILLER: &str = "No response requested.";

fn line(raw: &[u8]) -> Option<Line> {
    let v: Value = serde_json::from_slice(raw).ok()?;
    let yes = |key: &str| v.get(key).and_then(Value::as_bool) == Some(true);
    let agent = yes("isSidechain");
    let uuid = text_at(&v, "uuid").map(str::to_owned);
    let at = text_at(&v, "timestamp").and_then(millis).unwrap_or(0);
    let origin = v.pointer("/origin/kind").and_then(Value::as_str);
    let mut found = Vec::new();
    let mut prompt = false;
    match text_at(&v, "type")? {
        "user" => {
            let content = v.pointer("/message/content")?;
            let results: Vec<&Value> = blocks(content, "tool_result").collect();
            if yes("isCompactSummary") {
                found.push(What::Summary {
                    text: texts(content),
                });
            } else if !results.is_empty() {
                found.extend(results.into_iter().filter_map(result));
            } else if !yes("isMeta") {
                prompt = true;
                let pictures = blocks(content, "image").count() as u32;
                found.extend(said(&texts(content), pictures, origin));
            }
        }
        "assistant" => {
            // Then what Claude writes between its steps comes as a thought, and a real one is empty.
            let told = text_at(&v, "thinkingDisplay") == Some("updates");
            let by_itself =
                v.pointer("/message/model").and_then(Value::as_str) == Some("<synthetic>");
            for b in v.pointer("/message/content")?.as_array()? {
                let what = match text_at(b, "type") {
                    Some("text") if by_itself && text_at(b, "text") == Some(FILLER) => continue,
                    Some("text") => What::Text {
                        text: text_at(b, "text")?.to_owned(),
                    },
                    // Newer models keep their thoughts to themselves.
                    Some("thinking") => match text_at(b, "thinking").map(str::trim) {
                        None | Some("") => continue,
                        Some(t) if told => What::Text { text: t.to_owned() },
                        Some(t) => What::Thinking { text: t.to_owned() },
                    },
                    Some(kind) if kind.ends_with("_tool_result") => match server_result(b) {
                        Some(r) => r,
                        None => continue,
                    },
                    Some("tool_use" | "server_tool_use") => {
                        let mut input = b.get("input").cloned().unwrap_or_default();
                        shorten(&mut input);
                        What::Tool {
                            call: text_at(b, "id").unwrap_or_default().to_owned(),
                            name: text_at(b, "name").unwrap_or_default().to_owned(),
                            input,
                        }
                    }
                    _ => continue,
                };
                found.push(what);
            }
        }
        // Sent while Claude was working.
        "attachment" => {
            let a = v.get("attachment")?;
            if text_at(a, "type") == Some("queued_command") {
                let origin = a.pointer("/origin/kind").and_then(Value::as_str);
                let words = a.get("prompt")?;
                let pictures = blocks(words, "image").count() as u32;
                found.extend(said(&texts(words), pictures, origin));
            }
        }
        "system" => match text_at(&v, "subtype") {
            Some("compact_boundary") => found.push(note("Claude shortened the chat")),
            Some("local_command") => {
                found.extend(said(text_at(&v, "content").unwrap_or_default(), 0, None));
            }
            // What Claude Code itself tells in the terminal.
            Some(
                kind @ ("informational"
                | "model_refusal_fallback"
                | "permission_retry"
                | "scheduled_task_fire"
                | "away_summary"),
            ) if !yes("isMeta") => {
                let text = no_colours(text_at(&v, "content").unwrap_or_default());
                let recap = if kind == "away_summary" {
                    "Recap: "
                } else {
                    ""
                };
                if !text.trim().is_empty() {
                    found.push(note(format!("{recap}{}", cut(text.trim()))));
                }
            }
            _ => {}
        },
        _ => {}
    }
    let id = uuid.clone().unwrap_or_default();
    let items = found
        .into_iter()
        .enumerate()
        .map(|(n, what)| Item {
            id: format!("{id}.{n}"),
            at,
            what,
        })
        .collect();
    Some(Line {
        agent,
        uuid,
        parent: text_at(&v, "parentUuid").map(str::to_owned),
        prompt,
        items,
    })
}

pub(crate) fn blocks<'a>(content: &'a Value, kind: &'a str) -> impl Iterator<Item = &'a Value> {
    let all = content.as_array().map_or(&[][..], Vec::as_slice);
    all.iter().filter(move |b| text_at(b, "type") == Some(kind))
}

fn texts(content: &Value) -> String {
    if let Some(s) = content.as_str() {
        return s.to_owned();
    }
    let all: Vec<&str> = blocks(content, "text")
        .filter_map(|b| text_at(b, "text"))
        .filter(|t| !t.trim_start().starts_with("<system-reminder>"))
        .collect();
    all.join("\n")
}

fn result(b: &Value) -> Option<What> {
    let content = b.get("content");
    let pictures = content.map_or(0, |c| blocks(c, "image").count());
    let mut text = cut(&no_colours(&content.map(texts).unwrap_or_default()));
    if pictures > 0 {
        text.push_str(if text.is_empty() { "" } else { "\n" });
        text.push_str("[picture]");
    }
    Some(What::Result {
        call: text_at(b, "tool_use_id")?.to_owned(),
        text,
        error: b.get("is_error").and_then(Value::as_bool) == Some(true),
    })
}

/// Of a tool that ran at Anthropic, such as a web search. Some answers only Claude can read.
fn server_result(b: &Value) -> Option<What> {
    let content = b.get("content")?;
    let text = match content.as_array() {
        Some(pages) => {
            let page = |p: &Value| {
                let title = text_at(p, "title").unwrap_or_default();
                Some(format!("{title} {}", text_at(p, "url")?).trim().to_owned())
            };
            pages.iter().filter_map(page).collect::<Vec<_>>().join("\n")
        }
        None => text_at(content, "text")
            .or_else(|| text_at(content, "error_code"))
            .unwrap_or_default()
            .to_owned(),
    };
    Some(What::Result {
        call: text_at(b, "tool_use_id")?.to_owned(),
        text: cut(&text),
        error: text_at(content, "type").is_some_and(|t| t.ends_with("_error")),
    })
}

fn note(text: impl Into<String>) -> What {
    What::Note { text: text.into() }
}

fn between<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(&format!("<{tag}>"))?;
    let (inner, _) = rest.split_once(&format!("</{tag}>"))?;
    Some(inner.trim())
}

/// Claude Code puts `<pasted_content id="11b5">` and `</pasted_content id="11b5">` around a longer
/// text that was pasted, which is also how DeskRoost writes. The user never sees them there.
fn without_paste_marks(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("<pasted_content id=\"") {
        let (before, from) = rest.split_at(at);
        let pasted = from.split_once('>').and_then(|(open, inner)| {
            // The id is made up for each paste, so the same words inside it end nothing.
            let close = format!("</{}>", open.strip_prefix('<')?);
            inner.split_once(close.as_str())
        });
        let Some((pasted, after)) = pasted else {
            break;
        };
        out.push_str(before);
        let pasted = pasted.strip_prefix('\n').unwrap_or(pasted);
        out.push_str(pasted.strip_suffix('\n').unwrap_or(pasted));
        rest = after;
    }
    out.push_str(rest);
    out.trim().to_owned()
}

/// What stands in the place of a message, which is not always one.
fn said(text: &str, pictures: u32, origin: Option<&str>) -> Option<What> {
    let text = text.trim();
    let user = |text: String| {
        let text = without_paste_marks(&text);
        Some(What::User { text, pictures })
    };
    if let Some(name) = between(text, "command-name") {
        let args = between(text, "command-args").unwrap_or_default();
        return user(format!("{name} {args}").trim().to_owned());
    }
    let printed: Vec<&str> = [
        "local-command-stdout",
        "local-command-stderr",
        "bash-stdout",
        "bash-stderr",
    ]
    .iter()
    .filter_map(|tag| between(text, tag))
    .collect();
    if !printed.is_empty() {
        let out = no_colours(&printed.join("\n"));
        return (!out.trim().is_empty()).then(|| note(cut(out.trim())));
    }
    if let Some(run) = between(text, "bash-input") {
        return user(format!("! {run}"));
    }
    if text.starts_with("<task-notification>") {
        let what = between(text, "summary").unwrap_or("A background task has news");
        return Some(note(what));
    }
    if let Some(stopped) = text.strip_prefix("[Request interrupted by user") {
        let tool = stopped.contains("tool use");
        return Some(note(if tool {
            "You said no"
        } else {
            "You stopped Claude"
        }));
    }
    if origin.is_some_and(|o| o != "human") {
        let from = if origin == Some("peer") {
            "another agent"
        } else {
            "a program"
        };
        return Some(note(format!("Message from {from}\n{}", cut(text))));
    }
    if text.is_empty() && pictures == 0 {
        return None;
    }
    user(text.to_owned())
}

/// What the user wrote, of an entry that waits. `None` for what other programs and agents put there.
pub(crate) fn waiting_text(content: &str) -> Option<String> {
    let tag = content.trim_start().strip_prefix('<').unwrap_or_default();
    let tag = tag.split([' ', '>', '\n']).next().unwrap_or_default();
    if ["-message", "-notification"]
        .iter()
        .any(|e| tag.ends_with(e))
    {
        return None;
    }
    match said(content, 0, None)? {
        What::User { text, .. } => Some(text).filter(|t| !t.is_empty()),
        _ => None,
    }
}

/// The start and the end, where the important things are.
fn cut(text: &str) -> String {
    let count = text.chars().count();
    if count <= LONG {
        return text.to_owned();
    }
    let tail = LONG / 4;
    let head: String = text.chars().take(LONG - tail).collect();
    let end: String = text.chars().skip(count - tail).collect();
    format!("{head}\n… {} characters left out …\n{end}", count - LONG)
}

fn shorten(v: &mut Value) {
    match v {
        Value::String(s) => *s = cut(s),
        Value::Array(all) => all.iter_mut().for_each(shorten),
        Value::Object(all) => all.values_mut().for_each(shorten),
        _ => {}
    }
}

fn no_colours(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
        } else if chars.next_if_eq(&'[').is_some() {
            while chars
                .next()
                .is_some_and(|c| !('\x40'..='\x7e').contains(&c))
            {}
        }
    }
    out
}

/// Whether the chat wants to go on by itself later. Claude Code keeps such plans only while it runs. `since`: when it was started.
pub fn planned(path: &Path, since: Millis, now: Millis) -> io::Result<bool> {
    let mut file = File::open(path)?;
    let end = whole(&mut file)?;
    let from = end.saturating_sub(PROMPT_BACK);
    let mut lines = Backwards::new(file, end);
    let (mut wake, mut crons) = (None, 0);
    while let Some((at, raw)) = lines.next()?.filter(|(at, _)| *at >= from) {
        let has = |part: &str| raw.windows(part.len()).any(|w| w == part.as_bytes());
        if has(r#""type":"assistant""#)
            && (has(r#""name":"ScheduleWakeup""#) || has(r#""name":"Cron"#))
            && let Some(line) = line(&raw).filter(|l| !l.agent)
        {
            for item in line.items.iter().filter(|i| i.at >= since) {
                match &item.what {
                    What::Tool { name, input, .. } if name == "ScheduleWakeup" => {
                        let delay = input.get("delaySeconds").and_then(Value::as_f64);
                        let ends = input.get("stop").and_then(Value::as_bool) == Some(true);
                        let at = item.at + (delay.unwrap_or_default() * 1000.0) as Millis;
                        // Only the last one counts.
                        wake.get_or_insert(!ends && at > now);
                    }
                    What::Tool { name, .. } if name == "CronCreate" => crons += 1,
                    What::Tool { name, .. } if name == "CronDelete" => crons -= 1,
                    _ => {}
                }
            }
        }
        if at == from || time_in(&raw).is_some_and(|t| t < since) {
            break;
        }
    }
    Ok(wake == Some(true) || crons > 0)
}

/// The time of an entry, without reading all of it.
fn time_in(raw: &[u8]) -> Option<Millis> {
    let key = br#""timestamp":""#;
    let at = raw.windows(key.len()).position(|w| w == key)? + key.len();
    let text = std::str::from_utf8(raw.get(at..)?.split(|b| *b == b'"').next()?).ok()?;
    let time = OffsetDateTime::parse(text, &Rfc3339);
    Some(time.ok()?.unix_timestamp() * 1000)
}

// ---------------------------------------------------------------- screen

/// The input line of Claude Code, once it can take a message.
#[derive(Debug, PartialEq, Eq)]
pub struct InputLine {
    /// Something was typed and not sent.
    pub written: bool,
    /// For `--permission-mode`. `None` when the screen does not tell.
    pub mode: Option<&'static str>,
}

/// `None` while a question or something else stands in its place.
pub fn input_line(text: &str) -> Option<InputLine> {
    let lines: Vec<&str> = text.trim_end().lines().collect();
    let plain: Vec<String> = lines.iter().map(|l| no_colours(l)).collect();
    let (top, bottom) = input_box(&plain)?;
    let typed: String = lines[top + 1..bottom]
        .iter()
        .map(|l| typed_part(l))
        .collect();
    let typed = typed.trim_start().trim_start_matches(['❯', '>', '!']);
    let foot = plain.get(bottom + 1..)?;
    let on = |mode: &str| foot.iter().any(|l| l.contains(&format!("{mode} on")));
    let mode = if on("plan mode") {
        "plan"
    } else if on("accept edits") {
        "acceptEdits"
    } else if on("auto mode") {
        "auto"
    } else if on("bypass permissions") {
        "bypassPermissions"
    } else if on("manual mode") || foot.iter().any(|l| l.contains("? for shortcuts")) {
        "manual"
    } else {
        let written = !typed.trim().is_empty();
        return Some(InputLine {
            written,
            mode: None,
        });
    };
    Some(InputLine {
        written: !typed.trim().is_empty(),
        mode: Some(mode),
    })
}

/// Without what is dim, such as a proposal, and without the cursor, which may stand on its first letter.
fn typed_part(text: &str) -> String {
    let (mut dim, mut cursor) = (false, false);
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            if !dim && !cursor {
                out.push(c);
            }
            continue;
        }
        if chars.next_if_eq(&'[').is_none() {
            continue;
        }
        let mut code = String::new();
        let end = loop {
            match chars.next() {
                Some(c) if ('\x40'..='\x7e').contains(&c) => break Some(c),
                Some(c) => code.push(c),
                None => break None,
            }
        };
        if end != Some('m') {
            continue;
        }
        let mut parts = code.split([';', ':']);
        while let Some(part) = parts.next() {
            match part {
                "" | "0" => (dim, cursor) = (false, false),
                "2" => dim = true,
                "22" => dim = false,
                "7" => cursor = true,
                "27" => cursor = false,
                // A colour, whose numbers mean something else.
                "38" | "48" | "58" => match parts.next() {
                    Some("5") => drop(parts.next()),
                    Some("2") => drop(parts.nth(2)),
                    _ => {}
                },
                _ => {}
            }
        }
    }
    out
}

/// Whether a line across the screen holds the name of the chat. A long one leaves only its last dash.
fn named(line: &str) -> bool {
    line.trim_end().ends_with(" ─")
}

/// The lines above and below the input line.
fn input_box(plain: &[String]) -> Option<(usize, usize)> {
    let full = |l: &str| l.trim_start().starts_with("──────────");
    // A menu has a marked line too, but then a number or name follows.
    let input = |l: &String| l.trim_start().starts_with(['❯', '>', '!']);
    let top =
        |i: &usize| (full(&plain[*i]) || named(&plain[*i])) && plain.get(i + 1).is_some_and(input);
    (0..plain.len()).rev().filter(top).find_map(|top| {
        let below = top + 2..plain.len();
        let bottom = below.into_iter().find(|i| full(&plain[*i]))?;
        Some((top, bottom))
    })
}

/// Reads the parts around the input line from what a terminal shows.
pub fn screen(text: &str, status: Option<Status>) -> Screen {
    let lines: Vec<&str> = text.trim_end().lines().collect();
    let plain: Vec<String> = lines.iter().map(|l| no_colours(l)).collect();
    let kept = |part: &[&str]| -> Vec<String> {
        let mut part = part;
        while let [rest @ .., last] = part
            && no_colours(last).trim().is_empty()
        {
            part = rest;
        }
        while let [first, rest @ ..] = part
            && no_colours(first).trim().is_empty()
        {
            part = rest;
        }
        part.iter().map(|l| l.trim_end().to_owned()).collect()
    };
    let mut out = Screen {
        status,
        stops: true,
        ..Screen::default()
    };
    if let Some((top, bottom)) = input_box(&plain) {
        out.foot = kept(&lines[bottom + 1..]);
        // The block right above, when it tells what goes on or how it ended.
        let told = |l: &String| {
            let mut c = l.chars();
            let Some(mark) = c.next() else { return false };
            c.next() == Some(' ')
                && !mark.is_alphanumeric()
                && !mark.is_whitespace()
                && !"●⏺❯>".contains(mark)
                && (l.contains('…') || "✻✽✶✳✢✺*".contains(mark))
        };
        // Text or a message after it: the block belongs to something older.
        let older = |l: &String| l.starts_with(['●', '⏺', '❯', '>']);
        // Notices stand at the right, in the line that is empty otherwise.
        let notice = top.checked_sub(1).filter(|i| {
            let l = &plain[*i];
            !l.trim().is_empty() && l.starts_with(&" ".repeat(12))
        });
        let from = top.saturating_sub(16);
        let block = (from..top)
            .rev()
            .take_while(|i| !older(&plain[*i]))
            .find(|i| told(&plain[*i]));
        if let Some(i) = block.or(notice) {
            out.work = kept(&lines[i..top]);
        }
    } else {
        out.ask = kept(&lines[question(&plain)]);
    }
    let mut mark = DefaultHasher::new();
    (&out.work, &out.foot, &out.ask).hash(&mut mark);
    format!("{:?}", out.status).hash(&mut mark);
    // JavaScript has no larger whole numbers.
    out.mark = mark.finish() >> 11;
    out
}

/// The agents below the input line. The first row is the chat itself.
#[derive(Debug, Default, PartialEq)]
pub struct Agents {
    pub rows: Vec<Agent>,
    /// Arrows, Enter and `x` belong to the list now, not to the input line.
    pub focused: bool,
    /// `x` would stop the marked one.
    pub stoppable: bool,
    /// Agents out of sight before and after those in `rows`.
    pub above: usize,
    pub below: usize,
}
#[derive(Debug, PartialEq)]
pub struct Agent {
    pub label: String,
    /// Its messages are shown, and it gets what is typed.
    pub here: bool,
    pub marked: bool,
}
impl Agents {
    pub fn total(&self) -> usize {
        self.rows.len() + self.above + self.below
    }
    /// The place in the whole list of a row in sight. The chat itself never scrolls away.
    pub fn place(&self, seen: usize) -> usize {
        if seen == 0 { 0 } else { seen + self.above }
    }
    pub fn marked(&self) -> Option<usize> {
        let seen = self.rows.iter().position(|r| r.marked)?;
        Some(self.place(seen))
    }
    /// The place of the row that was meant. What an agent does changes all the time, so its name is
    /// enough while the list is as long as it was. No name: only the place counts. `None`: it is gone.
    pub fn find(&self, place: usize, label: &str, total: usize) -> Option<usize> {
        let seen = (0..self.rows.len()).find(|i| self.place(*i) == place);
        let name = |l: &str| l.split("  ").next().map(str::to_owned);
        match seen.map(|i| &self.rows[i].label) {
            Some(l) if label.is_empty() || alike(l, label) => return Some(place),
            Some(l) if name(l) == name(label) && self.total() == total => return Some(place),
            // Not in sight yet.
            None if place < self.total() && self.total() == total => return Some(place),
            _ => {}
        }
        let same: Vec<usize> = (0..self.rows.len())
            .filter(|i| alike(&self.rows[*i].label, label))
            .collect();
        match same[..] {
            [one] => Some(self.place(one)),
            _ => None,
        }
    }
}

/// Claude's own view of what runs in the background, in place of a question.
#[derive(Debug, PartialEq)]
pub enum TaskView {
    /// One of them. `stoppable`: `x` would stop it.
    One {
        /// What Claude said it is for, or the command.
        name: String,
        command: String,
        stoppable: bool,
    },
    /// Those that run, the newest first.
    List { rows: Vec<TaskRow>, stoppable: bool },
}
#[derive(Debug, PartialEq)]
pub struct TaskRow {
    pub name: String,
    pub marked: bool,
}

impl TaskView {
    /// Which rows have this name.
    pub fn named(&self, name: &str) -> Vec<usize> {
        match self {
            Self::One {
                name: own, command, ..
            } => {
                let same = same_task(command, name) || same_task(own, name);
                Vec::from_iter(same.then_some(0))
            }
            Self::List { rows, .. } => (0..rows.len())
                .filter(|i| same_task(&rows[*i].name, name))
                .collect(),
        }
    }
}

/// Long names are broken over lines or cut off.
fn same_task(a: &str, b: &str) -> bool {
    let close = |s: &str| s.split_whitespace().collect::<String>();
    let (a, b) = (close(a), close(b));
    let cut = |s: &str| s.trim_end_matches('…').is_empty();
    !cut(&a) && !cut(&b) && alike(&a, &b)
}

pub fn task_view(ask: &[String]) -> Option<TaskView> {
    let plain: Vec<String> = ask.iter().map(|l| no_colours(l)).collect();
    let mut lines: Vec<&str> = plain.iter().map(|l| l.trim()).collect();
    let help = lines.pop().filter(|l| l.contains("esc to close"))?;
    let stoppable = help.contains("x to stop");
    let first = lines.iter().position(|l| !l.is_empty())?;
    let lines = &lines[first..];
    if lines[0] == "Background" && help.contains("to navigate") {
        let row = |l: &&str| {
            let (marked, l) = l
                .strip_prefix('❯')
                .map_or((false, *l), |l| (true, l.trim()));
            let (name, state) = l.strip_prefix("● ")?.rsplit_once("  ")?;
            (state.trim() == "running").then(|| TaskRow {
                name: name.trim().to_owned(),
                marked,
            })
        };
        let rows = lines.iter().filter_map(row).collect();
        return Some(TaskView::List { rows, stoppable });
    }
    // Its name, then what it is, then an empty line and the facts.
    let facts = lines.iter().position(|l| l.starts_with("Status:"))?;
    let [name @ .., _kind, ""] = &lines[..facts] else {
        return None;
    };
    let command = lines[facts..]
        .iter()
        .skip_while(|l| !l.starts_with("Command:"))
        .take_while(|l| !l.is_empty());
    let command: Vec<&str> = command.copied().collect();
    let command = command.join(" ");
    (!name.is_empty()).then(|| TaskView::One {
        name: name.join(" "),
        command: command.trim_start_matches("Command:").trim().to_owned(),
        stoppable,
    })
}

/// Long tasks are cut off at the end, more so when there is less room.
fn alike(a: &str, b: &str) -> bool {
    match (a.strip_suffix('…'), b.strip_suffix('…')) {
        (None, None) => a == b,
        (Some(a), None) => b.starts_with(a),
        (None, Some(b)) => a.starts_with(b),
        (Some(a), Some(b)) => a.starts_with(b) || b.starts_with(a),
    }
}

/// How many agents and background commands are at work. `tasks`: commands that are known otherwise.
/// The page counts the same way for the open chat, see `runningIn`.
pub fn at_work(foot: &[String], tasks: usize) -> usize {
    let agents = agents(foot).total().saturating_sub(1);
    let count = |part: &str| -> Option<usize> {
        let (n, what) = part.trim().split_once(' ')?;
        let n: usize = n.parse().ok()?;
        let what = what.strip_prefix("background ").unwrap_or(what);
        match what.strip_suffix('s').unwrap_or(what) {
            // Claude Code counts agents here too.
            "task" | "agent" => Some(n.saturating_sub(agents)),
            "shell" | "monitor" | "workflow" | "teammate" => Some(n),
            _ => None,
        }
    };
    // The user's own status line stands above the one with the mode.
    let line = foot.iter().rev().map(|l| no_colours(l)).find(|l| {
        let (modes, line) = (["plan mode", "accept edits", "auto mode"], l.as_str());
        let more = ["bypass permissions", "manual mode"];
        let mut all = modes.iter().chain(&more);
        all.any(|m| line.contains(&format!("{m} on")))
    });
    let told: usize = line
        .iter()
        .flat_map(|l| l.split(" · "))
        .filter_map(count)
        .sum();
    agents + told.max(tasks)
}

pub fn agents(foot: &[String]) -> Agents {
    let plain: Vec<String> = foot.iter().map(|l| no_colours(l)).collect();
    let row = |l: &String| {
        let l = l.trim();
        let (marked, l) = l.strip_prefix('❯').map_or((false, l), |l| (true, l.trim()));
        let mut c = l.chars();
        let here = match c.next()? {
            '●' | '⏺' | '◉' => true,
            '○' | '◯' => false,
            _ => return None,
        };
        let rest = c.as_str().strip_prefix(' ')?;
        // Name, task, then time and tokens.
        let parts = rest.split("  ").map(str::trim).filter(|p| !p.is_empty());
        let mut label = parts.take(2).collect::<Vec<_>>().join("  ");
        // A long task leaves one space before the time.
        if let Some(cut) = label.find("… ") {
            label.truncate(cut + '…'.len_utf8());
        }
        Some(Agent {
            label,
            here,
            marked,
        })
    };
    // `↓ 2 more` is a line of its own, `↑ 1 more` stands behind the first row.
    let more = |l: &str, arrow: char| -> Option<usize> {
        let (_, n) = l.trim_end().strip_suffix(" more")?.rsplit_once(arrow)?;
        n.trim().parse().ok()
    };
    let mut end = plain.len();
    while end > 0 && plain[end - 1].trim().is_empty() {
        end -= 1;
    }
    let below = plain[..end]
        .last()
        .filter(|l| l.trim_start().starts_with('↓'))
        .and_then(|l| more(l, '↓'));
    end -= usize::from(below.is_some());
    let mut rows: Vec<Agent> = plain[..end].iter().rev().map_while(row).collect();
    rows.reverse();
    let first = end - rows.len();
    let above = plain.get(first).and_then(|l| more(l, '↑'));
    if above.is_some()
        && let Some(r) = rows.first_mut()
        && let Some((name, _)) = r.label.split_once("  ")
    {
        r.label = name.to_owned();
    }
    let hint = plain[..first]
        .iter()
        .rfind(|l| !l.trim().is_empty())
        .map_or("", String::as_str);
    let has = |what: &[&str]| what.iter().any(|w| hint.contains(w));
    Agents {
        focused: rows.iter().any(|r| r.marked) || has(&["↑/↓ to select", "enter to view"]),
        stoppable: has(&["x to stop"]),
        above: above.unwrap_or(0),
        below: below.unwrap_or(0),
        rows,
    }
}

/// Whether the lines below the input belong to the list of all chats, and not to one of them.
pub fn lists_chats(foot: &[String]) -> bool {
    let of_list = |l: &String| no_colours(l).contains("space to reply");
    foot.iter().any(of_list)
}

/// What stands in the line above the input: the name of the chat, or the task of the agent in view.
pub fn title_above(text: &str) -> Option<String> {
    let plain: Vec<String> = text.lines().map(no_colours).collect();
    let line = plain[input_box(&plain)?.0].trim();
    let name = line.strip_suffix(" ─")?.trim_start_matches('─').trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// The messages of an agent of this chat, by its name and task.
pub fn agent_chat(chat_file: &Path, label: &str) -> Option<ChatId> {
    let (name, task) = label.split_once("  ")?;
    let chat = chat_file.file_stem()?.to_str()?;
    let mut found = Vec::new();
    for entry in fs::read_dir(chat_file.with_extension("").join(AGENTS))
        .ok()?
        .flatten()
    {
        let file = entry.file_name();
        let Some(id) = file.to_str().and_then(|n| n.strip_suffix(".meta.json")) else {
            continue;
        };
        let about = fs::read(entry.path()).ok();
        let Some(v) = about.and_then(|raw| serde_json::from_slice::<Value>(&raw).ok()) else {
            continue;
        };
        if text_at(&v, "agentType") == Some(name)
            && text_at(&v, "description").is_some_and(|d| alike(d, task))
            && let Ok(changed) = entry
                .path()
                .with_file_name(format!("{id}.jsonl"))
                .metadata()
                .and_then(|m| m.modified())
        {
            found.push((changed, id.to_owned()));
        }
    }
    let (_, id) = found.into_iter().max()?;
    Some(ChatId(format!("{chat}/{id}")))
}

/// Where a question or menu stands. It starts with a line across the screen, and a chat with a name
/// has another line below it. Lines inside of it are indented.
fn question(plain: &[String]) -> std::ops::Range<usize> {
    let across = |l: &str| l.starts_with("──────────") || l.starts_with("▔▔▔▔▔▔▔▔▔▔");
    let empty = |from: usize| plain[from..].iter().all(|l| l.trim().is_empty());
    let rule = |i: &usize| across(&plain[*i]) || (named(&plain[*i]) && empty(*i + 1));
    let mut rules: Vec<usize> = (0..plain.len()).filter(rule).collect();
    let end = rules.pop_if(|last| empty(*last + 1)).unwrap_or(plain.len());
    let first = |l: &String| {
        l.trim_start_matches(['❯', '>', ' ', '│'])
            .starts_with("1. ")
    };
    let one = plain[..end].iter().rposition(first);
    // Its start may be cut off in a low window. Then all that is left belongs to it.
    let start = match rules.iter().rfind(|r| one.is_none_or(|one| **r < one)) {
        Some(r) => r + 1,
        None if one.is_some() || end < plain.len() => 0,
        None => end.saturating_sub(24),
    };
    start..end
}

// ---------------------------------------------------------------- commands

pub fn commands(profile: &Path, cwd: &Path) -> Vec<Command> {
    let mut all = Vec::new();
    folder(&cwd.join(".claude"), "", From::Project, &mut all);
    folder(profile, "", From::User, &mut all);
    let plugins = fs::read(profile.join("plugins/installed_plugins.json"))
        .ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok());
    let on = fs::read(profile.join("settings.json"))
        .ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok());
    let plugins = plugins.as_ref().and_then(|p| p.get("plugins")?.as_object());
    for (id, places) in plugins.into_iter().flatten() {
        let enabled = on.as_ref().and_then(|s| s.get("enabledPlugins")?.get(id));
        if enabled.and_then(Value::as_bool) == Some(false) {
            continue;
        }
        let name = id.split('@').next().unwrap_or(id);
        let at = places
            .as_array()
            .and_then(|p| text_at(p.last()?, "installPath"));
        if let Some(at) = at {
            folder(Path::new(at), &format!("{name}:"), From::Plugin, &mut all);
        }
    }
    let mut seen = std::collections::HashSet::new();
    all.retain(|c| seen.insert(c.name.clone()));
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

fn folder(dir: &Path, before: &str, from: From, out: &mut Vec<Command>) {
    let entries = |d: &str| {
        let all = fs::read_dir(dir.join(d)).into_iter().flatten().flatten();
        all.map(|e| e.path()).collect::<Vec<_>>()
    };
    let mut add = |file: &Path, name: Option<&str>| {
        if let (Some(name), Ok(text)) = (name, fs::read_to_string(file)) {
            out.push(Command {
                name: format!("{before}{name}"),
                about: about(&text),
                from,
            });
        }
    };
    for p in entries("skills") {
        add(&p.join("SKILL.md"), p.file_name().and_then(|n| n.to_str()));
    }
    for p in entries("commands") {
        if p.extension().is_some_and(|e| e == "md") {
            add(&p, p.file_stem().and_then(|n| n.to_str()));
        }
    }
}

/// The start of `description` at the top of a skill.
fn about(text: &str) -> String {
    let Some(head) = text
        .strip_prefix("---")
        .and_then(|t| t.split_once("\n---").map(|(h, _)| h))
    else {
        return String::new();
    };
    let mut lines = head.lines();
    let Some(first) = lines.find_map(|l| l.strip_prefix("description:")) else {
        return String::new();
    };
    let mut words = first.trim().to_owned();
    if matches!(words.as_str(), "" | "|" | ">" | "|-" | ">-") {
        let more = lines.take_while(|l| l.starts_with(' ')).map(str::trim);
        words = more.collect::<Vec<_>>().join(" ");
    }
    let words = words.trim_matches(['"', '\'']);
    let short: String = words.chars().take(160).collect();
    if short.len() < words.len() {
        format!("{short}…")
    } else {
        short
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::json;
    use std::io::Write;

    struct Chat(tempfile::NamedTempFile);
    impl Chat {
        fn new() -> Self {
            Self(tempfile::NamedTempFile::new().unwrap())
        }
        fn put(&mut self, uuid: &str, parent: Option<&str>, mut v: Value) {
            v["uuid"] = json!(uuid);
            v["parentUuid"] = json!(parent);
            v["timestamp"] = json!("2026-12-23T10:00:00.5Z");
            writeln!(self.0, "{v}").unwrap();
        }
        fn ask(&mut self, uuid: &str, parent: Option<&str>, text: &str) {
            let v = json!({"type": "user", "message": {"content": text}});
            self.put(uuid, parent, v);
        }
        fn answer(&mut self, uuid: &str, parent: Option<&str>, text: &str) {
            let v = json!({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}});
            self.put(uuid, parent, v);
        }
        fn page(&self, before: Option<u64>) -> Page {
            page(self.0.path(), before).unwrap()
        }
    }
    fn words(items: &[Item]) -> Vec<String> {
        let text = |i: &Item| match &i.what {
            What::User { text, .. } => format!("> {text}"),
            What::Text { text } => text.clone(),
            What::Note { text } => format!("({text})"),
            What::Result { text, .. } => format!("= {text}"),
            other => format!("{other:?}"),
        };
        items.iter().map(text).collect()
    }

    #[test]
    fn a_chat_reads_from_its_end_and_goes_on() {
        let mut c = Chat::new();
        c.ask("a", None, "hello");
        c.answer("b", Some("a"), "hi");
        writeln!(c.0, "not json\n{{\"type\":\"mode\"}}").unwrap();
        let p = c.page(None);
        assert_eq!(words(&p.items), ["> hello", "hi"]);
        assert_eq!((p.older, p.next.last.as_deref()), (None, Some("b")));
        assert_eq!(p.items[0].at % 1000, 500);
        assert_eq!(more(c.0.path(), &p.next).unwrap(), None);
        // Half a line is not read yet.
        write!(c.0, "{{\"type\":").unwrap();
        assert_eq!(more(c.0.path(), &p.next).unwrap(), None);
        assert_eq!(c.page(None).next, p.next);
        writeln!(c.0, "1}}").unwrap();
        c.ask("c", Some("b"), "more");
        let m = more(c.0.path(), &p.next).unwrap().unwrap();
        assert_eq!(
            (words(&m.items), m.again),
            (vec!["> more".to_owned()], false)
        );
        assert_eq!(more(c.0.path(), &m.next).unwrap(), None);
    }

    #[test]
    fn long_chats_come_in_pages_without_gaps() {
        let mut c = Chat::new();
        let mut last: Option<String> = None;
        for n in 0..300 {
            let (q, a) = (format!("q{n}"), format!("a{n}"));
            c.ask(&q, last.as_deref(), &q);
            // Longer than a piece that is read at once.
            c.answer(
                &a,
                Some(&q),
                &format!("{a} {}", "x".repeat(if n == 150 { 600_000 } else { 9 })),
            );
            last = Some(a);
        }
        let (mut all, mut before, mut pages) = (Vec::new(), None, 0);
        loop {
            let p = c.page(before);
            let mut now = words(&p.items);
            now.append(&mut all);
            all = now;
            pages += 1;
            before = p.older;
            if before.is_none() {
                break;
            }
        }
        assert_eq!(all.len(), 600);
        assert_eq!(all[0], "> q0");
        assert!(all[599].starts_with("a299"));
        assert!((6..10).contains(&pages), "{pages}");
    }

    #[test]
    fn what_was_taken_back_is_not_shown() {
        let mut c = Chat::new();
        c.ask("a", None, "one");
        c.answer("b", Some("a"), "first");
        c.ask("c", Some("b"), "wrong way");
        c.answer("d", Some("c"), "lost");
        let before = c.page(None).next;
        c.ask("e", Some("b"), "right way");
        assert!(more(c.0.path(), &before).unwrap().unwrap().again);
        assert_eq!(
            words(&c.page(None).items),
            ["> one", "first", "> right way"]
        );
        // An entry that cannot be found hides nothing.
        c.ask("f", Some("elsewhere"), "go on");
        assert_eq!(c.page(None).items.len(), 4);
    }

    #[test]
    fn everything_that_is_not_a_message() {
        let user = |text: &str| said(text, 0, None).unwrap();
        let mine = |text: &str| What::User {
            text: text.into(),
            pictures: 0,
        };
        assert_eq!(
            user("<command-name>/model</command-name>\n<command-args>opus</command-args>"),
            mine("/model opus")
        );
        assert_eq!(
            user("<local-command-stdout>\x1b[1mSet\x1b[0m</local-command-stdout>"),
            note("Set")
        );
        assert_eq!(
            said("<local-command-stdout></local-command-stdout>", 0, None),
            None
        );
        assert_eq!(
            user("<task-notification><summary>Tests ended</summary></task-notification>"),
            note("Tests ended")
        );
        assert_eq!(
            user("[Request interrupted by user]"),
            note("You stopped Claude")
        );
        assert!(matches!(
            said("do it", 0, Some("peer")),
            Some(What::Note { .. })
        ));

        let mut c = Chat::new();
        c.put(
            "a",
            None,
            json!({"type": "user", "isMeta": true, "message": {"content": "hidden"}}),
        );
        c.put("b", Some("a"), json!({"type": "assistant", "message": {"content": [
            {"type": "thinking", "thinking": ""},
            {"type": "tool_use", "id": "t", "name": "Bash", "input": {"command": "x".repeat(9000)}}]}}));
        c.put("c", Some("b"), json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t", "content": "done"}]}}));
        c.put("d", Some("c"), json!({"type": "attachment", "attachment": {"type": "queued_command", "prompt": "also this", "origin": {"kind": "human"}}}));
        let items = c.page(None).items;
        assert_eq!(items.len(), 3);
        let What::Tool { input, .. } = &items[0].what else {
            panic!()
        };
        assert!(input["command"].as_str().unwrap().len() < 6100);
        assert_eq!(words(&items[1..]), ["= done", "> also this"]);
    }

    #[test]
    fn what_the_terminal_shows_is_not_left_out() {
        let of = |v: Value| words(&line(v.to_string().as_bytes()).unwrap().items);
        let claude = |display: &str, block: Value| {
            of(
                json!({"type": "assistant", "thinkingDisplay": display, "message": {"content": [block]}}),
            )
        };
        let thought = |text: &str| json!({"type": "thinking", "thinking": text});
        // Written between two steps.
        assert_eq!(
            claude("updates", thought("An hour left.\n\n")),
            ["An hour left."]
        );
        assert_eq!(claude("updates", thought("")), [""; 0]);
        let real = json!({"type": "assistant", "message": {"content": [thought("Hm.")]}});
        let real = line(real.to_string().as_bytes()).unwrap().items;
        assert!(matches!(&real[0].what, What::Thinking { text } if text == "Hm."));

        // Tools that run at Anthropic answer in Claude's own entry.
        let answer = |kind: &str, content: Value| {
            let b = json!({"type": kind, "tool_use_id": "s", "content": content});
            let v = json!({"type": "assistant", "message": {"content": [b]}});
            let found = line(v.to_string().as_bytes()).unwrap().items;
            match &found[0].what {
                What::Result { call, text, error } => (call.clone(), text.clone(), *error),
                other => panic!("{other:?}"),
            }
        };
        let is = |text: &str, error| ("s".to_owned(), text.to_owned(), error);
        let hidden = json!({"type": "advisor_redacted_result", "encrypted_content": "Eo"});
        assert_eq!(answer("advisor_tool_result", hidden), is("", false));
        let pages =
            json!([{"type": "web_search_result", "title": "Tea", "url": "https://tea.example"}]);
        assert_eq!(
            answer("web_search_tool_result", pages),
            is("Tea https://tea.example", false)
        );
        let failed = json!({"type": "web_search_tool_result_error", "error_code": "unavailable"});
        assert_eq!(
            answer("web_search_tool_result", failed),
            is("unavailable", true)
        );

        let system = |kind: &str| {
            let v = json!({"type": "system", "subtype": kind, "content": "Usage limit reached"});
            line(v.to_string().as_bytes())
                .unwrap()
                .items
                .into_iter()
                .map(|i| i.what)
                .collect::<Vec<_>>()
        };
        assert_eq!(system("informational"), [note("Usage limit reached")]);
        assert_eq!(system("away_summary"), [note("Recap: Usage limit reached")]);
        assert_eq!(system("turn_duration"), []);

        let ran = |text: &str| said(text, 0, None);
        let both = "<bash-stdout>one</bash-stdout><bash-stderr>two</bash-stderr>";
        assert_eq!(ran(both), Some(note("one\ntwo")));
        let failed = "<bash-stdout></bash-stdout><bash-stderr>no such file</bash-stderr>";
        assert_eq!(ran(failed), Some(note("no such file")));

        // Claude Code writes this for itself.
        let filler = |model: &str| {
            of(
                json!({"type": "assistant", "message": {"model": model, "content": [{"type": "text", "text": "No response requested."}]}}),
            )
        };
        assert_eq!(filler("<synthetic>"), [""; 0]);
        assert_eq!(filler("claude-opus-5-6"), ["No response requested."]);
    }

    #[test]
    fn marks_around_pasted_text_are_left_out() {
        let of = |text: &str| match said(text, 0, Some("human")) {
            Some(What::User { text, .. }) => text,
            other => panic!("{other:?}"),
        };
        let paste = |id: &str, text: &str| {
            format!("<pasted_content id=\"{id}\">\n{text}\n</pasted_content id=\"{id}\">")
        };
        assert_eq!(of(&format!("\n\n{}\n", paste("11b5", "a\n\nb"))), "a\n\nb");
        let two = format!("look: {}\n and {} ok?", paste("1", "x"), paste("2", "y"));
        assert_eq!(of(&two), "look: x\n and y ok?");
        // A pasted text may hold such marks itself.
        let inner = paste("77", "deep");
        assert_eq!(of(&paste("88", &inner)), inner);
        let open = "why does <pasted_content id=\"3\"> stand here?";
        assert_eq!(of(open), open);
        let command = format!(
            "<command-name>/go</command-name><command-args>{}</command-args>",
            paste("5", "now")
        );
        assert_eq!(of(&command), "/go now");
    }

    #[test]
    fn when_the_user_last_wrote() {
        let mut c = Chat::new();
        let put = |c: &mut Chat, minute: u32, mut v: Value| {
            v["timestamp"] = json!(format!("2026-12-23T10:{minute:02}:00Z"));
            writeln!(c.0, "{v}").unwrap();
        };
        let user = |text: &str, origin: &str| json!({"type": "user", "origin": {"kind": origin}, "message": {"content": text}});
        let queued = |origin: &str| json!({"type": "attachment", "attachment": {"type": "queued_command", "prompt": "and this", "origin": {"kind": origin}}});
        let of = |c: &Chat, from: u64| last_prompt(c.0.path(), from).unwrap();
        let minute = |n: i64| millis("2026-12-23T10:00:00Z").map(|t| t + n * 60_000);
        assert_eq!(of(&c, 0), (None, 0));

        put(&mut c, 1, user(r#"what is "type":"tool_result"?"#, "human"));
        assert_eq!(of(&c, 0).0, minute(1));
        // None of these was written by the user.
        put(
            &mut c,
            2,
            user(
                "<task-notification><summary>Tests ended</summary></task-notification>",
                "task-notification",
            ),
        );
        put(&mut c, 3, queued("task-notification"));
        put(
            &mut c,
            4,
            json!({"type": "user", "isMeta": true, "message": {"content": "hidden"}}),
        );
        put(
            &mut c,
            5,
            json!({"type": "user", "isCompactSummary": true, "message": {"content": "so far"}}),
        );
        put(
            &mut c,
            6,
            json!({"type": "user", "isSidechain": true, "message": {"content": "to an agent"}}),
        );
        put(
            &mut c,
            7,
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t", "content": "x"}]}}),
        );
        put(&mut c, 8, user("[Request interrupted by user]", "human"));
        put(
            &mut c,
            9,
            json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "x".repeat(600_000)}]}}),
        );
        let (at, read) = of(&c, 0);
        assert_eq!(at, minute(1));
        // Only what came since is read again.
        assert_eq!(of(&c, read), (None, read));
        put(&mut c, 10, queued("human"));
        put(
            &mut c,
            11,
            json!({"type": "last-prompt", "lastPrompt": "and this"}),
        );
        assert_eq!(of(&c, read).0, minute(10));
        assert_eq!(of(&c, 0).0, minute(10));
    }

    #[test]
    fn a_long_name_fills_the_line_above_the_input() {
        let line = "─".repeat(40);
        // The second one has room for two dashes in front of it.
        for name in [
            " a name that has about forty letters … ─",
            "── a name that is a bit shorter here ─",
        ] {
            let text = format!(
                "● Text\n\n✻ Worked for 3s\n\n{name}\n❯ \n{line}\n  Model\n  ⏵⏵ auto mode on"
            );
            let s = screen(&text, None);
            assert_eq!(s.ask, [""; 0], "{name}");
            assert_eq!((s.work.len(), s.foot.len()), (1, 2), "{name}");
            assert_eq!(input_line(&text).unwrap().mode, Some("auto"));
            let title = title_above(&text).unwrap();
            assert!(title.starts_with("a name that"), "{title}");
        }
        let text = format!("{line}\n Run this?\n\n ❯ 1. Yes\n   2. No\n\n a long name … ─\n");
        assert_eq!(screen(&text, None).ask.last().unwrap(), "   2. No");
        // What the user writes may look like it.
        let text = format!("{line}\n❯ one ─\n  two ─\n{line}\n  Model");
        assert_eq!(screen(&text, None).foot, ["  Model"]);
        assert!(input_line(&text).unwrap().written);
    }

    #[test]
    fn the_screen_around_the_input_line() {
        let line = "─".repeat(60);
        let s = screen(
            &format!(
                "● Text with … dots\n\n\x1b[31m✻\x1b[0m Smooshing… (20s · 794 tokens)\n  ⎿  Tip: one\n\n{line} vps-ops ─\n❯ \n{line}\n  Model: Opus\n  auto mode on\n\n  ● main\n  ○ agent  23m\n\n\n"
            ),
            None,
        );
        assert_eq!(
            s.work,
            [
                "\x1b[31m✻\x1b[0m Smooshing… (20s · 794 tokens)",
                "  ⎿  Tip: one"
            ]
        );
        assert_eq!(
            s.foot,
            [
                "  Model: Opus",
                "  auto mode on",
                "",
                "  ● main",
                "  ○ agent  23m"
            ]
        );
        assert_eq!(s.ask, [""; 0]);
        assert!(s.mark < 1 << 53);
        let idle = screen(
            &format!("● Text with … dots\n\n{line}\n❯ \n{line}\n  Model"),
            None,
        );
        assert_eq!((idle.work.len(), idle.foot.len()), (0, 1));
        let above = |text: &str| screen(&format!("{text}\n{line}\n❯ \n{line}\n  Model"), None).work;
        let notice = format!("{}✔ Update installed", " ".repeat(34));
        assert_eq!(
            above(&format!(
                "● Text\n\n✻ Waiting for 1 background agent to finish\n{notice}"
            )),
            [
                "✻ Waiting for 1 background agent to finish",
                notice.as_str()
            ]
        );
        assert_eq!(above(&format!("● Text\n{notice}")), [notice.as_str()]);
        assert_eq!(above("✻ Worked for 3s · done 12:18 PM\n").len(), 1);
        // Something was said since.
        assert_eq!(above("✻ Worked for 3s\n\n❯ next\n\n● Text\n"), [""; 0]);

        let s = screen(
            &format!("● Text\n\n{line}\n Run this?\n\n ❯ 1. Yes\n   2. No\n\n Esc to cancel\n"),
            None,
        );
        assert_eq!(
            s.ask,
            [
                " Run this?",
                "",
                " ❯ 1. Yes",
                "   2. No",
                "",
                " Esc to cancel"
            ]
        );
        assert!(s.foot.is_empty());
    }

    #[test]
    fn the_input_line_and_the_mode() {
        let rule = "─".repeat(40);
        let shown = |input: &str, foot: &str| {
            let text = format!(
                "● Done.\n\x1b[90m{rule}\x1b[39m\n{input}\n\x1b[90m{rule}\x1b[39m\n  Model: x\n  {foot}\n"
            );
            input_line(&text)
        };
        let is = |written, mode| Some(InputLine { written, mode });
        let auto = "⏵⏵ auto mode on (shift+tab to cycle)";
        assert_eq!(shown("\x1b[39m❯ ", auto), is(false, Some("auto")));
        // A proposal is dim, and the cursor may stand on its first letter.
        assert_eq!(
            shown("\x1b[39m❯ \x1b[2mtry this\x1b[0m", auto),
            is(false, Some("auto"))
        );
        assert_eq!(
            shown("❯ \x1b[7mt\x1b[0;2mry this\x1b[0m", auto),
            is(false, Some("auto"))
        );
        assert_eq!(shown("\x1b[38;5;2m❯ half a", auto), is(true, Some("auto")));
        assert_eq!(shown("❯ \n  second line", auto), is(true, Some("auto")));
        assert_eq!(shown("❯ ", "⏸ plan mode on"), is(false, Some("plan")));
        assert_eq!(
            shown("❯ ", "⏵⏵ accept edits on"),
            is(false, Some("acceptEdits"))
        );
        assert_eq!(
            shown("❯ ", "⏵⏵ bypass permissions on"),
            is(false, Some("bypassPermissions"))
        );
        assert_eq!(shown("❯ ", "? for shortcuts"), is(false, Some("manual")));
        assert_eq!(shown("❯ ", ""), is(false, None));
        assert_eq!(input_line("bash-5.3$ claude\n"), None);
        assert_eq!(shown("  1. Yes\n  2. No", auto), None);
    }

    #[test]
    fn plans_for_later() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.jsonl");
        let tool = |minute: u32, name: &str, input: &str| {
            format!(
                r#"{{"type":"assistant","uuid":"u{minute}","timestamp":"2026-01-01T10:{minute:02}:00Z","message":{{"model":"m","content":[{{"type":"tool_use","id":"t{minute}","name":"{name}","input":{input}}}]}}}}"#
            )
        };
        let at = |minute: i64| 1_767_261_600_000 + minute * 60_000;
        let ask = |lines: &[String], since: i64, now: i64| {
            fs::write(&path, lines.join("\n") + "\n").unwrap();
            planned(&path, at(since), at(now)).unwrap()
        };
        let wake = tool(
            5,
            "ScheduleWakeup",
            r#"{"delaySeconds":1200,"prompt":"go on"}"#,
        );
        assert!(ask(std::slice::from_ref(&wake), 0, 10));
        assert!(
            !ask(std::slice::from_ref(&wake), 0, 26),
            "its time has come"
        );
        assert!(
            !ask(std::slice::from_ref(&wake), 6, 10),
            "from an earlier run"
        );
        let stop = tool(7, "ScheduleWakeup", r#"{"stop":true}"#);
        assert!(!ask(&[wake, stop], 0, 10));
        let (cron, gone) = (tool(5, "CronCreate", "{}"), tool(6, "CronDelete", "{}"));
        assert!(ask(std::slice::from_ref(&cron), 0, 50));
        assert!(!ask(&[cron, gone], 0, 50));
        assert!(!ask(
            &[tool(5, "Bash", r#"{"command":"CronCreate"}"#)],
            0,
            6
        ));
    }

    /// Screens of Claude Code 2.1.358, and what the page gets of each. `WRITE_SCREENS=1` writes the latter.
    #[test]
    fn questions_on_real_screens() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/screens");
        let mut seen = 0;
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "txt") {
                continue;
            }
            let s = screen(&fs::read_to_string(&path).unwrap(), None);
            assert!(s.foot.is_empty() && s.work.is_empty(), "{path:?}");
            let ask = s.ask.join("\n") + "\n";
            let wanted = path.with_extension("ask");
            if std::env::var_os("WRITE_SCREENS").is_some() {
                fs::write(&wanted, &ask).unwrap();
            }
            assert_eq!(ask, fs::read_to_string(&wanted).unwrap(), "{path:?}");
            seen += 1;
        }
        assert!(seen >= 11);
    }

    #[test]
    fn the_list_of_background_commands() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/screens");
        let view = |name: &str| {
            let text = fs::read_to_string(dir.join(name).with_extension("txt")).unwrap();
            task_view(&screen(&text, None).ask)
        };
        let row = |marked| TaskRow {
            name: "sleep 911".into(),
            marked,
        };
        let list = view("tasks-list").unwrap();
        assert_eq!(list.named("sleep 911"), [0, 1]);
        assert!(list.named("sleep 91").is_empty());
        let rows = vec![row(true), row(false)];
        let stoppable = true;
        assert_eq!(list, TaskView::List { rows, stoppable });
        // The mark is below them, where nothing can be stopped.
        let rows = vec![row(false), row(false)];
        let stoppable = false;
        let earlier = Some(TaskView::List { rows, stoppable });
        assert_eq!(view("tasks-earlier"), earlier);
        let one = view("tasks-one").unwrap();
        assert_eq!(one.named("sleep 911"), [0]);
        assert!(one.named("sleep 912").is_empty());
        // The list has the command, this has what Claude said it is for.
        let one = view("tasks-described").unwrap();
        assert_eq!(one.named("sleep 1202 && echo done"), [0]);
        assert_eq!(one.named("Wait for the second server"), [0]);
        for other in ["bash", "model", "resume", "config", "plan", "perms"] {
            assert_eq!(view(other), None, "{other}");
        }
        assert!(same_task(
            "for i in 1; do sleep…",
            "for i in 1; do sleep 3; done"
        ));
        assert!(same_task("a long name that is", "a long name  that\nis"));
        assert!(!same_task("…", "anything"));
    }

    #[test]
    fn what_a_chat_is_a_copy_of() {
        let of = |line: &str| origin(line.replace(' ', "\0").as_bytes()).map(|c| c.0);
        assert_eq!(
            of("claude --resume ab-1 --fork-session").as_deref(),
            Some("ab-1")
        );
        assert_eq!(
            of("claude --fork-session --resume=ab-1 -n x").as_deref(),
            Some("ab-1")
        );
        assert_eq!(of("claude --resume ab-1"), None);
        assert_eq!(of("claude --fork-session --resume"), None);
        let file = "claude --session-id b --fork-session --resume /a/projects/-w/ab-1.jsonl";
        assert_eq!(of(file).as_deref(), Some("ab-1"));
    }

    #[test]
    fn agents_below_the_input_line() {
        let foot = |lines: &[&str]| lines.iter().map(|l| l.to_string()).collect::<Vec<_>>();
        let a = agents(&foot(&[
            "  ● my own status line",
            "  \x1b[33m⏵⏵ auto mode on\x1b[0m · 3 background tasks · ← 9 agents · ↓ to manage",
            "",
            "  \x1b[1m● main\x1b[0m",
            "  ◯ general-purpose  One: sleep 45 then done        11s · ↓ 35.2k tokens",
            "  ◯ general-purpose  Measuring agent opera… 5h 32m 29s · ↓ 210.9k tokens",
        ]));
        assert!(!a.focused && !a.stoppable);
        assert_eq!(a.rows.len(), 3);
        assert!(a.rows[0].here && !a.rows[1].here);
        assert_eq!(a.rows[1].label, "general-purpose  One: sleep 45 then done");
        assert_eq!(a.find(2, "general-purpose  One: sleep 45 th…", 9), Some(1));
        // It does something else by now, or another one took its place.
        assert_eq!(a.find(1, "general-purpose  Two", 3), Some(1));
        assert_eq!(a.find(1, "general-purpose  Two", 4), None);
        assert_eq!(a.find(1, "Explore  Two", 3), None);
        assert_eq!(a.rows[2].label, "general-purpose  Measuring agent opera…");
        let a = agents(&foot(&[
            "  enter to view · x to stop · ctrl+x ctrl+k to stop all agents",
            "",
            "  ● main",
            "❯ ◯ general-purpose  One: sleep 45 then done   13s",
        ]));
        assert!(a.focused && a.stoppable && a.rows[1].marked);
        assert!(
            agents(&foot(&[
                "  ⏵⏵ auto mode on · 1 shell · enter to view tasks"
            ]))
            .focused
        );
        assert_eq!(agents(&foot(&["  ⏸ manual mode on"])), Agents::default());
        assert_eq!(agents(&[]), Agents::default());
    }

    #[test]
    fn how_much_is_at_work() {
        let foot = |lines: &[&str]| lines.iter().map(|l| l.to_string()).collect::<Vec<_>>();
        let shells = foot(&[
            "  Model: x | 9 shells · 7 shells",
            "  ⏵⏵ auto mode on · 3 shells · esc to interrupt · ← 2 agents · ↓ to manage",
        ]);
        assert_eq!(at_work(&shells, 1), 3);
        assert_eq!(at_work(&shells, 4), 4);
        let both = foot(&[
            "  \x1b[33m⏵⏵ auto mode on\x1b[0m · 8 background tasks · ↓ to manage",
            "",
            "  ● main",
            "  ○ general-purpose  Waiting for fixed build      6m 36s · ↓ 299.1k tokens",
            "  ○ general-purpose  Reading route gate tests      1m 8s · ↓ 208.3k tokens",
            "  ↓ 1 more",
        ]);
        assert_eq!(at_work(&both, 0), 8);
        assert_eq!(at_work(&foot(&["  ⏸ manual mode on"]), 0), 0);
        assert_eq!(at_work(&[], 2), 2);
    }

    #[test]
    fn a_long_list_of_agents_scrolls() {
        let foot = |lines: &[&str]| lines.iter().map(|l| l.to_string()).collect::<Vec<_>>();
        let a = agents(&foot(&[
            "  ⏵⏵ auto mode on · 8 background tasks · ← 2 agents · ↓ to manage",
            "",
            "  ● main",
            "  ○ general-purpose  Waiting for fixed build      6m 36s · ↓ 299.1k tokens",
            "  ○ general-purpose  Reading route gate tests      1m 8s · ↓ 208.3k tokens",
            "  ↓ 1 more",
            "",
        ]));
        assert_eq!((a.rows.len(), a.above, a.below, a.total()), (3, 0, 1, 4));
        assert_eq!(a.find(3, "", 4), Some(3));
        assert_eq!(a.find(4, "", 4), None);
        let a = agents(&foot(&[
            "  enter to view · x to stop · ctrl+x ctrl+k to stop all agents",
            "",
            "  ● main                                                  ↑ 2 more",
            "  ◯ general-purpose  T3                         8s · ↓ 35.3k tokens",
            "❯ ◯ general-purpose  T4                         8s · ↓ 35.3k tokens",
        ]));
        assert_eq!((a.above, a.below, a.marked()), (2, 0, Some(4)));
        assert_eq!(a.rows[0].label, "main");
        assert_eq!(a.find(1, "general-purpose  T4", 5), Some(1));
        assert_eq!(a.find(1, "general-purpose  T4", 6), Some(4));
        assert_eq!(a.find(3, "", 5), Some(3));
    }

    #[test]
    fn the_list_of_all_chats_is_none_of_them() {
        let line = "─".repeat(40);
        let of = |hints: &str| {
            let text = format!("  ∙ docs  done\n{line}\n❯ describe a task\n{line}\n  {hints}");
            lists_chats(&screen(&text, None).foot)
        };
        assert!(of(
            "⏵⏵ auto mode · enter to return · \x1b[2mspace\x1b[0m to reply · ctrl+x to remove"
        ));
        assert!(!of("⏵⏵ auto mode on (shift+tab to cycle) · ← 2 agents"));
    }

    #[test]
    fn the_title_above_the_input_line() {
        let text = "────────── old ─\nhello\n\x1b[2m──────────────── Write M3c part A: env ─\x1b[0m\n❯ \n────────────────\n  ● main";
        assert_eq!(title_above(text).as_deref(), Some("Write M3c part A: env"));
        assert_eq!(title_above("──────────\n❯ \n──────────"), None);
    }

    #[test]
    fn an_agent_has_its_own_messages() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("projects/-w");
        let agents = project.join("c1/subagents");
        fs::create_dir_all(&agents).unwrap();
        let said = |agent: bool, text: &str| {
            json!({"type": "user", "uuid": text, "isSidechain": agent, "message": {"content": text}}).to_string() + "\n"
        };
        fs::write(
            project.join("c1.jsonl"),
            said(false, "mine") + &said(true, "old agent"),
        )
        .unwrap();
        fs::write(agents.join("agent-a1.jsonl"), said(true, "do it")).unwrap();
        fs::write(
            agents.join("agent-a1.meta.json"),
            r#"{"agentType":"general-purpose","description":"Measuring agent operations"}"#,
        )
        .unwrap();
        let find = |id: &str| file([dir.path()].into_iter(), &ChatId(id.into()));
        let main = find("c1").unwrap();
        let id = agent_chat(&main, "general-purpose  Measuring agent opera…").unwrap();
        assert_eq!(id.0, "c1/agent-a1");
        assert_eq!(agent_chat(&main, "general-purpose  Another"), None);
        assert_eq!(page(&main, None).unwrap().items.len(), 1);
        let own = page(&find(&id.0).unwrap(), None).unwrap();
        assert_eq!(own.items.len(), 1);
        for bad in ["c1/../c1", "c1/", "/agent-a1", "c1/subagents/agent-a1"] {
            assert_eq!(find(bad), None);
        }
    }

    #[test]
    fn only_ids_name_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("projects/-home-x");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("ab-1.jsonl"), "").unwrap();
        fs::write(dir.path().join("projects/secret.jsonl"), "").unwrap();
        let find = |id: &str| file([dir.path()].into_iter(), &ChatId(id.into()));
        assert_eq!(find("ab-1"), Some(project.join("ab-1.jsonl")));
        for bad in ["../secret", "", "ab.1", "nobody"] {
            assert_eq!(find(bad), None);
        }
    }

    #[test]
    fn folders_of_earlier_chats() {
        // Not below the temporary folder: those are left out.
        let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let (shop, docs) = (dir.path().join("shop"), dir.path().join("docs"));
        fs::create_dir_all(&shop).unwrap();
        fs::create_dir_all(&docs).unwrap();
        let chat = |project: &str, name: &str, cwd: &Path, age: u64| {
            let project = dir.path().join("projects").join(project);
            fs::create_dir_all(&project).unwrap();
            let path = project.join(name);
            let text =
                format!("{{\"type\":\"mode\"}}\n{{\"cwd\":{cwd:?}}}\n{{\"cwd\":\"/etc\"}}\n");
            fs::write(&path, text).unwrap();
            let at = SystemTime::now() - std::time::Duration::from_secs(age);
            File::options()
                .append(true)
                .open(path)
                .unwrap()
                .set_modified(at)
                .unwrap();
        };
        chat("a", "old.jsonl", &docs, 900);
        chat("b", "1.jsonl", &shop, 500);
        chat("b", "2.jsonl", &shop, 5);
        chat("c", "3.jsonl", &dir.path().join("gone"), 1);
        chat("d", "4.jsonl", &std::env::temp_dir(), 1);
        fs::create_dir_all(dir.path().join("projects/empty")).unwrap();
        let found = folders([dir.path()].into_iter());
        let paths: Vec<_> = found.iter().map(|r| Path::new(&r.path)).collect();
        assert_eq!(paths, [&shop, &docs]);
        assert!(found[0].at > found[1].at);
    }

    #[test]
    fn earlier_chats_of_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("projects/-w-my-shop");
        fs::create_dir_all(&project).unwrap();
        let chat = |id: &str, cwd: &str, rest: &str, age: u64| {
            let path = project.join(format!("{id}.jsonl"));
            fs::write(&path, format!("{{\"cwd\":\"{cwd}\"}}\n{rest}\n")).unwrap();
            let at = SystemTime::now() - std::time::Duration::from_secs(age);
            let file = File::options().append(true).open(path).unwrap();
            file.set_modified(at).unwrap();
        };
        let named = r#"{"customTitle":"old"}
{"customTitle":"work"}
{"aiTitle":"Fix the cart"}"#;
        chat("a", "/w/my-shop", named, 50);
        chat("b", "/w/my-shop", r#"{"lastPrompt":"hello"}"#, 5);
        chat("c", "/w/my/shop", named, 1);
        chat("d", "/w/my-shop", r#"{"type":"mode"}"#, 1);
        let found = earlier(dir.path(), "/w/my-shop");
        let of = |e: &Earlier| (e.id.0.clone(), e.title.clone(), e.unnamed);
        assert_eq!(
            found.iter().map(of).collect::<Vec<_>>(),
            [
                ("b".into(), "hello".into(), true),
                ("a".into(), "work".into(), false)
            ]
        );
        assert!(earlier(dir.path(), "/nowhere").is_empty());
    }

    #[test]
    fn earlier_chats_of_every_folder() {
        // Not below the temporary folder: those are left out.
        let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let chat = |id: &str, cwd: &Path, name: &str, age: u64| {
            let project = dir.path().join("projects").join(format!("of-{id}"));
            fs::create_dir_all(&project).unwrap();
            let path = project.join(format!("{id}.jsonl"));
            let text = format!("{{\"cwd\":{cwd:?}}}\n{{\"customTitle\":\"{name}\"}}\n");
            fs::write(&path, text).unwrap();
            let at = SystemTime::now() - std::time::Duration::from_secs(age);
            let file = File::options().append(true).open(path).unwrap();
            file.set_modified(at).unwrap();
        };
        let (shop, docs) = (dir.path().join("shop"), dir.path().join("docs"));
        fs::create_dir_all(&shop).unwrap();
        fs::create_dir_all(&docs).unwrap();
        chat("a", &shop, "desk-voice", 50);
        chat("b", &docs, "desk-brag", 5);
        chat("c", &dir.path().join("gone"), "desk-old", 1);
        chat("d", &std::env::temp_dir(), "desk-try", 1);
        let found = earlier(dir.path(), "");
        let of = |e: &Earlier| (e.title.clone(), PathBuf::from(&e.folder));
        assert_eq!(
            found.iter().map(of).collect::<Vec<_>>(),
            [("desk-brag".into(), docs), ("desk-voice".into(), shop)]
        );
    }

    /// Times finding the names of all real chats. Prints counts only.
    #[test]
    #[ignore]
    fn speed_of_names() {
        let profile = PathBuf::from(std::env::var("PROFILE").unwrap());
        for _ in 0..2 {
            let t = std::time::Instant::now();
            println!("{} chats, {:?}", earlier(&profile, "").len(), t.elapsed());
        }
    }

    #[test]
    fn what_was_typed_before() {
        let dir = tempfile::tempdir().unwrap();
        let lines = [
            r#"{"display":"first","project":"/w","sessionId":"me"}"#,
            r#"{"display":"look [Pasted text #1 +2 lines]","pastedContents":{"1":{"content":"a\nb"}},"project":"/w","sessionId":"me"}"#,
            r#"{"display":"gone [Pasted text #1 +2 lines]","pastedContents":{},"project":"/w","sessionId":"me"}"#,
            r#"{"display":"first","project":"/w","sessionId":"you"}"#,
            r#"{"display":"theirs","project":"/w","sessionId":"you"}"#,
            r#"{"display":"elsewhere","project":"/x","sessionId":"me"}"#,
        ];
        fs::write(dir.path().join("history.jsonl"), lines.join("\n")).unwrap();
        let found = typed(dir.path(), &ChatId("me".into()), "/w");
        assert_eq!(found, ["look a\nb", "first", "theirs"]);
    }

    #[test]
    fn commands_and_skills() {
        let dir = tempfile::tempdir().unwrap();
        let put = |path: &str, text: &str| {
            let p = dir.path().join(path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        put(
            "p/skills/ship/SKILL.md",
            "---\nname: ship\ndescription: >\n  Sends it\n  out\n---\n",
        );
        put("p/commands/hi.md", "Say hi");
        put(
            "w/.claude/commands/hi.md",
            "---\ndescription: \"Hi here\"\n---\n",
        );
        put(
            "plug/skills/x/SKILL.md",
            "---\ndescription: From a plugin\n---\n",
        );
        let at = dir.path().join("plug");
        put(
            "p/plugins/installed_plugins.json",
            &json!({"plugins": {"pl@m": [{"installPath": at}]}}).to_string(),
        );
        let all = commands(&dir.path().join("p"), &dir.path().join("w"));
        let all: Vec<_> = all
            .iter()
            .map(|c| (c.name.as_str(), c.about.as_str()))
            .collect();
        assert_eq!(
            all,
            [
                ("hi", "Hi here"),
                ("pl:x", "From a plugin"),
                ("ship", "Sends it out")
            ]
        );
    }

    /// Times reading a real chat. Prints sizes and counts only.
    #[test]
    #[ignore]
    fn speed() {
        let path = PathBuf::from(std::env::var("CHAT").unwrap());
        for _ in 0..2 {
            let t = std::time::Instant::now();
            let p = page(&path, None).unwrap();
            let took = t.elapsed();
            let size = serde_json::to_vec(&p).unwrap().len();
            println!(
                "{} items, {size} bytes, {took:?}, more: {}",
                p.items.len(),
                p.older.is_some()
            );
        }
    }
}
