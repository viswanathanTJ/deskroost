//! Chats that nobody uses for a while sleep: their Claude Code is closed, and with it goes the memory of all its helpers. The tab
//! and the text stay, and Claude is opened again with the next message.

use serde::{Deserialize, Serialize};

use crate::{ChatId, Millis};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    pub on: bool,
    /// Without use for this long.
    pub after_minutes: u32,
    /// Sooner while memory is short, the longest unused first.
    pub when_short: bool,
    /// Chats that were opened again after a restart of the PC, until somebody uses them.
    pub after_restart: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            on: true,
            after_minutes: 60,
            when_short: true,
            after_restart: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Req {
    Rules,
    SetRules {
        rules: Rules,
    },
    Sleep {
        chats: Vec<ChatId>,
    },
    /// The message is typed as soon as Claude can take it. Without one it only wakes.
    Wake {
        chat: ChatId,
        #[serde(default)]
        text: String,
        /// As in [`crate::talk::Req::Say`].
        #[serde(default)]
        pictures: Vec<String>,
        /// As in [`crate::talk::Req::Say`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        once: Option<String>,
    },
    /// Never lets it sleep by itself, or allows it again.
    Keep {
        chat: ChatId,
        on: bool,
    },
    /// Chats with a text that is not sent yet. Said again every minute while there are some.
    Drafts {
        chats: Vec<ChatId>,
    },
    /// Leaves a sleeping chat for good. Its text stays among the earlier ones.
    Forget {
        chat: ChatId,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", content = "data", rename_all = "snake_case")]
pub enum Reply {
    Rules(Rules),
    Slept(Slept),
    Done,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Slept {
    pub chats: Vec<ChatId>,
    /// Memory in bytes.
    pub freed: u64,
    /// Why others did not.
    pub why: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Awake,
    Asleep,
    /// Opened again, but it cannot take a message yet.
    Waking,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Sleep {
    pub state: State,
    pub since: Option<Millis>,
    /// What it held in memory, in bytes.
    #[serde(default)]
    pub freed: u64,
    /// The user does not want it to sleep by itself.
    #[serde(default)]
    pub keep: bool,
    /// Why it could not wake.
    #[serde(default)]
    pub trouble: Option<String>,
    /// Nobody let it sleep: its terminal went on with a branch of it, so it was in use just before.
    #[serde(default)]
    pub branched: bool,
}
