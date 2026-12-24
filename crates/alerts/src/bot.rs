//! The Telegram bot: four commands that only read, for the confirmed chat and nobody else.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use deskroost_proto::Millis;

use crate::Alerts;
use crate::model::{Kind, MINUTE, Secret, Setup};
use crate::services::{Failure, Update};
use crate::text::{self, PcReport};

const POLL: u64 = 25;
/// An older command was meant for another moment, for example before a restart.
const COMMAND_FRESH: Millis = 2 * MINUTE;
/// An unfinished setup with the same bot gets its messages for this long.
pub(crate) const SETUP_TIME: Millis = 15 * MINUTE;

struct Bot {
    token: Secret,
    chat: i64,
}

impl Alerts {
    pub(crate) async fn answer(self: Arc<Self>) {
        let mut changed = self.bot.subscribe();
        let mut offset = 0;
        let mut trouble = 0u32;
        loop {
            changed.borrow_and_update();
            let bot = match self.current_bot().await {
                Ok(bot) => bot,
                Err(e) => {
                    tracing::error!("the bot cannot read its setup: {e:#}");
                    None
                }
            };
            let Some(bot) = bot else {
                offset = 0;
                trouble = 0;
                // Also looks again when an unfinished setup has run out.
                let _ = tokio::time::timeout(Duration::from_secs(60), changed.changed()).await;
                continue;
            };
            let round = async {
                let updates = self
                    .services
                    .telegram_updates(&bot.token, offset, POLL)
                    .await?;
                let mut next = offset;
                for u in updates {
                    next = next.max(u.id + 1);
                    self.obey(&bot, u).await;
                }
                Ok::<i64, Failure>(next)
            };
            let result = tokio::select! {
                r = round => r,
                _ = changed.changed() => {
                    offset = 0;
                    continue;
                }
            };
            let pause = match &result {
                Ok(next) => {
                    offset = *next;
                    trouble = 0;
                    None
                }
                Err(e) => {
                    trouble = (trouble + 1).min(6);
                    let least = match e {
                        Failure::Never(_) => 60,
                        Failure::Later(_, after) => after.unwrap_or(0).min(3600),
                    };
                    Some(least.max(5 << trouble))
                }
            };
            self.bot_state(result.err().map(Failure::text)).await;
            if let Some(seconds) = pause {
                let pause = Duration::from_secs(seconds);
                let _ = tokio::time::timeout(pause, changed.changed()).await;
            }
        }
    }

    async fn bot_state(self: &Arc<Self>, problem: Option<String>) {
        let result = self
            .work(move |_, live| {
                if live.bot_problem != problem {
                    if let Some(why) = &problem {
                        tracing::warn!("bot commands do not work: {why}");
                    }
                    live.bot_problem = problem;
                }
                Ok(())
            })
            .await;
        if let Err(e) = result {
            tracing::error!("bot state: {e:#}");
        }
    }

    async fn current_bot(self: &Arc<Self>) -> Result<Option<Bot>> {
        self.work(|a, live| {
            let now = a.clock.now();
            let being_set_up = live
                .pending
                .get(&Kind::Telegram)
                .filter(|p| now - p.since < SETUP_TIME)
                .and_then(|p| match &p.setup {
                    Setup::Telegram { bot_id, .. } => Some(*bot_id),
                    _ => None,
                });
            Ok(match live.channels.get(&Kind::Telegram).map(|c| &c.setup) {
                Some(Setup::Telegram {
                    token,
                    bot_id,
                    chat: Some(chat),
                    ..
                }) if being_set_up != Some(*bot_id) => Some(Bot {
                    token: token.clone(),
                    chat: chat.id,
                }),
                _ => None,
            })
        })
        .await
    }

    /// Anyone but the confirmed chat gets no answer, not even a refusal.
    async fn obey(self: &Arc<Self>, bot: &Bot, update: Update) {
        let Some((chat, command, at)) = update.message else {
            return;
        };
        if chat.id != bot.chat || self.clock.now() - at > COMMAND_FRESH {
            return;
        }
        let answer = match self.reply(command).await {
            Ok(answer) => answer,
            Err(e) => {
                tracing::error!("a bot command failed: {e:#}");
                return;
            }
        };
        if let Err(e) = self
            .services
            .telegram_say(&bot.token, bot.chat, &answer)
            .await
        {
            tracing::warn!("no answer to a bot command: {}", e.text());
        }
    }

    pub(crate) async fn reply(self: &Arc<Self>, command: String) -> Result<String> {
        let pcs = self.pcs.pcs();
        self.work(move |a, live| {
            let reports: Vec<PcReport> = pcs
                .iter()
                .map(|info| PcReport {
                    info,
                    now: live.seen.get(&info.id),
                })
                .collect();
            let limits: Vec<_> = live.limits.values().cloned().collect();
            let hide = live.settings.hide_names;
            Ok(text::command(&command, &reports, &limits, &a.clock, hide))
        })
        .await
    }
}
