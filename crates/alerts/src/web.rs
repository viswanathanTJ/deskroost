//! `/api/alerts`: JSON for the Alerts screen. Tokens go in and never come out.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Result;
use axum::extract::{Query, State as Of};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use deskroost_proto::{LimitWindow, Limits, Millis, NetKind, PcId, PcInfo, Process, ProfileId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bot::SETUP_TIME;
use crate::engine::{Change, End, Key, Reading, What};
use crate::model::{Channel, HOUR, Kind, MINUTE, Quiet, Rule, RuleId, Secret, Setup, TelegramChat};
use crate::push::{Device, Sent, Subscription};
use crate::services::{Failure, Services, webhook_body};
use crate::store::{Event, Held, InboxItem};
use crate::text::{self, Context, Message, PcNow, PcReport};
use crate::{Alerts, Live, Pending};

/// A plain sentence for the user, or an internal error for the log.
enum Refused {
    Because(String),
    Broken(anyhow::Error),
}
impl From<anyhow::Error> for Refused {
    fn from(e: anyhow::Error) -> Self {
        Self::Broken(e)
    }
}
impl From<String> for Refused {
    fn from(why: String) -> Self {
        Self::Because(why)
    }
}
impl From<Failure> for Refused {
    fn from(f: Failure) -> Self {
        Self::Because(f.text())
    }
}
impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        match self {
            Self::Because(why) => {
                (StatusCode::BAD_REQUEST, Json(json!({"message": why}))).into_response()
            }
            Self::Broken(e) => {
                tracing::error!("alerts: {e:#}");
                let body = json!({"message": "DeskRoost could not save or read this. See the log of the hub."});
                (StatusCode::INTERNAL_SERVER_ERROR, Json(body)).into_response()
            }
        }
    }
}
type Answer<T> = Result<Json<T>, Refused>;
type App = Of<Arc<Alerts>>;

pub(crate) fn routes(alerts: Arc<Alerts>) -> Router {
    let api = Router::new()
        .route("/", get(view))
        .route("/rule", post(rule))
        .route("/suggested", post(suggested))
        .route("/privacy", post(privacy))
        .route("/quiet", post(quiet))
        .route("/setup", post(setup))
        .route("/setup/find", post(find))
        .route("/setup/confirm", post(confirm))
        .route("/setup/test", post(setup_test))
        .route("/setup/save", post(save))
        .route("/setup/cancel", post(cancel))
        .route("/channel/test", post(channel_test))
        .route("/channel/mute", post(mute))
        .route("/channel/quiet", post(channel_quiet))
        .route("/channel/remove", post(remove))
        .route("/history", get(history))
        .route("/preview", get(preview))
        .route("/inbox", get(inbox))
        .route("/push", post(push_on))
        .route("/push/off", post(push_off))
        .route("/push/test", post(push_test))
        .with_state(alerts);
    Router::new().nest("/api/alerts", api)
}

// ------------------------------------------------------------ what the screen shows

#[derive(Serialize)]
struct View {
    rules: BTreeMap<RuleId, Rule>,
    own: BTreeMap<String, BTreeMap<RuleId, Rule>>,
    suggested: BTreeMap<RuleId, Suggested>,
    channels: Vec<ChannelView>,
    hide_names: bool,
    quiet: Quiet,
    /// Why a rule cannot work now, per PC id. Account rules are under the empty id.
    cannot: BTreeMap<String, BTreeMap<RuleId, String>>,
    bot_problem: Option<String>,
    active: i64,
    /// Browsers that get notifications while DeskRoost is closed.
    devices: Vec<DeviceView>,
    /// Browsers ask for it before they allow notifications.
    push_key: String,
    /// Time on the hub PC, which quiet hours follow.
    time: String,
    in_quiet_hours: bool,
    /// Another hub that sends the alerts, and whether it does so now.
    other: Option<OtherView>,
}
#[derive(Serialize)]
struct OtherView {
    address: String,
    sends: bool,
}
#[derive(Serialize)]
struct DeviceView {
    id: String,
    name: String,
    failed: Option<String>,
}
#[derive(Serialize)]
struct Suggested {
    #[serde(flatten)]
    rule: Rule,
    range: Option<(f64, f64)>,
}
#[derive(Serialize)]
struct ChannelView {
    kind: Kind,
    /// `off`, `ok` or `failed`.
    state: &'static str,
    /// Where messages go, without secrets.
    about: Option<String>,
    failed: Option<String>,
    last_sent: Option<Millis>,
    muted_until: Option<Millis>,
    follow_quiet: bool,
    fields: Vec<Field>,
}
#[derive(Serialize)]
struct Field {
    name: &'static str,
    /// `None` for a secret.
    value: Option<String>,
}

fn channel_view(kind: Kind, c: Option<&Channel>, now: Millis) -> ChannelView {
    let shown = |name, value: &str| Field {
        name,
        value: Some(value.into()),
    };
    let hidden = |name| Field { name, value: None };
    let (about, fields) = match c.map(|c| &c.setup) {
        None => (None, vec![]),
        Some(Setup::Telegram { bot, chat, .. }) => (
            chat.as_ref()
                .map(|c| format!("@{bot} writes to {}", c.name)),
            vec![hidden("Bot token")],
        ),
        Some(Setup::Discord { name, .. }) => {
            (Some(format!("Webhook {name}")), vec![hidden("Webhook URL")])
        }
        Some(Setup::Ntfy { server, .. }) => (Some(server.clone()), vec![hidden("Topic")]),
        Some(Setup::Email {
            server,
            port,
            user,
            to,
            ..
        }) => (
            Some(format!("To {to}")),
            vec![
                shown("Server", server),
                shown("Port", &port.to_string()),
                shown("User", user),
                shown("Send to", to),
                hidden("App password"),
            ],
        ),
        Some(Setup::Webhook { host, signing, .. }) => {
            let mut fields = vec![hidden("URL")];
            if signing.is_some() {
                fields.push(hidden("Signing secret"));
            }
            (Some(host.clone()), fields)
        }
        Some(Setup::Browser) => (None, vec![]),
    };
    ChannelView {
        kind,
        state: match c {
            None => "off",
            Some(c) if c.failed.is_some() => "failed",
            Some(_) => "ok",
        },
        about,
        failed: c.and_then(|c| c.failed.clone()),
        last_sent: c.and_then(|c| c.last_sent),
        muted_until: c.filter(|c| c.muted(now)).and_then(|c| c.muted_until),
        follow_quiet: c.is_none_or(|c| c.follow_quiet),
        fields,
    }
}

fn cannot(live: &Live, pcs: &[PcInfo]) -> BTreeMap<String, BTreeMap<RuleId, String>> {
    let mut all = BTreeMap::new();
    for pc in pcs {
        let mut why = BTreeMap::new();
        let Some(seen) = live.seen.get(&pc.id) else {
            continue;
        };
        if let Some(s) = &seen.sample {
            if s.cpu_temp_c.is_none() {
                why.insert(
                    RuleId::Heat,
                    "This PC does not report a CPU temperature.".into(),
                );
            }
            if s.swap_total == 0 {
                why.insert(RuleId::Swap, "This PC has no swap.".into());
            }
            let real = |k| matches!(k, NetKind::Wifi | NetKind::Ethernet);
            if !s.nets.iter().any(|n| real(n.kind)) {
                why.insert(
                    RuleId::Upload,
                    "This PC has no Wi-Fi or cable connection.".into(),
                );
            }
        }
        if seen.unknown_chats > 0 {
            let which = match (seen.unknown_chats, seen.chats) {
                (n, all) if n == all => "Cannot work now".to_owned(),
                (n, all) => format!("Cannot work for {n} of {all} chats"),
            };
            let text = format!(
                "{which}: the state of a chat is unknown until DeskRoost is connected to Claude Code's hooks."
            );
            why.insert(RuleId::Waiting, text);
        }
        all.insert(pc.id.0.clone(), why);
    }
    if live.limits.is_empty() {
        let text = "No limit readings yet. They come from the status line of Claude Code.";
        let rules = RuleId::ALL.into_iter().filter(|r| r.per_account());
        all.insert(String::new(), rules.map(|r| (r, text.to_owned())).collect());
    }
    all
}

fn show(a: &Alerts, live: &Live, pcs: &[PcInfo]) -> Result<View> {
    let now = a.clock.now();
    Ok(View {
        other: a.other.as_ref().map(|o| OtherView {
            address: o.address.clone(),
            sends: a.other_sends(),
        }),
        rules: live.settings.all.clone(),
        own: live.settings.own.clone(),
        suggested: RuleId::ALL
            .map(|r| {
                let rule = r.suggested();
                let range = r.range();
                (r, Suggested { rule, range })
            })
            .into(),
        channels: Kind::ALL
            .map(|k| channel_view(k, live.channels.get(&k), now))
            .into(),
        hide_names: live.settings.hide_names,
        quiet: live.settings.quiet,
        cannot: cannot(live, pcs),
        bot_problem: live.bot_problem.clone(),
        active: live.store.active()?,
        devices: live
            .devices
            .iter()
            .map(|d| DeviceView {
                id: d.id.clone(),
                name: d.name.clone(),
                failed: d.failed.clone(),
            })
            .collect(),
        push_key: crate::push::public_key(&live.push_key)?,
        time: a.clock.moment(now),
        in_quiet_hours: live.settings.quiet.covers(a.clock.minute(now)),
    })
}
async fn view(Of(a): App) -> Answer<View> {
    let pcs = a.pcs.pcs();
    Ok(Json(a.work(move |a, live| show(a, live, &pcs)).await?))
}
/// Changes the state and answers with all of it, so the screen needs no second question.
async fn change(
    a: &Arc<Alerts>,
    job: impl FnOnce(&Alerts, &mut Live) -> Result<Result<(), String>> + Send + 'static,
) -> Answer<View> {
    let pcs = a.pcs.pcs();
    let done = a
        .work(move |a, live| {
            Ok(match job(a, live)? {
                Ok(()) => Ok(show(a, live, &pcs)?),
                Err(why) => Err(why),
            })
        })
        .await?;
    a.wake_all();
    Ok(Json(done?))
}

// ------------------------------------------------------------ rules and options

#[derive(Deserialize)]
struct SetRule {
    /// `None` for every PC.
    pc: Option<PcId>,
    rule: RuleId,
    value: Rule,
}
async fn rule(Of(a): App, Json(b): Json<SetRule>) -> Answer<View> {
    let known = a.pcs.pcs();
    change(&a, move |_, live| {
        if let Err(why) = b.rule.check(&b.value) {
            return Ok(Err(why));
        }
        if b.pc
            .as_ref()
            .is_some_and(|pc| known.iter().all(|k| k.id != *pc))
        {
            return Ok(Err("This PC is not in DeskRoost any more.".into()));
        }
        let mut next = live.settings.clone();
        next.set(b.pc.as_ref(), b.rule, b.value);
        live.store.put("settings", &next)?;
        live.settings = next;
        Ok(Ok(()))
    })
    .await
}

#[derive(Deserialize)]
struct Reset {
    pc: Option<PcId>,
    rule: RuleId,
}
async fn suggested(Of(a): App, Json(b): Json<Reset>) -> Answer<View> {
    change(&a, move |_, live| {
        let mut next = live.settings.clone();
        let rule = Rule {
            channels: live.channels.keys().copied().collect(),
            ..b.rule.suggested()
        };
        next.set(b.pc.as_ref(), b.rule, rule);
        live.store.put("settings", &next)?;
        live.settings = next;
        Ok(Ok(()))
    })
    .await
}

#[derive(Deserialize)]
struct Privacy {
    hide_names: bool,
}
async fn privacy(Of(a): App, Json(b): Json<Privacy>) -> Answer<View> {
    change(&a, move |_, live| {
        let mut next = live.settings.clone();
        next.hide_names = b.hide_names;
        live.store.put("settings", &next)?;
        live.settings = next;
        Ok(Ok(()))
    })
    .await
}

async fn quiet(Of(a): App, Json(quiet): Json<Quiet>) -> Answer<View> {
    change(&a, move |_, live| {
        if quiet.from >= 1440 || quiet.to >= 1440 {
            return Ok(Err("This is not a time of day.".into()));
        }
        if quiet.on && quiet.from == quiet.to {
            return Ok(Err("Quiet hours need two different times.".into()));
        }
        let mut next = live.settings.clone();
        next.quiet = quiet;
        live.store.put("settings", &next)?;
        live.settings = next;
        Ok(Ok(()))
    })
    .await
}

// ------------------------------------------------------------ setup of a channel

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SetupForm {
    Telegram {
        token: String,
    },
    Discord {
        url: String,
    },
    Ntfy {
        server: String,
        topic: String,
    },
    Email {
        server: String,
        port: u16,
        user: String,
        /// Empty keeps the saved one, but only for the same server and user.
        password: String,
        to: String,
    },
    Webhook {
        url: String,
        /// Empty for none.
        signing: String,
    },
    Browser,
}
#[derive(Serialize)]
struct Checked {
    about: String,
    /// The same bot as before: its chat is known already.
    chat: Option<TelegramChat>,
}

/// Checks what was entered, where possible with the service itself.
async fn setup(Of(a): App, Json(form): Json<SetupForm>) -> Answer<Checked> {
    let mut about = String::new();
    let mut known_chat = None;
    let setup = match form {
        SetupForm::Telegram { token } => {
            let token = Services::read_token(&token)?;
            let (bot_id, bot) = a.services.telegram_bot(&token).await?;
            known_chat = a
                .work(move |_, live| {
                    Ok(match live.channels.get(&Kind::Telegram).map(|c| &c.setup) {
                        Some(Setup::Telegram {
                            bot_id: old, chat, ..
                        }) if *old == bot_id => chat.clone(),
                        _ => None,
                    })
                })
                .await?;
            about = format!("@{bot}");
            Setup::Telegram {
                token,
                bot_id,
                bot,
                chat: known_chat.clone(),
            }
        }
        SetupForm::Discord { url } => {
            let (id, token) = a.services.read_discord(&url)?;
            let name = a.services.discord_name(&id, &token).await?;
            about.clone_from(&name);
            Setup::Discord { id, token, name }
        }
        SetupForm::Ntfy { server, topic } => a.services.read_ntfy(&server, &topic)?,
        SetupForm::Email {
            server,
            port,
            user,
            password,
            to,
        } => {
            let password = if password.is_empty() {
                let (server, user) = (server.trim().to_owned(), user.trim().to_owned());
                a.work(move |_, live| {
                    Ok(match live.channels.get(&Kind::Email).map(|c| &c.setup) {
                        Some(Setup::Email {
                            server: s,
                            port: p,
                            user: u,
                            password,
                            ..
                        }) if *s == server && *p == port && *u == user => password.0.clone(),
                        _ => String::new(),
                    })
                })
                .await?
            } else {
                password
            };
            Services::read_email(&server, port, &user, &password, &to)?
        }
        SetupForm::Webhook { url, signing } => {
            let (url, host) = a.services.read_url(&url)?;
            if signing.len() > 500 {
                return Err("The signing secret is too long.".to_owned().into());
            }
            Setup::Webhook {
                url: Secret(url),
                host,
                signing: (!signing.is_empty()).then_some(Secret(signing)),
            }
        }
        SetupForm::Browser => Setup::Browser,
    };
    let kind = setup.kind();
    a.work(move |a, live| {
        let pending = Pending {
            setup,
            since: a.clock.now(),
            offset: 0,
        };
        live.pending.insert(kind, pending);
        Ok(())
    })
    .await?;
    if kind == Kind::Telegram {
        a.bot.send_modify(|n| *n += 1);
    }
    Ok(Json(Checked {
        about,
        chat: known_chat,
    }))
}

const START_AGAIN: &str = "This setup has run out. Start it again.";
/// Shorter than the 30 seconds the hub gives a request.
const FIND_WAIT: u64 = 8;

impl Alerts {
    async fn pending(self: &Arc<Self>, kind: Kind) -> Result<(Setup, i64), Refused> {
        let found = self
            .work(move |a, live| {
                let now = a.clock.now();
                live.pending.retain(|_, p| now - p.since < SETUP_TIME);
                Ok(live.pending.get(&kind).map(|p| (p.setup.clone(), p.offset)))
            })
            .await?;
        found.ok_or_else(|| Refused::Because(START_AGAIN.into()))
    }
}

#[derive(Serialize)]
struct Found {
    chat: Option<TelegramChat>,
}
/// Waits a few seconds for someone to press Start. The page asks again until it is found.
async fn find(Of(a): App) -> Answer<Found> {
    let _one = a.finding.lock().await;
    let (setup, offset) = a.pending(Kind::Telegram).await?;
    let Setup::Telegram { token, .. } = setup else {
        return Err(START_AGAIN.to_owned().into());
    };
    let updates = a
        .services
        .telegram_updates(&token, offset, FIND_WAIT)
        .await?;
    let next = updates.iter().map(|u| u.id + 1).max();
    // The latest: earlier ones may be left from another try.
    let chat = updates
        .into_iter()
        .rev()
        .find_map(|u| u.message)
        .map(|m| m.0);
    if let Some(next) = next {
        a.work(move |_, live| {
            if let Some(p) = live.pending.get_mut(&Kind::Telegram) {
                p.offset = next;
            }
            Ok(())
        })
        .await?;
    }
    Ok(Json(Found { chat }))
}

async fn confirm(Of(a): App, Json(chosen): Json<TelegramChat>) -> Answer<Value> {
    let done = a
        .work(move |_, live| {
            Ok(
                match live.pending.get_mut(&Kind::Telegram).map(|p| &mut p.setup) {
                    Some(Setup::Telegram { chat, .. }) => {
                        *chat = Some(TelegramChat {
                            id: chosen.id,
                            name: text::clean(&chosen.name),
                        });
                        true
                    }
                    _ => false,
                },
            )
        })
        .await?;
    if done {
        Ok(Json(json!({})))
    } else {
        Err(START_AGAIN.to_owned().into())
    }
}

#[derive(Deserialize)]
struct Which {
    kind: Kind,
}
async fn setup_test(Of(a): App, Json(b): Json<Which>) -> Answer<Value> {
    let (setup, _) = a.pending(b.kind).await?;
    let message = text::test(a.clock.now());
    a.services.send(&setup, &message, None, &a.clock).await?;
    Ok(Json(json!({})))
}

/// Until then the bot leaves its messages to the setup.
async fn cancel(Of(a): App, Json(b): Json<Which>) -> Answer<Value> {
    a.work(move |_, live| Ok(live.pending.remove(&b.kind)))
        .await?;
    if b.kind == Kind::Telegram {
        a.bot.send_modify(|n| *n += 1);
    }
    Ok(Json(json!({})))
}

async fn save(Of(a): App, headers: HeaderMap, Json(b): Json<Which>) -> Answer<View> {
    let (setup, _) = a.pending(b.kind).await?;
    if let Setup::Telegram { token, chat, .. } = &setup {
        if chat.is_none() {
            return Err("Press Start in the bot first.".to_owned().into());
        }
        if let Err(e) = a.services.telegram_menu(token).await {
            tracing::warn!("the bot menu was not set: {}", e.text());
        }
    }
    // The gate of the hub has checked it. Links work on other devices only with https.
    let address = headers
        .get(header::ORIGIN)
        .and_then(|o| o.to_str().ok())
        .filter(|o| o.starts_with("https://"))
        .map(str::to_owned);
    let kind = b.kind;
    let done = change(&a, move |a, live| {
        let old = live.channels.get(&kind);
        let first = old.is_none();
        let mut channel = Channel::new(setup);
        if let Some(old) = old {
            channel.follow_quiet = old.follow_quiet;
            channel.muted_until = old.muted_until;
        }
        channel.last_sent = (kind != Kind::Browser).then_some(a.clock.now());
        let mut settings = live.settings.clone();
        settings.address = address.or(settings.address);
        if first {
            for rule in settings.every_rule() {
                rule.channels.insert(kind);
            }
        }
        live.store.all(|store| {
            store.put_channel(&channel)?;
            store.hurry(kind, a.clock.now())?;
            store.put("settings", &settings)
        })?;
        live.store.settle()?;
        live.settings = settings;
        live.channels.insert(kind, channel);
        live.pending.remove(&kind);
        Ok(Ok(()))
    })
    .await;
    if kind == Kind::Telegram {
        a.bot.send_modify(|n| *n += 1);
    }
    done
}

// ------------------------------------------------------------ connected channels

const NOT_SET_UP: &str = "This channel is not set up.";

async fn with_channel(
    a: &Arc<Alerts>,
    kind: Kind,
    job: impl FnOnce(&Alerts, &mut Channel) + Send + 'static,
) -> Answer<View> {
    change(a, move |a, live| {
        let Some(channel) = live.channels.get_mut(&kind) else {
            return Ok(Err(NOT_SET_UP.into()));
        };
        let mut next = channel.clone();
        job(a, &mut next);
        live.store.put_channel(&next)?;
        *channel = next;
        Ok(Ok(()))
    })
    .await
}

async fn channel_test(Of(a): App, Json(b): Json<Which>) -> Answer<View> {
    let kind = b.kind;
    let setup = a
        .work(move |_, live| Ok(live.channels.get(&kind).map(|c| c.setup.clone())))
        .await?
        .ok_or_else(|| NOT_SET_UP.to_owned())?;
    let message = text::test(a.clock.now());
    let sent = a.services.send(&setup, &message, None, &a.clock).await;
    let failed = sent.err().map(Failure::text);
    let why = failed.clone();
    let view = with_channel(&a, kind, move |a, c| {
        if failed.is_none() && kind != Kind::Browser {
            c.last_sent = Some(a.clock.now());
        }
        c.failed = failed;
    })
    .await?;
    match why {
        None => Ok(view),
        Some(why) => Err(why.into()),
    }
}

#[derive(Deserialize)]
struct Mute {
    kind: Kind,
    until: Option<MuteFor>,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum MuteFor {
    Hour,
    EightHours,
    Tomorrow,
}
async fn mute(Of(a): App, Json(b): Json<Mute>) -> Answer<View> {
    with_channel(&a, b.kind, move |a, c| {
        let now = a.clock.now();
        c.muted_until = b.until.map(|until| match until {
            MuteFor::Hour => now + HOUR,
            MuteFor::EightHours => now + 8 * HOUR,
            MuteFor::Tomorrow => a.clock.tomorrow_morning(),
        });
    })
    .await
}

#[derive(Deserialize)]
struct FollowQuiet {
    kind: Kind,
    follow: bool,
}
async fn channel_quiet(Of(a): App, Json(b): Json<FollowQuiet>) -> Answer<View> {
    with_channel(&a, b.kind, move |_, c| c.follow_quiet = b.follow).await
}

async fn remove(Of(a): App, Json(b): Json<Which>) -> Answer<View> {
    let kind = b.kind;
    let done = change(&a, move |_, live| {
        let mut settings = live.settings.clone();
        for rule in settings.every_rule() {
            rule.channels.remove(&kind);
        }
        live.store.all(|store| {
            store.remove_channel(kind)?;
            if kind == Kind::Browser {
                store.put("push devices", &[(); 0])?;
            }
            store.put("settings", &settings)
        })?;
        live.store.settle()?;
        live.settings = settings;
        live.channels.remove(&kind);
        if kind == Kind::Browser {
            live.devices.clear();
        }
        live.pending.remove(&kind);
        if kind == Kind::Telegram {
            live.bot_problem = None;
        }
        Ok(Ok(()))
    })
    .await;
    if kind == Kind::Telegram {
        a.bot.send_modify(|n| *n += 1);
    }
    done
}

// ------------------------------------------------------------ history, inbox

#[derive(Deserialize)]
struct Before {
    before: Option<i64>,
}
async fn history(Of(a): App, Query(q): Query<Before>) -> Answer<Vec<Event>> {
    let events = a
        .work(move |_, live| live.store.events(q.before.unwrap_or(i64::MAX), 50))
        .await?;
    Ok(Json(events))
}

#[derive(Deserialize)]
struct After {
    /// Missing on the first question of a browser, which shows nothing old.
    after: Option<i64>,
}
#[derive(Serialize)]
struct Inbox {
    last: i64,
    items: Vec<InboxItem>,
}
async fn inbox(Of(a): App, Query(q): Query<After>) -> Answer<Inbox> {
    let inbox = a
        .work(move |a, live| {
            let last = live.store.last_delivery()?;
            let items = match q.after {
                Some(after) => live.store.inbox(after, a.clock.now() - 10 * MINUTE)?,
                None => Vec::new(),
            };
            let last = items.last().map_or(last, |i| i.id);
            Ok(Inbox { last, items })
        })
        .await?;
    Ok(Json(inbox))
}

// ------------------------------------------------------------ browsers with push

/// More are most likely old browsers whose permission was never withdrawn.
const MOST_DEVICES: usize = 20;

#[derive(Serialize, Deserialize)]
struct Known {
    id: String,
}
#[derive(Deserialize)]
struct PushOn {
    /// The browser got a new address and does not use this one any more.
    old: Option<String>,
    #[serde(flatten)]
    subscription: Subscription,
}
async fn push_on(Of(a): App, Json(b): Json<PushOn>) -> Answer<Known> {
    let known = a
        .work(move |a, live| {
            let last = live.store.last_delivery()?;
            let device = match a.services.read_subscription(b.subscription, last) {
                Ok(d) => d,
                Err(why) => return Ok(Err(why)),
            };
            let id = device.id.clone();
            let mut devices = live.devices.clone();
            match devices.iter_mut().find(|d| d.id == id) {
                // Said again when the page opens: it must not skip what is still waiting.
                Some(d) => {
                    *d = Device {
                        last: d.last,
                        ..device
                    }
                }
                None => devices.push(device),
            }
            devices.retain(|d| d.id == id || Some(&d.id) != b.old.as_ref());
            if devices.len() > MOST_DEVICES {
                devices.remove(0);
            }
            live.store.put("push devices", &devices)?;
            live.devices = devices;
            Ok(Ok(Known { id }))
        })
        .await?;
    Ok(Json(known?))
}

async fn push_off(Of(a): App, Json(b): Json<Known>) -> Answer<View> {
    change(&a, move |_, live| {
        let mut devices = live.devices.clone();
        devices.retain(|d| d.id != b.id);
        live.store.put("push devices", &devices)?;
        live.devices = devices;
        Ok(Ok(()))
    })
    .await
}

async fn push_test(Of(a): App, Json(b): Json<Known>) -> Answer<Value> {
    let found = a
        .work(move |_, live| {
            let device = live.devices.iter().find(|d| d.id == b.id).cloned();
            Ok(device.map(|d| (live.push_key.clone(), d)))
        })
        .await?;
    let Some((key, device)) = found else {
        return Err("Notifications are off in this browser.".to_owned().into());
    };
    let now = a.clock.now();
    let message = text::test(now);
    match a.services.push(&key, &device, 0, &message, now).await {
        Sent::Done => Ok(Json(json!({}))),
        Sent::Gone => Err(
            "This browser does not take notifications any more. Turn them off and on again."
                .to_owned()
                .into(),
        ),
        Sent::Failed(why) => Err(why.into()),
    }
}

// ------------------------------------------------------------ preview

#[derive(Serialize)]
struct Preview {
    id: &'static str,
    name: &'static str,
    title: String,
    lines: Vec<String>,
    good: bool,
}
#[derive(Serialize)]
struct Previews {
    messages: Vec<Preview>,
    /// Command and answer.
    commands: Vec<(&'static str, String)>,
    webhook: Value,
    /// Where "Open DeskRoost" leads. Without it there is no link.
    address: Option<String>,
}

/// Invented readings through the code that writes the real messages.
async fn preview(Of(a): App) -> Answer<Previews> {
    let made = a.work(|a, live| Ok(previews(a, live))).await?;
    Ok(Json(made))
}

fn previews(a: &Alerts, live: &Live) -> Previews {
    const GB: u64 = 1 << 30;
    let now = a.clock.now();
    let settings = &live.settings;
    // Samples must not contradict the rules they show.
    let heavy = settings.rule(None, RuleId::Process).above.max(8.0) + 1.6;
    let process = |name: &str, gb: f64| Process {
        pid: 1,
        ppid: 0,
        start_ticks: 0,
        name: name.into(),
        app: name.into(),
        user: String::new(),
        cpu_percent: 0.0,
        rss_bytes: (gb * GB as f64) as u64,
        read_bps: None,
        write_bps: None,
    };
    let drive = |mount: &str, device: &str, total, available| deskroost_proto::DriveSample {
        mount: mount.into(),
        device: device.into(),
        fs: "ext4".into(),
        total,
        available,
        read_bps: None,
        write_bps: None,
    };
    let seen = PcNow {
        at: now,
        sample: Some(deskroost_proto::Sample {
            at: now,
            cpu_percent: Some(34.0),
            cpu_temp_c: Some(61.0),
            mem_total: 32 * GB,
            mem_available: 2 * GB,
            drives: vec![
                drive("/", "nvme0n1p2", 500 * GB, 45 * GB),
                drive("/data", "sda1", 2000 * GB, 900 * GB),
            ],
            nets: vec![deskroost_proto::NetSample {
                name: String::new(),
                kind: NetKind::Ethernet,
                up: true,
                rx_bps: Some(1_500_000),
                tx_bps: Some(200_000),
                rx_total: 0,
                tx_total: 0,
            }],
            ..deskroost_proto::Sample::default()
        }),
        top: vec![
            process("python", heavy),
            process("node", 4.1),
            process("chrome", 3.2),
        ],
        ..PcNow::default()
    };
    let write = |rule: RuleId, what: What, r: Reading, minutes: i64| {
        let set = settings.rule(None, rule);
        let value = r.value.max(set.above + 1.0);
        let used = match rule {
            RuleId::Process => (heavy * GB as f64) as u64,
            _ => (r.total as f64 * value / 100.0) as u64,
        };
        let context = Context {
            clock: &a.clock,
            rule: &set,
            pc: (!rule.per_account()).then_some("heron"),
            now: Some(&seen),
            hide: settings.hide_names,
            // The preview shows what outside services get.
            own: false,
        };
        let change = Change {
            key: Key {
                rule,
                pc: None,
                item: String::new(),
            },
            what,
            reading: Reading { value, used, ..r },
            began: now - minutes * MINUTE,
            event: None,
        };
        text::message(&change, &context)
    };
    let named = |name: &str| Reading {
        name: name.into(),
        level: 1,
        ..Reading::default()
    };
    let sized = |name: &str, value: f64, total: u64| Reading {
        value,
        total,
        ..named(name)
    };
    let limit = |value: f64, hours: i64| Reading {
        value,
        until: Some(now + hours * HOUR),
        ..named("work")
    };
    let mut messages = Vec::new();
    let mut summed = Vec::new();
    for rule in RuleId::ALL {
        let (reading, minutes) = match rule {
            RuleId::Ram => (sized("", 94.0, 32 * GB), 6),
            RuleId::Process => (sized("python", 0.0, 0), 12),
            RuleId::Cpu => (sized("", 97.0, 0), 12),
            RuleId::Drive => (sized("system drive", 91.0, 500 * GB), 2),
            RuleId::Swap => (sized("", 62.0, 8 * GB), 6),
            RuleId::Heat => (sized("", 91.0, 0), 3),
            RuleId::Upload => (sized("", 74.0, 0), 12),
            RuleId::Offline => (named(""), 3),
            RuleId::Waiting => (named("work"), 12),
            RuleId::Done => (
                Reading {
                    since: Some(now),
                    ..named("work")
                },
                14,
            ),
            RuleId::FiveHour => (limit(82.0, 1), 0),
            RuleId::Weekly => (limit(81.0, 38), 0),
            RuleId::Forecast => (limit(9.0, 38), 0),
            RuleId::Reset => (named("work"), 0),
        };
        let what = if rule == RuleId::Reset {
            What::WasReset {
                window: "5-hour".into(),
            }
        } else if rule == RuleId::Done {
            What::Finished
        } else {
            What::Started
        };
        let m = write(rule, what, reading, minutes);
        if matches!(rule, RuleId::Ram | RuleId::Waiting) {
            summed.push(Held {
                event: summed.len() as i64,
                message: m.clone(),
                ended_at: (rule == RuleId::Ram).then_some(now + 9 * MINUTE),
            });
        }
        messages.push((rule.id(), rule.name(), m));
    }
    let sample = webhook_body(&messages[0].2, &a.clock);
    let back = write(
        RuleId::Process,
        What::Ended(End::Normal),
        named("python"),
        31,
    );
    messages.push(("back", "Back to normal", back));
    let summary = crate::watch::summary(&a.clock, summed, settings);
    messages.push(("summary", "After quiet hours", summary));
    messages.push(("test", "Test message", text::test(now)));

    let info = PcInfo {
        id: PcId(String::new()),
        name: "heron".into(),
        os: String::new(),
        online: true,
        last_seen: None,
    };
    let limits = [Limits {
        profile: ProfileId("work".into()),
        five_hour: Some(LimitWindow {
            used_percent: 62.0,
            resets_at: now + 2 * HOUR,
        }),
        seven_day: Some(LimitWindow {
            used_percent: 71.0,
            resets_at: now + 66 * HOUR,
        }),
        updated_at: now,
    }];
    let report = [PcReport {
        info: &info,
        now: Some(&seen),
    }];
    Previews {
        messages: messages
            .into_iter()
            .map(|(id, name, m): (_, _, Message)| Preview {
                id,
                name,
                title: m.title,
                lines: m.lines,
                good: m.good,
            })
            .collect(),
        commands: ["/status", "/top", "/disk", "/usage"]
            .map(|c| {
                let hide = settings.hide_names;
                (c, text::command(c, &report, &limits, &a.clock, hide))
            })
            .into(),
        webhook: sample,
        address: settings.address.clone(),
    }
}
