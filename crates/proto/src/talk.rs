//! A Claude chat as text, read from Claude Code's own file of it, and typing into it.

use std::hash::{DefaultHasher, Hash, Hasher};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{ChatId, Millis, PaneId};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Req {
    /// The newest part, or the part that ends at `before`.
    Page {
        chat: ChatId,
        before: Option<u64>,
    },
    /// Answers as soon as there is something new, or with nothing after a few seconds.
    More {
        chat: ChatId,
        after: Place,
        /// Where the chat runs, to follow its screen too.
        at: Option<Seat>,
        /// [`Screen::mark`] of the screen the viewer has.
        seen: Option<u64>,
    },
    /// Commands and skills of the user, the project and plugins. Built-in ones are not listed.
    Commands {
        chat: ChatId,
        cwd: String,
    },
    /// Where chats were, the newest first.
    Folders,
    /// Chats that were started in this folder, the newest first. Empty: in any folder that still
    /// exists. Not a request of its own, because an older agent leaves the hub on one it does not know.
    Earlier {
        folder: String,
    },
    /// What the user wrote to Claude in the folder of this chat, the newest first, this chat before others.
    Typed {
        chat: ChatId,
        cwd: String,
    },
    /// Types a message and sends it.
    Say {
        at: Seat,
        text: String,
        /// Files in the folder that `Pictures` names. They come before the text.
        #[serde(default)]
        pictures: Vec<String>,
        /// Names this message, so that the PC types it once when it is sent again.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        once: Option<String>,
    },
    /// Takes back what waits until Claude has time for it. Claude Code gives back all of it at once, so
    /// what should stay is sent again. Only for a PC that tells [`Screen::waits`]: an older one leaves
    /// the hub on a request it does not know.
    TakeBack {
        chat: ChatId,
        at: Seat,
        /// Only this one, as in [`Screen::waits`].
        only: Option<String>,
        /// How to send those with pictures again, as Claude Code does not tell which ones they had.
        sent: Vec<Sent>,
    },
    /// The folder to upload pictures for a message to.
    Pictures,
    Press {
        at: Seat,
        key: Key,
    },
    /// Moves in the list of agents below the input line.
    Agent {
        at: Seat,
        act: AgentAct,
        /// Which row of the whole list, counted from 0. `main` is one, too.
        row: usize,
        /// Name and task as shown, to be sure that it is still the same one.
        label: String,
        /// How many rows there were, those out of sight included.
        total: usize,
    },
    /// Stops a command that runs in the background, in Claude's own list. Only for a PC whose
    /// [`Screen::stops`] is set: an older one leaves the hub on a request it does not know.
    StopTask {
        at: Seat,
        /// As in [`Task::command`] or in Claude's list.
        name: String,
        /// How many of this name were started after it, and how many there are.
        newer: usize,
        of: usize,
    },
}

/// A message that waits, and what was typed for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sent {
    /// As in [`Screen::waits`].
    pub waits: String,
    pub text: String,
    pub pictures: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", content = "data", rename_all = "snake_case")]
pub enum Reply {
    Page(Page),
    More(More),
    Commands(Vec<Command>),
    Folders(Vec<Recent>),
    Earlier(Vec<Earlier>),
    Typed(Vec<String>),
    /// What does not wait any more. Without the one that was asked for, Claude had already read it.
    Taken(Vec<String>),
    Pictures(String),
    Done,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Earlier {
    pub id: ChatId,
    pub title: String,
    pub at: Millis,
    /// Where it was started. Agents before this was added leave it out.
    #[serde(default)]
    pub folder: String,
    /// Nobody named it: the title is only the last message.
    #[serde(default)]
    pub unnamed: bool,
}

/// A folder that Claude Code was started in and that still exists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recent {
    pub path: String,
    pub at: Millis,
}

/// Both must fit, so that nothing is typed into a shell after the chat has ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Seat {
    pub pane: PaneId,
    pub pid: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentAct {
    /// Shows its messages. It gets what is typed from then on.
    View,
    Stop,
    /// Only marks the row, so that the list scrolls there.
    Mark,
    /// Gives the keys back to the input line.
    Leave,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    Escape,
    Enter,
    Tab,
    ShiftTab,
    Space,
    Up,
    Down,
    Left,
    Right,
    #[serde(untagged)]
    Digit(u8),
}

/// How far a chat was read.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub at: u64,
    /// The last entry before `at`, to notice when the chat went back to an earlier one.
    pub last: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Page {
    /// Oldest first.
    pub items: Vec<Item>,
    /// `None` at the start of the chat.
    pub older: Option<u64>,
    pub next: Place,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct More {
    pub items: Vec<Item>,
    pub next: Place,
    /// The chat went back to an earlier message, so what the viewer has is no longer right.
    pub again: bool,
    /// Only when it differs from the one the viewer has.
    pub screen: Option<Box<Screen>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub at: Millis,
    #[serde(flatten)]
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum What {
    User {
        text: String,
        pictures: u32,
    },
    /// Markdown.
    Text {
        text: String,
    },
    Thinking {
        text: String,
    },
    /// Long texts in `input` are shortened.
    Tool {
        call: String,
        name: String,
        input: Value,
    },
    Result {
        call: String,
        text: String,
        error: bool,
    },
    Note {
        text: String,
    },
    /// What Claude kept when it shortened the chat.
    Summary {
        text: String,
    },
}

/// The parts of Claude Code's screen that its file does not have. Lines keep their colour codes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Screen {
    pub mark: u64,
    /// Above the input line: what it does now and for how long.
    pub work: Vec<String>,
    /// Below the input line: status, tasks and agents.
    pub foot: Vec<String>,
    /// A question or menu in place of the input line.
    pub ask: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    /// The agent whose messages Claude Code shows instead of its own, and that gets what is typed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewing: Option<ChatId>,
    /// Commands that run in the background, the oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<Task>,
    /// This PC knows [`Req::StopTask`].
    #[serde(default)]
    pub stops: bool,
    /// What the user wrote and Claude has not read yet, the oldest first. `None`: nobody knows. A PC that
    /// tells also knows [`Req::TakeBack`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    /// What Claude said it is for, or the command.
    pub name: String,
    /// In one line, and cut off with `…` when it is long. Claude's own list shows this.
    #[serde(default)]
    pub command: String,
    pub since: Millis,
}

impl Screen {
    pub fn add_tasks(&mut self, tasks: Vec<Task>) {
        if !tasks.is_empty() {
            self.mix(&tasks);
        }
        self.tasks = tasks;
    }

    pub fn add_waits(&mut self, waits: Option<Vec<String>>) {
        if let Some(some) = waits.as_ref().filter(|w| !w.is_empty()) {
            // Else these and the same tasks would cancel each other out.
            self.mix(&("waits", some));
        }
        self.waits = waits;
    }

    fn mix(&mut self, more: &impl Hash) {
        let mut h = DefaultHasher::new();
        more.hash(&mut h);
        // As large as `mark` may be.
        self.mark ^= h.finish() >> 11;
    }
}

/// What Claude Code tells its status line. `None` where it does not know yet.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    /// In percent, as Claude Code counts it: part of the window is kept free.
    pub context_used: Option<f64>,
    pub context_tokens: Option<u64>,
    pub context_size: Option<u64>,
    pub effort: Option<String>,
    pub fast: bool,
    /// Lines this chat added and removed.
    pub added: u64,
    pub removed: u64,
    pub branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Command {
    /// Without the slash.
    pub name: String,
    pub about: String,
    pub from: From,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum From {
    User,
    Project,
    Plugin,
}
