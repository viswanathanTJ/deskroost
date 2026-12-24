//! The outgoing side of a WebSocket: which message goes next, and what happens when the other end
//! is slow.
//!
//! Each terminal stream has its own small queue, served in turn, so one busy pane delays another
//! by one chunk at most. JSON waits behind terminals but still gets a turn during a flood.

use std::{
    collections::{HashMap, VecDeque},
    fmt::Display,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use bytes::{Bytes, BytesMut};
use deskroost_proto::{Frame, FrameBody};
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use tokio::{
    sync::{Notify, watch},
    time::{MissedTickBehavior, interval, timeout},
};

use crate::closing::Close;

/// Largest piece of terminal data sent in one message.
pub(crate) const CHUNK: usize = 32 * 1024;
/// Terminal messages sent in a row while JSON waits.
const TERMINAL_RUN: u32 = 16;
/// Counted per queued message, so many tiny ones cannot outgrow the byte limits.
const OVERHEAD: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Wire {
    /// Always UTF-8.
    Text(Bytes),
    Binary(Bytes),
    Ping,
    Close(Close),
}

/// JSON that replaces an older unsent one of the same kind: only the newest state matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    Pcs,
    Event(u8),
}

pub(crate) struct Limits {
    pub stream: usize,
    pub terminal: usize,
    pub json: usize,
}

pub(crate) struct Lanes {
    inner: Mutex<Inner>,
    limits: Limits,
    ready: Notify,
    room: Notify,
    closed: watch::Sender<Option<Close>>,
}

#[derive(Default)]
struct Inner {
    json: VecDeque<(Option<Slot>, Wire)>,
    json_bytes: usize,
    streams: HashMap<u32, Lane>,
    /// Streams with something to send, next one first.
    turn: VecDeque<u32>,
    terminal_bytes: usize,
    run: u32,
    closed: bool,
}

#[derive(Default)]
struct Lane {
    items: VecDeque<Item>,
    /// Without snapshots, which are always let in.
    bytes: usize,
    flow: Flow,
    /// Has a place in `turn`.
    listed: bool,
}

#[derive(Default, PartialEq, Clone, Copy)]
enum Flow {
    #[default]
    Live,
    /// Output was lost. A new screen is asked for once the queue is empty, which means the other
    /// end reads again.
    Lost,
    /// Asked. Output is useless until the new screen comes.
    AwaitingScreen,
}

enum Item {
    Text(Bytes),
    Output(BytesMut),
    Other(FrameBody),
}

impl Item {
    fn is_data(&self) -> bool {
        matches!(
            self,
            Self::Output(_)
                | Self::Other(
                    FrameBody::Input(_) | FrameBody::Paste { .. } | FrameBody::Snapshot { .. }
                )
        )
    }

    fn cost(&self) -> usize {
        OVERHEAD
            + match self {
                Self::Text(b) | Self::Other(FrameBody::Input(b)) => b.len(),
                Self::Output(b) => b.len(),
                Self::Other(FrameBody::Paste { data, .. } | FrameBody::Snapshot { data, .. }) => {
                    data.len()
                }
                Self::Other(_) => 0,
            }
    }

    fn counts_for_stream(&self) -> bool {
        !matches!(self, Self::Other(FrameBody::Snapshot { .. }))
    }
}

pub(crate) enum Next {
    Send(Wire),
    /// This stream lost output and can take a new screen now.
    AskForScreen(u32),
}

/// The connection is closing; nothing more can be queued.
#[derive(Debug)]
pub(crate) struct Gone;

impl Inner {
    fn list(&mut self, id: u32) {
        let s = self.streams.entry(id).or_default();
        if !s.listed {
            s.listed = true;
            self.turn.push_back(id);
        }
    }

    fn enqueue(&mut self, id: u32, item: Item) {
        let s = self.streams.entry(id).or_default();
        let cost = item.cost();
        if item.counts_for_stream() {
            s.bytes += cost;
        }
        self.terminal_bytes += cost;
        s.items.push_back(item);
        self.list(id);
    }

    fn forget(&mut self, id: u32) {
        if let Some(s) = self.streams.remove(&id) {
            self.terminal_bytes -= s.items.iter().map(Item::cost).sum::<usize>();
            self.turn.retain(|t| *t != id);
        }
    }

    /// Removes queued data but keeps answers such as `Opened`.
    fn discard_data(&mut self, id: u32) {
        let Some(s) = self.streams.get_mut(&id) else {
            return;
        };
        let (mut all, mut counted) = (0, 0);
        s.items.retain(|i| {
            if i.is_data() {
                all += i.cost();
                counted += if i.counts_for_stream() { i.cost() } else { 0 };
            }
            !i.is_data()
        });
        s.bytes -= counted;
        self.terminal_bytes -= all;
    }

    /// Drops output from now on. What is queued is still sent: under a flood, clearing it could
    /// remove every new screen before its turn, and the viewer would see nothing at all.
    fn lose(&mut self, id: u32) {
        self.streams.entry(id).or_default().flow = Flow::Lost;
        self.list(id);
    }

    fn set_live(&mut self, id: u32) {
        if let Some(s) = self.streams.get_mut(&id) {
            s.flow = Flow::Live;
        }
    }

    fn append_output(&mut self, id: u32, data: &[u8]) {
        for part in data.chunks(CHUNK) {
            if let Some(s) = self.streams.get_mut(&id)
                && let Some(Item::Output(last)) = s.items.back_mut()
                && last.len() + part.len() <= CHUNK
            {
                last.extend_from_slice(part);
                s.bytes += part.len();
                self.terminal_bytes += part.len();
                continue;
            }
            // Copied on purpose: a slice would keep the whole receive buffer alive.
            self.enqueue(id, Item::Output(BytesMut::from(part)));
        }
    }

    fn next(&mut self) -> Option<Next> {
        let json_turn = !self.json.is_empty() && (self.turn.is_empty() || self.run >= TERMINAL_RUN);
        if json_turn {
            self.run = 0;
            let (_, wire) = self.json.pop_front()?;
            self.json_bytes -= wire_cost(&wire);
            return Some(Next::Send(wire));
        }
        let (id, item) = loop {
            let id = self.turn.pop_front()?;
            let Some(s) = self.streams.get_mut(&id) else {
                continue;
            };
            s.listed = false;
            if let Some(item) = s.items.pop_front() {
                break (id, item);
            }
            match s.flow {
                Flow::Live => drop(self.streams.remove(&id)),
                Flow::Lost => {
                    s.flow = Flow::AwaitingScreen;
                    return Some(Next::AskForScreen(id));
                }
                Flow::AwaitingScreen => {}
            }
        };
        self.run = self.run.saturating_add(1);
        let cost = item.cost();
        self.terminal_bytes -= cost;
        let s = self.streams.get_mut(&id)?;
        if item.counts_for_stream() {
            s.bytes -= cost;
        }
        if !s.items.is_empty() || s.flow == Flow::Lost {
            self.list(id);
        } else if s.flow == Flow::Live {
            self.streams.remove(&id);
        }
        let body = match item {
            Item::Text(t) => return Some(Next::Send(Wire::Text(t))),
            Item::Output(b) => FrameBody::Output(b.freeze()),
            Item::Other(b) => b,
        };
        Some(Next::Send(Wire::Binary(
            Frame { stream: id, body }.encode(),
        )))
    }
}

fn wire_cost(w: &Wire) -> usize {
    OVERHEAD
        + match w {
            Wire::Text(b) | Wire::Binary(b) => b.len(),
            Wire::Ping | Wire::Close(_) => 0,
        }
}

impl Lanes {
    pub fn new(limits: Limits) -> Self {
        Self {
            inner: Mutex::default(),
            limits,
            ready: Notify::new(),
            room: Notify::new(),
            closed: watch::Sender::new(None),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // ---- JSON lane

    /// Nothing here may be dropped, so a full queue closes the connection.
    pub fn push_json(&self, slot: Option<Slot>, wire: Wire) {
        let full = {
            let mut q = self.lock();
            if q.closed {
                return;
            }
            if let Some(old) = q
                .json
                .iter_mut()
                .find(|(s, _)| slot.is_some() && *s == slot)
            {
                let change = (wire_cost(&old.1), wire_cost(&wire));
                old.1 = wire;
                q.json_bytes = q.json_bytes - change.0 + change.1;
                return;
            }
            q.json_bytes += wire_cost(&wire);
            q.json.push_back((slot, wire));
            q.json.len() > 1 && q.json_bytes > self.limits.json
        };
        if full {
            self.close(Close::TooSlow);
        }
        self.ready.notify_one();
    }

    /// For answers whose producer can wait.
    pub async fn push_json_when_room(&self, text: Bytes) -> Result<(), Gone> {
        self.when(|q| {
            let fits = q.json.is_empty() || q.json_bytes + text.len() <= self.limits.json;
            if fits {
                let wire = Wire::Text(text.clone());
                q.json_bytes += wire_cost(&wire);
                q.json.push_back((None, wire));
            }
            fits
        })
        .await
    }

    /// Events of a PC that is no longer watched must not arrive late.
    pub fn forget_events(&self) {
        let mut q = self.lock();
        let mut freed = 0;
        q.json.retain(|(slot, wire)| {
            let event = matches!(slot, Some(Slot::Event(_)));
            if event {
                freed += wire_cost(wire);
            }
            !event
        });
        q.json_bytes -= freed;
    }

    // ---- terminal lane

    /// JSON that must keep its place among the frames of one stream: `Open`, `Opened`, `Close`.
    pub fn push_text(&self, stream: u32, text: Bytes) {
        self.push_item(stream, Item::Text(text));
    }

    pub fn push_resync(&self, stream: u32) {
        let mut q = self.lock();
        let asked = q.streams.get(&stream).is_some_and(|s| {
            s.items
                .iter()
                .any(|i| matches!(i, Item::Other(FrameBody::Resync)))
        });
        if !asked && !q.closed {
            q.enqueue(stream, Item::Other(FrameBody::Resync));
            drop(q);
            self.ready.notify_one();
        }
    }

    fn push_item(&self, stream: u32, item: Item) {
        let mut q = self.lock();
        if !q.closed {
            q.enqueue(stream, item);
            drop(q);
            self.ready.notify_one();
        }
    }

    /// Never waits. When the other end is slow, output is lost and a new screen is asked for.
    pub fn push_or_lose(&self, stream: u32, body: FrameBody) {
        let mut q = self.lock();
        if q.closed {
            return;
        }
        let flow = q.streams.get(&stream).map_or(Flow::Live, |s| s.flow);
        match body {
            FrameBody::Closed => {
                q.set_live(stream);
                q.enqueue(stream, Item::Other(FrameBody::Closed));
            }
            FrameBody::Snapshot { .. } => {
                // It replaces the whole screen, so older data for this stream is not needed.
                q.discard_data(stream);
                let item = Item::Other(copied(body));
                if q.terminal_bytes > 0 && q.terminal_bytes + item.cost() > self.limits.terminal {
                    q.lose(stream);
                } else {
                    q.set_live(stream);
                    q.enqueue(stream, item);
                }
            }
            FrameBody::Output(data) => {
                if flow != Flow::Live {
                    return;
                }
                let queued = q.streams.get(&stream).map_or(0, |s| s.bytes);
                let fits = queued + data.len() + OVERHEAD <= self.limits.stream
                    && q.terminal_bytes + data.len() + OVERHEAD <= self.limits.terminal;
                if fits || q.terminal_bytes == 0 {
                    q.append_output(stream, &data);
                } else {
                    q.lose(stream);
                }
            }
            FrameBody::Input(_)
            | FrameBody::Paste { .. }
            | FrameBody::Resync
            | FrameBody::Size(_) => return,
        }
        drop(q);
        self.ready.notify_one();
    }

    /// Waits for room in this stream only. Nothing is ever lost.
    pub async fn push_when_room(&self, stream: u32, body: FrameBody) -> Result<(), Gone> {
        if let FrameBody::Output(data) = body {
            for part in data.chunks(CHUNK) {
                self.when(|q| {
                    let fits = self.stream_has_room(q, stream, part.len());
                    if fits {
                        q.append_output(stream, part);
                    }
                    fits
                })
                .await?;
            }
            return Ok(());
        }
        let mut item = Some(Item::Other(copied(body)));
        self.when(|q| {
            let cost = item.as_ref().map_or(0, Item::cost);
            let fits = self.stream_has_room(q, stream, cost);
            if fits && let Some(item) = item.take() {
                q.enqueue(stream, item);
            }
            fits
        })
        .await
    }

    fn stream_has_room(&self, q: &Inner, stream: u32, more: usize) -> bool {
        let queued = q.streams.get(&stream).map_or(0, |s| s.bytes);
        queued == 0 || queued + more <= self.limits.stream
    }

    /// Forgets a stream and everything queued for it.
    pub fn drop_stream(&self, stream: u32) {
        self.lock().forget(stream);
        self.room.notify_waiters();
    }

    /// Replaces everything queued for a stream by its last message. One step: between dropping
    /// and queueing, a waiting push would find room and get its input in front of `last`.
    pub fn end_stream(&self, stream: u32, last: Bytes) {
        {
            let mut q = self.lock();
            if q.closed {
                return;
            }
            q.forget(stream);
            q.enqueue(stream, Item::Text(last));
        }
        self.room.notify_waiters();
        self.ready.notify_one();
    }

    /// Something of this stream is not sent yet.
    pub fn has_queued(&self, stream: u32) -> bool {
        self.lock().streams.contains_key(&stream)
    }

    // ---- both

    async fn when(&self, mut try_push: impl FnMut(&mut Inner) -> bool) -> Result<(), Gone> {
        loop {
            let room = self.room.notified();
            tokio::pin!(room);
            room.as_mut().enable();
            {
                let mut q = self.lock();
                if q.closed {
                    return Err(Gone);
                }
                if try_push(&mut q) {
                    drop(q);
                    self.ready.notify_one();
                    return Ok(());
                }
            }
            room.await;
        }
    }

    pub async fn next(&self) -> Next {
        loop {
            let next = self.lock().next();
            if let Some(next) = next {
                self.room.notify_waiters();
                return next;
            }
            self.ready.notified().await;
        }
    }

    /// The first reason wins. Frees the queues and wakes everyone who waits.
    pub fn close(&self, why: Close) {
        {
            let mut q = self.lock();
            if q.closed {
                return;
            }
            *q = Inner {
                closed: true,
                ..Inner::default()
            };
        }
        self.closed.send_replace(Some(why));
        self.room.notify_waiters();
    }

    pub async fn closed(&self) -> Close {
        let mut rx = self.closed.subscribe();
        let why = rx.wait_for(Option::is_some).await.map(|why| why.clone());
        why.ok().flatten().unwrap_or(Close::GoingAway)
    }
}

fn copied(body: FrameBody) -> FrameBody {
    match body {
        FrameBody::Input(b) => FrameBody::Input(Bytes::copy_from_slice(&b)),
        FrameBody::Paste { last, data } => FrameBody::Paste {
            last,
            data: Bytes::copy_from_slice(&data),
        },
        FrameBody::Snapshot { cols, rows, data } => FrameBody::Snapshot {
            cols,
            rows,
            data: Bytes::copy_from_slice(&data),
        },
        other => other,
    }
}

pub(crate) struct WriteTiming {
    pub ping_every: Duration,
    pub stall: Duration,
}

impl WriteTiming {
    /// For a connection that only says why it closes.
    pub fn never() -> Self {
        let (ping_every, stall) = (Duration::from_secs(60), Duration::from_secs(1));
        Self { ping_every, stall }
    }
}

/// Owns the sending half until the connection ends, then says why.
///
/// Must be its own task: in one task with the reader, a reader that always finds more input would
/// use up the task's turn and nothing would be sent.
pub(crate) async fn write_task<S, M>(
    lanes: Arc<Lanes>,
    mut sink: S,
    mut message: impl FnMut(Wire) -> M,
    timing: WriteTiming,
    ask_for_screen: impl Fn(u32),
) where
    S: Sink<M> + Unpin,
    S::Error: Display,
{
    let failed = tokio::select! {
        biased;
        _ = lanes.closed() => None,
        why = write_all(&lanes, &mut sink, &mut message, &timing, ask_for_screen) => Some(why),
    };
    if let Some(why) = failed {
        lanes.close(why);
    }
    let why = lanes.closed().await;
    if why != Close::Lost {
        // Best effort: a stuck or dead peer cannot be told.
        let bye = sink.send(message(Wire::Close(why)));
        let _ = timeout(Duration::from_secs(1), bye).await;
    }
}

/// Until the socket fails or the other end stops reading for `stall`.
async fn write_all<S, M>(
    lanes: &Lanes,
    sink: &mut S,
    mut message: impl FnMut(Wire) -> M,
    timing: &WriteTiming,
    ask_for_screen: impl Fn(u32),
) -> Close
where
    S: Sink<M> + Unpin,
    S::Error: Display,
{
    let mut ping = interval(timing.ping_every);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let wire = tokio::select! {
            biased;
            _ = ping.tick() => Wire::Ping,
            next = lanes.next() => match next {
                Next::Send(wire) => wire,
                Next::AskForScreen(stream) => {
                    ask_for_screen(stream);
                    continue;
                }
            },
        };
        match timeout(timing.stall, sink.send(message(wire))).await {
            Err(_) => return Close::TooSlow,
            Ok(Err(e)) => {
                tracing::debug!("socket write failed: {e}");
                return Close::Lost;
            }
            Ok(Ok(())) => {}
        }
    }
}

/// Closing a socket with unread data resets it, which could destroy our last message.
pub(crate) async fn read_to_end<T>(stream: &mut (impl Stream<Item = T> + Unpin)) {
    let rest = async { while stream.next().await.is_some() {} };
    let _ = timeout(Duration::from_secs(1), rest).await;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn lanes(stream: usize, terminal: usize) -> Lanes {
        Lanes::new(Limits {
            stream,
            terminal,
            json: 1000,
        })
    }

    fn out(b: &[u8]) -> FrameBody {
        FrameBody::Output(Bytes::copy_from_slice(b))
    }

    fn screen(b: &[u8]) -> FrameBody {
        FrameBody::Snapshot {
            cols: 1,
            rows: 1,
            data: Bytes::copy_from_slice(b),
        }
    }

    /// Everything that would be written now, in a readable form.
    fn drain(l: &Lanes) -> Vec<String> {
        let mut seen = vec![];
        loop {
            let Some(next) = l.lock().next() else {
                return seen;
            };
            seen.push(match next {
                Next::AskForScreen(s) => format!("ask {s}"),
                Next::Send(Wire::Text(t)) => String::from_utf8(t.to_vec()).unwrap(),
                Next::Send(Wire::Binary(b)) => {
                    let f = Frame::decode(b).unwrap();
                    let text = |b: &Bytes| String::from_utf8(b.to_vec()).unwrap();
                    match &f.body {
                        FrameBody::Output(b) => format!("{} out {}", f.stream, text(b)),
                        FrameBody::Snapshot { data, .. } => {
                            format!("{} screen {}", f.stream, text(data))
                        }
                        FrameBody::Closed => format!("{} closed", f.stream),
                        other => format!("{} {other:?}", f.stream),
                    }
                }
                Next::Send(other) => format!("{other:?}"),
            });
        }
    }

    #[test]
    fn terminals_go_first_and_take_turns() {
        let l = lanes(1 << 20, 1 << 20);
        l.push_json(None, Wire::Text("{}".into()));
        l.push_or_lose(1, out(&[b'a'; CHUNK]));
        l.push_or_lose(1, out(b"b"));
        l.push_or_lose(2, out(b"key"));
        let got = drain(&l);
        assert!(got[0].starts_with("1 out a"));
        assert_eq!(got[1..], ["2 out key", "1 out b", "{}"]);
    }

    #[test]
    fn json_gets_a_turn_during_a_flood() {
        let l = lanes(1 << 30, 1 << 30);
        for _ in 0..100 {
            l.push_or_lose(1, out(&[b'x'; CHUNK]));
        }
        l.push_json(None, Wire::Text("{}".into()));
        let at = drain(&l).iter().position(|m| m == "{}").unwrap();
        assert_eq!(at, TERMINAL_RUN as usize);
    }

    #[test]
    fn a_slow_reader_loses_output_and_gets_one_new_screen() {
        let l = lanes(200, 10_000);
        l.push_text(1, "opened".into());
        for _ in 0..50 {
            l.push_or_lose(1, out(b"0123456789"));
            l.push_or_lose(2, out(b"x"));
        }
        let got = drain(&l);
        assert_eq!(got.iter().filter(|m| *m == "ask 1").count(), 1, "{got:?}");
        assert_eq!(got[0], "opened");
        assert!(got.iter().any(|m| m.starts_with("2 out")), "{got:?}");
        l.push_or_lose(1, out(b"useless"));
        assert!(drain(&l).is_empty());
        l.push_or_lose(1, screen(b"new"));
        l.push_or_lose(1, out(b"live"));
        assert_eq!(drain(&l), ["1 screen new", "1 out live"]);
        assert_eq!(l.lock().terminal_bytes, 0);
        assert!(l.lock().streams.is_empty());
    }

    #[test]
    fn closed_is_never_lost_and_a_screen_replaces_older_output() {
        let l = lanes(100, 10_000);
        l.push_or_lose(1, out(&[b'x'; 90]));
        l.push_or_lose(1, out(&[b'x'; 90]));
        l.push_or_lose(1, FrameBody::Closed);
        l.push_or_lose(2, out(b"old"));
        l.push_or_lose(2, screen(b"new"));
        let x = "x".repeat(90);
        assert_eq!(
            drain(&l),
            [
                format!("1 out {x}"),
                "2 screen new".into(),
                "1 closed".into()
            ]
        );
        l.push_or_lose(3, out(&[b'x'; 90]));
        l.push_or_lose(3, out(&[b'x'; 90]));
        l.push_or_lose(3, screen(b"early"));
        assert_eq!(drain(&l), ["3 screen early"]);
        assert_eq!(l.lock().terminal_bytes, 0);
    }

    #[test]
    fn only_the_newest_state_is_kept() {
        let l = lanes(100, 100);
        l.push_json(Some(Slot::Pcs), Wire::Text("old".into()));
        l.push_json(Some(Slot::Event(1)), Wire::Text("event".into()));
        l.push_json(Some(Slot::Pcs), Wire::Text("new".into()));
        l.forget_events();
        assert_eq!(drain(&l), ["new"]);
        assert_eq!(l.lock().json_bytes, 0);
    }

    #[test]
    fn a_flood_cannot_push_out_a_new_screen_before_it_is_sent() {
        let l = lanes(200, 10_000);
        l.push_or_lose(1, screen(b"new"));
        for _ in 0..50 {
            l.push_or_lose(1, out(b"0123456789"));
        }
        let got = drain(&l);
        assert_eq!(got[0], "1 screen new");
        assert_eq!(got.last().unwrap(), "ask 1");
    }

    #[tokio::test]
    async fn a_waiting_push_keeps_order_and_ends_on_close() {
        let l = lanes(100, 1000);
        for i in 0..2 {
            let body = FrameBody::Input(Bytes::from(vec![i; 30]));
            timeout(Duration::from_millis(50), l.push_when_room(1, body))
                .await
                .ok();
        }
        assert_eq!(l.lock().streams[&1].items.len(), 1);
        let blocked = l.push_when_room(1, FrameBody::Input(Bytes::from_static(b"z")));
        let (r, ()) = tokio::join!(blocked, async {
            tokio::task::yield_now().await;
            l.close(Close::Revoked);
        });
        assert!(r.is_err());
        assert_eq!(l.closed().await, Close::Revoked);
    }
}
