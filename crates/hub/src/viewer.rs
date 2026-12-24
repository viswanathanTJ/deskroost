//! One browser's WebSocket.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use axum::{
    extract::{
        State,
        ws::{Message, Utf8Bytes, WebSocket, WebSocketUpgrade},
    },
    response::Response,
};
use bytes::Bytes;
use deskroost_proto::{ApiError, Frame, FrameBody, HubToViewer, ViewerToHub};
use futures_util::{Stream, StreamExt};
use tokio::time::timeout;

use crate::{
    Hub,
    closing::Close,
    lanes::{CHUNK, Lanes, Limits, Wire, WriteTiming, read_to_end, write_task},
    routing::json,
    secret::Digest32,
    squeeze::{self, Packer},
    web::{Session, close_frame},
};

const MAX_BINARY: usize = 1 << 20;
const MAX_TEXT: usize = 64 * 1024;
const SCREEN_PAUSE: Duration = Duration::from_millis(100);
/// Answers a slow viewer may leave unread before it is cut off.
const MAX_JSON: usize = 32 << 20;

pub(crate) async fn upgrade(
    State(hub): State<Hub>,
    Session(session): Session,
    ws: WebSocketUpgrade,
) -> Response {
    ws.protocols([squeeze::BROWSER])
        .max_message_size(MAX_BINARY)
        .max_frame_size(MAX_BINARY)
        .read_buffer_size(16 * 1024)
        .on_upgrade(move |socket| run(hub, session, socket))
}

/// Text built by us is UTF-8 already; a failure would be a bug and shows as an empty message.
pub(crate) fn message(wire: Wire) -> Message {
    match wire {
        Wire::Text(b) => Message::Text(Utf8Bytes::try_from(b).unwrap_or_default()),
        Wire::Binary(b) => Message::Binary(b),
        Wire::Ping => Message::Ping(Bytes::new()),
        Wire::Close(why) => Message::Close(Some(close_frame(&why))),
    }
}

async fn run(hub: Hub, session: Digest32, socket: WebSocket) {
    let t = &hub.0.t;
    let lanes = Arc::new(Lanes::new(Limits {
        stream: t.viewer_stream_bytes,
        terminal: t.viewer_terminal_bytes,
        json: MAX_JSON,
    }));
    let used = Arc::new(AtomicBool::new(false));
    let mut packer = socket.protocol().is_some().then(Packer::new);
    let mut message = move |wire| {
        message(match &mut packer {
            Some(p) => p.pack_for_browser(wire),
            None => wire,
        })
    };
    let (sink, mut stream) = socket.split();
    let timing = WriteTiming {
        ping_every: t.ping_every,
        stall: t.stall,
    };
    let routing = &hub.0.routing;
    let id = match routing.viewer_up(session, lanes.clone(), used.clone()) {
        Ok(id) => id,
        Err(why) => {
            lanes.close(why);
            write_task(lanes, sink, &mut message, WriteTiming::never(), |_| ()).await;
            return read_to_end(&mut stream).await;
        }
    };
    let viewer = Arc::new(Viewer {
        hub: hub.clone(),
        id,
        lanes: lanes.clone(),
    });
    let registered = Registered(viewer.clone());
    // A logout between the check and the registration above would otherwise miss this socket. The
    // writer starts later, so such a socket gets nothing but the close message.
    match hub.0.session_valid(session).await {
        Ok(true) => {}
        Ok(false) => lanes.close(Close::SessionEnded),
        Err(e) => {
            tracing::error!("session check failed: {e}");
            lanes.close(Close::GoingAway);
        }
    }
    let asker = viewer.clone();
    let writer = tokio::spawn(write_task(
        lanes.clone(),
        sink,
        message,
        timing,
        move |stream| asker.ask_for_screen(stream),
    ));
    let why = tokio::select! {
        biased;
        why = lanes.closed() => why,
        why = viewer.read_all(&mut stream, &used) => why,
    };
    lanes.close(why);
    drop(registered);
    let _ = writer.await;
    read_to_end(&mut stream).await;
}

struct Viewer {
    hub: Hub,
    id: u64,
    lanes: Arc<Lanes>,
}

/// Frees the place even if the task panics.
struct Registered(Arc<Viewer>);

impl Drop for Registered {
    fn drop(&mut self) {
        self.0.hub.0.routing.viewer_down(self.0.id);
    }
}

impl Viewer {
    async fn read_all(
        &self,
        stream: &mut (impl Stream<Item = Result<Message, axum::Error>> + Unpin),
        used: &AtomicBool,
    ) -> Close {
        loop {
            let message = match timeout(self.hub.0.t.dead_after, stream.next()).await {
                Err(_) | Ok(None | Some(Err(_)) | Some(Ok(Message::Close(_)))) => {
                    return Close::Lost;
                }
                Ok(Some(Ok(m))) => m,
            };
            match message {
                Message::Text(text) => {
                    used.store(true, Ordering::Relaxed);
                    if text.len() > MAX_TEXT {
                        return Close::BadMessage("message too long");
                    }
                    match serde_json::from_str(&text) {
                        Ok(m) => self.handle(m),
                        Err(_) => return Close::BadMessage("unknown message"),
                    }
                }
                Message::Binary(raw) => {
                    used.store(true, Ordering::Relaxed);
                    let Ok(frame) = Frame::decode(raw) else {
                        return Close::BadMessage("malformed terminal frame");
                    };
                    match frame.body {
                        FrameBody::Input(data) if data.is_empty() => {}
                        FrameBody::Input(data) => {
                            let part = |data, _| FrameBody::Input(data);
                            self.input(frame.stream, data, part).await;
                        }
                        FrameBody::Paste { data, last } => {
                            let part = |data, at_end| FrameBody::Paste {
                                last: last && at_end,
                                data,
                            };
                            self.input(frame.stream, data, part).await;
                        }
                        FrameBody::Resync => self.resync(frame.stream),
                        FrameBody::Size(size) => {
                            let part = |_, _| FrameBody::Size(size);
                            self.input(frame.stream, Bytes::new(), part).await;
                        }
                        _ => return Close::BadMessage("not a viewer frame"),
                    }
                }
                Message::Ping(_) | Message::Pong(_) | Message::Close(_) => {}
            }
        }
    }

    /// Waits when the PC is slower than the typing, which holds back this viewer only.
    /// `part` gets each piece and whether it is the final one. Empty data makes one empty piece.
    async fn input(&self, stream: u32, mut data: Bytes, part: impl Fn(Bytes, bool) -> FrameBody) {
        loop {
            let piece = data.split_to(data.len().min(CHUNK));
            let at_end = data.is_empty();
            // Looked up for each part: the stream may end while a long paste waits.
            let Some((link, link_stream)) = self.hub.0.routing.stream_target(self.id, stream)
            else {
                return self.say_closed(stream);
            };
            let sent = link.push_when_room(link_stream, part(piece, at_end));
            if sent.await.is_err() {
                // The link is gone; ending it has already sent `Closed`.
                return;
            }
            if at_end {
                return;
            }
        }
    }

    fn resync(&self, stream: u32) {
        match self.hub.0.routing.stream_target(self.id, stream) {
            Some((link, link_stream)) => link.push_resync(link_stream),
            None => self.say_closed(stream),
        }
    }

    /// After lost output. Each new screen costs tmux a capture, so a pane that floods faster than
    /// the browser reads gets a few per second, not hundreds.
    fn ask_for_screen(&self, stream: u32) {
        let (routing, viewer) = (self.hub.0.routing.clone(), self.id);
        tokio::spawn(async move {
            tokio::time::sleep(SCREEN_PAUSE).await;
            if let Some((link, link_stream)) = routing.stream_target(viewer, stream) {
                link.push_resync(link_stream);
            }
        });
    }

    /// The viewer types into a stream that does not exist (any more): say so, never swallow it.
    fn say_closed(&self, stream: u32) {
        let body = FrameBody::Closed;
        let frame = Frame { stream, body }.encode();
        self.lanes.push_json(None, Wire::Binary(frame));
    }

    fn handle(&self, message: ViewerToHub) {
        let routing = &self.hub.0.routing;
        match message {
            ViewerToHub::Watch { pc } => routing.watch(self.id, pc),
            ViewerToHub::Close { stream } => routing.close_stream(self.id, stream),
            ViewerToHub::Open { stream, pc, pane } => {
                match routing.open(self.id, stream, &pc, pane) {
                    Ok((link, link_stream)) => {
                        let (routing, wait) = (routing.clone(), self.hub.0.t.request_timeout);
                        tokio::spawn(async move {
                            tokio::time::sleep(wait).await;
                            routing.open_timed_out(&pc, link, link_stream);
                        });
                    }
                    Err(e) => {
                        let result = Err(e);
                        let m = json(&HubToViewer::Opened { stream, result });
                        self.lanes.push_json(None, Wire::Text(m));
                    }
                }
            }
            ViewerToHub::Request { id, pc, req } => {
                let waiting = match routing.request(self.id, &pc, req) {
                    Ok(w) => w,
                    Err(e) => {
                        let m = json(&HubToViewer::Reply { id, result: Err(e) });
                        return self.lanes.push_json(None, Wire::Text(m));
                    }
                };
                let (routing, wait) = (routing.clone(), self.hub.0.t.request_timeout);
                let (lanes, viewer) = (self.lanes.clone(), self.id);
                // Its own task, so encoding a long history never holds up a terminal.
                tokio::spawn(async move {
                    let result = match timeout(wait, waiting.answer).await {
                        Ok(Ok(result)) => result,
                        Ok(Err(_)) => Err(ApiError::Offline),
                        Err(_) => Err(ApiError::Unavailable(
                            "this PC did not answer in time".into(),
                        )),
                    };
                    let m = json(&HubToViewer::Reply { id, result });
                    lanes.push_json(None, Wire::Text(m));
                    routing.request_done(viewer, &pc, waiting.link, waiting.request);
                });
            }
        }
    }
}
