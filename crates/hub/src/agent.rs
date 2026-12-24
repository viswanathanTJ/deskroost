//! The hub's end of a PC's link.

use std::{sync::Arc, time::Duration};

use axum::{
    extract::{
        Request, State,
        ws::{Message, Utf8Bytes, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use deskroost_proto::{AgentToHub, Frame, PROTOCOL, PcId};
use futures_util::{Stream, StreamExt, stream::SplitSink};
use serde::Deserialize;
use tokio::{sync::Semaphore, time::timeout};

use crate::{
    Hub, HubError,
    auth::address_key,
    closing::Close,
    lanes::{Lanes, Limits, WriteTiming, read_to_end, write_task},
    secret::{Digest32, Secret, clean_label},
    squeeze::{self, Packer, Unpacked, Unpacker},
    store::{self, Enrol, KeyState, Replacement},
    viewer::message,
    web::{Refusal, client_of},
};

pub(crate) const MAX_MESSAGE: usize = 16 << 20;
/// Enough for `Hello`, the only thing a stranger may send.
const MAX_STRANGER_MESSAGE: usize = 4 * 1024;
const HELLO_WITHIN: Duration = Duration::from_secs(10);
/// Longer JSON is decoded away from the terminal frames.
const DECODE_INLINE: usize = 64 * 1024;
/// Tells a refusal by the hub from one by a proxy in between.
pub(crate) const REFUSAL_HEADER: &str = "x-deskroost-refusal";

pub(crate) fn key_digest(key: &Secret) -> Digest32 {
    key.digest("agent")
}

pub(crate) async fn upgrade(
    State(hub): State<Hub>,
    ws: WebSocketUpgrade,
    req: Request,
) -> Result<Response, Refusal> {
    let key =
        bearer(req.headers()).ok_or(Refusal::new(StatusCode::UNAUTHORIZED, "key_required"))?;
    let digest = key_digest(&key);
    let state = hub
        .0
        .store
        .with(move |db| store::key_state(db, digest))
        .await?;
    let ws = ws.read_buffer_size(64 * 1024);
    let client = client_of(&hub, &req);
    match state {
        KeyState::Revoked => {
            let mut res = Refusal::new(StatusCode::FORBIDDEN, "revoked").into_response();
            res.headers_mut()
                .insert(REFUSAL_HEADER, HeaderValue::from_static("revoked"));
            Ok(res)
        }
        KeyState::Approved(pc) => {
            let offered = req.headers().get(squeeze::HEADER);
            let small = offered.is_some_and(|v| v == squeeze::VERSION);
            let mut res = ws
                .max_message_size(MAX_MESSAGE)
                .max_frame_size(MAX_MESSAGE)
                .on_upgrade(move |socket| approved(hub, pc, client.to_string(), socket, small));
            if small {
                let version = HeaderValue::from_static(squeeze::VERSION);
                res.headers_mut().insert(squeeze::HEADER, version);
            }
            Ok(res)
        }
        KeyState::Unknown => {
            let place = hub.0.strangers.clone().try_acquire_owned().map_err(|_| {
                Refusal::new(StatusCode::SERVICE_UNAVAILABLE, "too_many_unknown_pcs")
            })?;
            let address = address_key(client);
            Ok(ws
                .max_message_size(MAX_STRANGER_MESSAGE)
                .max_frame_size(MAX_STRANGER_MESSAGE)
                .on_upgrade(move |socket| async move {
                    stranger(hub, digest, address, socket).await;
                    drop(place);
                }))
        }
    }
}

fn bearer(headers: &HeaderMap) -> Option<Secret> {
    let mut all = headers.get_all(header::AUTHORIZATION).iter();
    let value = all.next()?.to_str().ok()?;
    if all.next().is_some() {
        return None;
    }
    Secret::from_hex(value.strip_prefix("Bearer ")?)
}

struct Hello {
    name: String,
    os: String,
    knows: u32,
}

async fn read_hello(
    stream: &mut (impl Stream<Item = Result<Message, axum::Error>> + Unpin),
) -> Result<Hello, Close> {
    /// Read first, because another protocol may shape the rest differently.
    #[derive(Deserialize)]
    struct AnyHello {
        protocol: u32,
    }
    let text = timeout(HELLO_WITHIN, async {
        loop {
            match stream.next().await {
                Some(Ok(Message::Text(text))) => return Ok(text),
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(Ok(Message::Binary(_))) => return Err(Close::BadMessage("say hello first")),
                Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(Close::Lost),
            }
        }
    })
    .await
    .map_err(|_| Close::BadMessage("no hello in time"))??;
    const BAD: Close = Close::BadMessage("say hello first");
    let any: AnyHello = serde_json::from_str(&text).map_err(|_| BAD)?;
    if any.protocol != PROTOCOL {
        return Err(Close::WrongProtocol(format!(
            "this hub speaks protocol {PROTOCOL}, the agent {}: update the older one",
            any.protocol
        )));
    }
    match serde_json::from_str(&text) {
        Ok(AgentToHub::Hello {
            hostname,
            os,
            knows,
            ..
        }) => Ok(Hello {
            knows,
            name: clean_label(&hostname),
            os: clean_label(&os),
        }),
        _ => Err(BAD),
    }
}

/// Registers the key as waiting and hangs up with the matching code. The agent asks again later.
async fn stranger(hub: Hub, key: Digest32, address: String, socket: WebSocket) {
    let (sink, mut stream) = socket.split();
    let why = match read_hello(&mut stream).await {
        Err(why) => why,
        Ok(hello) => {
            let new = store::new_pending(hello.name, hello.os, address, hub.0.clock.now());
            let t = hub.0.t.clone();
            match hub
                .0
                .store
                .write(move |tx| store::enrol(tx, key, new, &t))
                .await
            {
                Ok(Enrol::Pending(code)) => Close::Pending(code),
                // The next try finds the decision.
                Ok(Enrol::Decided) => Close::GoingAway,
                Ok(Enrol::Full) => Close::TooMany("too many PCs wait for approval"),
                Err(e) => {
                    tracing::error!("enrolment failed: {e}");
                    Close::GoingAway
                }
            }
        }
    };
    say_goodbye(sink, &mut stream, why).await;
}

fn plain(unpacker: &mut Unpacker, packed: &[u8]) -> Result<Message, squeeze::Unreadable> {
    Ok(match unpacker.unpack(packed)? {
        Unpacked::Text(b) => {
            Message::Text(Utf8Bytes::try_from(b).map_err(|_| squeeze::Unreadable)?)
        }
        Unpacked::Binary(b) => Message::Binary(b),
    })
}

/// For links that never got as far as having a queue in use.
async fn say_goodbye(
    sink: SplitSink<WebSocket, Message>,
    stream: &mut (impl Stream<Item = Result<Message, axum::Error>> + Unpin),
    why: Close,
) {
    let lanes = new_lanes();
    lanes.close(why);
    write_task(lanes, sink, message, WriteTiming::never(), |_| ()).await;
    read_to_end(stream).await;
}

fn new_lanes() -> Arc<Lanes> {
    Arc::new(Lanes::new(Limits {
        stream: 256 * 1024,
        // Each stream waits by itself, so there is no common limit.
        terminal: usize::MAX,
        json: 8 << 20,
    }))
}

async fn approved(hub: Hub, pc: PcId, address: String, socket: WebSocket, small: bool) {
    let (sink, stream) = socket.split();
    let mut unpacker = small.then(|| Unpacker::new(MAX_MESSAGE));
    let mut stream = stream.map(move |m| match (m, &mut unpacker) {
        (Ok(Message::Binary(b)), Some(u)) => plain(u, &b).map_err(axum::Error::new),
        (m, _) => m,
    });
    let mut packer = small.then(Packer::new);
    let message = move |wire| {
        message(match &mut packer {
            Some(p) => p.pack(wire),
            None => wire,
        })
    };
    let link = match read_hello(&mut stream).await {
        Ok(hello) => connect(&hub, &pc, hello, address).await,
        Err(why) => Err(why),
    };
    let link = match link {
        Ok(link) => link,
        Err(why) => return say_goodbye(sink, &mut stream, why).await,
    };
    let writer = tokio::spawn(write_task(
        link.lanes.clone(),
        sink,
        message,
        WriteTiming {
            ping_every: hub.0.t.ping_every,
            stall: hub.0.t.stall,
        },
        |_| (),
    ));
    let why = tokio::select! {
        biased;
        why = link.lanes.closed() => why,
        why = read_all(&hub, &link, &mut stream) => why,
    };
    link.lanes.close(why.clone());
    link.end(&why).await;
    let _ = writer.await;
    read_to_end(&mut stream).await;
}

struct Link {
    hub: Hub,
    pc: PcId,
    serial: u64,
    lanes: Arc<Lanes>,
}

impl Drop for Link {
    /// Only matters after a panic: normally [`Link::end`] was faster.
    fn drop(&mut self) {
        let now = self.hub.0.clock.now();
        self.hub.0.routing.link_down(&self.pc, self.serial, now);
    }
}

impl Link {
    async fn end(&self, why: &Close) {
        let now = self.hub.0.clock.now();
        if self.hub.0.routing.link_down(&self.pc, self.serial, now) {
            let pc = self.pc.clone();
            let saved = self
                .hub
                .0
                .store
                .with(move |db| store::last_seen(db, &pc, now));
            if let Err(e) = saved.await {
                tracing::error!("last seen time not saved: {e}");
            }
        }
        tracing::info!(pc = %self.pc, reason = %why.reason(), "PC disconnected");
    }
}

async fn connect(hub: &Hub, pc: &PcId, hello: Hello, address: String) -> Result<Link, Close> {
    let failed = |e: HubError| {
        tracing::error!("link could not start: {e}");
        Close::GoingAway
    };
    let Hello { os, knows, .. } = hello;
    let lanes = new_lanes();
    let now = hub.0.clock.now();
    let (id, seen_os) = (pc.clone(), os.clone());
    hub.0
        .store
        .with(move |db| store::seen(db, &id, &seen_os, now))
        .await
        .map_err(failed)?;
    let up = |lanes: &Arc<Lanes>| {
        hub.0
            .routing
            .link_up(pc, os.clone(), address.clone(), knows, now, lanes.clone())
    };
    let (serial, old_address) = match up(&lanes) {
        Some(up) => up,
        None => {
            // Another process may have approved it a moment ago.
            hub.0.reload().await.map_err(failed)?;
            up(&lanes).ok_or(Close::GoingAway)?
        }
    };
    tracing::info!(pc = %pc, "PC connected");
    let link = Link {
        hub: hub.clone(),
        pc: pc.clone(),
        serial,
        lanes,
    };
    if let Some(old_address) = old_address {
        tracing::warn!(pc = %pc, old_address, new_address = address,
            "a new link with the same key replaced the one before");
        let replacement = Replacement {
            pc: pc.clone(),
            at: now,
            old_address,
            new_address: address,
        };
        let saved = hub
            .0
            .store
            .with(move |db| store::replaced(db, &replacement));
        if let Err(e) = saved.await {
            tracing::error!("replacement not saved: {e}");
        }
    }
    Ok(link)
}

async fn read_all(
    hub: &Hub,
    link: &Link,
    stream: &mut (impl Stream<Item = Result<Message, axum::Error>> + Unpin),
) -> Close {
    let decoders = Arc::new(Semaphore::new(4));
    let mut order = 0;
    loop {
        let message = match timeout(hub.0.t.dead_after, stream.next()).await {
            Err(_) | Ok(None | Some(Err(_)) | Some(Ok(Message::Close(_)))) => return Close::Lost,
            Ok(Some(Ok(m))) => m,
        };
        match message {
            Message::Binary(raw) => {
                let Ok(frame) = Frame::decode(raw) else {
                    return Close::BadMessage("malformed terminal frame");
                };
                if !hub.0.routing.deliver(&link.pc, link.serial, frame) {
                    return Close::BadMessage("not an agent frame");
                }
            }
            Message::Text(text) => {
                order += 1;
                if text.len() <= DECODE_INLINE {
                    if let Err(why) = handle(hub, &link.pc, link.serial, order, &text) {
                        return why;
                    }
                    continue;
                }
                let Ok(place) = decoders.clone().acquire_owned().await else {
                    return Close::GoingAway;
                };
                let (hub, pc, lanes) = (hub.clone(), link.pc.clone(), link.lanes.clone());
                let serial = link.serial;
                tokio::task::spawn_blocking(move || {
                    if let Err(why) = handle(&hub, &pc, serial, order, &text) {
                        lanes.close(why);
                    }
                    drop(place);
                });
            }
            Message::Ping(_) | Message::Pong(_) | Message::Close(_) => {}
        }
    }
}

fn handle(hub: &Hub, pc: &PcId, serial: u64, order: u64, text: &Utf8Bytes) -> Result<(), Close> {
    let routing = &hub.0.routing;
    match serde_json::from_str(text) {
        Ok(AgentToHub::Reply { id, result }) => routing.answered(pc, serial, id, result),
        Ok(AgentToHub::Opened { stream, result }) => routing.opened(pc, serial, stream, result),
        Ok(AgentToHub::Event { event }) => routing.event(pc, serial, order, event),
        Ok(AgentToHub::Hello { .. }) => return Err(Close::BadMessage("hello came twice")),
        Err(e) => {
            // The position only: the text may hold paths and chat names.
            tracing::warn!(pc = %pc, line = e.line(), column = e.column(), "unreadable message");
            return Err(Close::BadMessage("unknown message"));
        }
    }
    Ok(())
}
