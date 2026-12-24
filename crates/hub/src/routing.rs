//! Who is connected and where each message goes. One lock guards it all, held only for short,
//! non-blocking work, so a viewer, a stream and a link always disappear together.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use bytes::Bytes;
use deskroost_proto::{
    AgentEvent, AgentReply, AgentReq, ApiError, Frame, FrameBody, HubToAgent, HubToViewer, PaneId,
    PcId, PcInfo,
};
use tokio::sync::oneshot;

use crate::{
    Tuning,
    closing::Close,
    lanes::{Lanes, Slot, Wire},
    secret::Digest32,
};

pub(crate) type ReplyResult = Result<AgentReply, ApiError>;

pub(crate) struct Routing {
    state: Mutex<State>,
    t: Arc<Tuning>,
}

#[derive(Default)]
struct State {
    pcs: BTreeMap<PcId, Pc>,
    viewers: BTreeMap<u64, Viewer>,
    last_serial: u64,
    stopping: bool,
}

struct Pc {
    info: PcInfo,
    link: Option<Link>,
}

struct Link {
    /// Tells this link from a later one of the same PC.
    serial: u64,
    address: String,
    /// Questions newer than this would make it hang up.
    knows: u32,
    lanes: Arc<Lanes>,
    last_stream: u32,
    last_request: u64,
    waiting: HashMap<u64, oneshot::Sender<ReplyResult>>,
    streams: HashMap<u32, Route>,
    /// Closed streams whose last input may still wait in `lanes`.
    ending: Vec<Ending>,
    newest_event: [u64; AgentEvent::KINDS],
}

impl Link {
    fn can_read(&self, req: &AgentReq) -> Result<(), ApiError> {
        if req.since() > self.knows {
            return Err(ApiError::Unavailable(
                "DeskRoost on this PC is too old for this. Update it there".into(),
            ));
        }
        Ok(())
    }

    fn ask(&mut self, req: AgentReq) -> Waiting {
        self.last_request += 1;
        let request = self.last_request;
        let (tx, answer) = oneshot::channel();
        self.waiting.insert(request, tx);
        let message = json(&HubToAgent::Request { id: request, req });
        self.lanes.push_json(None, Wire::Text(message));
        Waiting {
            answer,
            link: self.serial,
            request,
        }
    }
}

struct Ending {
    stream: u32,
    viewer: u64,
    session: Digest32,
}

struct Route {
    viewer: u64,
    session: Digest32,
    stream: u32,
    opened: bool,
}

struct Viewer {
    session: Digest32,
    lanes: Arc<Lanes>,
    used: Arc<AtomicBool>,
    watching: Option<PcId>,
    /// Its own stream id to the PC and the id on that link.
    streams: HashMap<u32, (PcId, u32)>,
    in_flight: usize,
}

/// Removes a request of the hub itself from the link, also when its caller goes away.
struct Forget<'a>(&'a Routing, &'a PcId, u64, u64);

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        if let Some(l) = self.0.lock().link(self.1, self.2) {
            l.waiting.remove(&self.3);
        }
    }
}

/// Where a request waits for its answer.
pub(crate) struct Waiting {
    pub answer: oneshot::Receiver<ReplyResult>,
    pub link: u64,
    pub request: u64,
}

pub(crate) fn json(message: &impl serde::Serialize) -> Bytes {
    serde_json::to_vec(message).map_or_else(
        |e| {
            tracing::error!("message could not be encoded: {e}");
            Bytes::from_static(b"{}")
        },
        Bytes::from,
    )
}

impl State {
    fn serial(&mut self) -> u64 {
        self.last_serial += 1;
        self.last_serial
    }

    fn pcs_message(&self) -> Wire {
        Wire::Text(json(&HubToViewer::Pcs {
            pcs: self.pcs.values().map(|p| p.info.clone()).collect(),
        }))
    }

    fn announce_pcs(&self) {
        let message = self.pcs_message();
        for v in self.viewers.values() {
            v.lanes.push_json(Some(Slot::Pcs), message.clone());
        }
    }

    fn is_watched(&self, pc: &PcId) -> bool {
        self.viewers
            .values()
            .any(|v| v.watching.as_ref() == Some(pc))
    }

    fn tell_watched(&self, pc: &PcId, watched: bool) {
        if let Some(link) = self.pcs.get(pc).and_then(|p| p.link.as_ref()) {
            let message = json(&HubToAgent::Watched { watched });
            link.lanes.push_json(None, Wire::Text(message));
        }
    }

    fn watch(&mut self, viewer: u64, pc: Option<PcId>) {
        let Some(v) = self.viewers.get_mut(&viewer) else {
            return;
        };
        let new = pc.filter(|pc| self.pcs.contains_key(pc));
        let old = v.watching.take();
        if old == new {
            v.watching = new;
            return;
        }
        v.lanes.forget_events();
        if let Some(old) = &old
            && !self.is_watched(old)
        {
            self.tell_watched(old, false);
        }
        if let Some(new) = &new
            && !self.is_watched(new)
        {
            self.tell_watched(new, true);
        }
        if let Some(v) = self.viewers.get_mut(&viewer) {
            v.watching = new;
        }
    }

    fn link(&mut self, pc: &PcId, serial: u64) -> Option<&mut Link> {
        self.pcs
            .get_mut(pc)?
            .link
            .as_mut()
            .filter(|l| l.serial == serial)
    }

    /// Ends a link: its viewers get `Closed`, its requests `Offline` when `waiting` is dropped.
    fn cut_link(&mut self, pc: &PcId, why: Close) {
        let Some(link) = self.pcs.get_mut(pc).and_then(|p| p.link.take()) else {
            return;
        };
        for route in link.streams.values() {
            if let Some(v) = self.viewers.get_mut(&route.viewer) {
                v.streams.remove(&route.stream);
                if route.opened {
                    v.lanes.push_or_lose(route.stream, FrameBody::Closed);
                } else {
                    let message = HubToViewer::Opened {
                        stream: route.stream,
                        result: Err(ApiError::Offline),
                    };
                    v.lanes.push_text(route.stream, json(&message));
                }
            }
        }
        link.lanes.close(why);
    }

    /// Passes the answer on. False when nobody waits for it (any more).
    fn opened(
        &mut self,
        pc: &PcId,
        serial: u64,
        link_stream: u32,
        result: Result<(), ApiError>,
    ) -> bool {
        let Some(link) = self.link(pc, serial) else {
            return false;
        };
        let Some(route) = link.streams.get_mut(&link_stream).filter(|r| !r.opened) else {
            return false;
        };
        route.opened = result.is_ok();
        let (viewer, stream) = (route.viewer, route.stream);
        if result.is_err() {
            link.streams.remove(&link_stream);
            link.lanes.drop_stream(link_stream);
        }
        if let Some(v) = self.viewers.get_mut(&viewer) {
            if result.is_err() {
                v.streams.remove(&stream);
            }
            v.lanes
                .push_text(stream, json(&HubToViewer::Opened { stream, result }));
        }
        true
    }

    fn close_on_agent(&mut self, pc: &PcId, link_stream: u32) {
        if let Some(link) = self.pcs.get_mut(pc).and_then(|p| p.link.as_mut()) {
            // Queued input stays ahead of `Close`: what was typed is still delivered, unless the
            // session ends before that.
            link.lanes
                .push_text(link_stream, close_message(link_stream));
            if let Some(route) = link.streams.remove(&link_stream) {
                link.ending.retain(|e| link.lanes.has_queued(e.stream));
                link.ending.push(Ending {
                    stream: link_stream,
                    viewer: route.viewer,
                    session: route.session,
                });
            }
        }
    }

    fn remove_viewer(&mut self, id: u64, why: Close) {
        self.watch(id, None);
        if let Some(v) = self.viewers.remove(&id) {
            for (pc, link_stream) in v.streams.into_values() {
                self.close_on_agent(&pc, link_stream);
            }
            v.lanes.close(why);
        }
    }
}

fn close_message(stream: u32) -> Bytes {
    json(&HubToAgent::Close { stream })
}

impl Routing {
    pub fn new(pcs: Vec<PcInfo>, t: Arc<Tuning>) -> Self {
        let pcs = pcs
            .into_iter()
            .map(|info| (info.id.clone(), Pc { info, link: None }))
            .collect();
        Self {
            state: Mutex::new(State {
                pcs,
                ..State::default()
            }),
            t,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // ---- PCs

    pub fn add_pc(&self, info: PcInfo) {
        let mut s = self.lock();
        s.pcs.insert(info.id.clone(), Pc { info, link: None });
        s.announce_pcs();
    }

    pub fn rename_pc(&self, pc: &PcId, name: String) {
        let mut s = self.lock();
        if let Some(entry) = s.pcs.get_mut(pc) {
            entry.info.name = name;
            s.announce_pcs();
        }
    }

    pub fn remove_pc(&self, pc: &PcId) {
        let mut s = self.lock();
        s.cut_link(pc, Close::Revoked);
        if s.pcs.remove(pc).is_some() {
            for v in s.viewers.values_mut() {
                v.watching.take_if(|w| w == pc);
            }
            s.announce_pcs();
        }
    }

    pub fn pcs(&self) -> Vec<PcInfo> {
        self.lock().pcs.values().map(|p| p.info.clone()).collect()
    }

    /// Follows changes made to the database by another process.
    pub fn follow(&self, stored: Vec<PcInfo>) {
        let gone: Vec<PcId> = {
            let s = self.lock();
            s.pcs
                .keys()
                .filter(|id| !stored.iter().any(|p| p.id == **id))
                .cloned()
                .collect()
        };
        for id in &gone {
            self.remove_pc(id);
        }
        for info in stored {
            let known = self.lock().pcs.get(&info.id).map(|p| p.info.name.clone());
            match known {
                None => self.add_pc(info),
                Some(name) if name != info.name => self.rename_pc(&info.id, info.name),
                Some(_) => {}
            }
        }
    }

    // ---- links

    /// The newest link wins. Returns its serial and the address of the link it replaced. `None`
    /// when the PC is not approved any more or the hub stops.
    pub fn link_up(
        &self,
        pc: &PcId,
        os: String,
        address: String,
        knows: u32,
        now: i64,
        lanes: Arc<Lanes>,
    ) -> Option<(u64, Option<String>)> {
        let mut s = self.lock();
        if s.stopping || !s.pcs.contains_key(pc) {
            return None;
        }
        let old = s.pcs.get(pc)?.link.as_ref().map(|l| l.address.clone());
        s.cut_link(pc, Close::Replaced);
        let serial = s.serial();
        // Always sent once, so the agent also learns from it that it was accepted.
        let watched = s.is_watched(pc);
        let entry = s.pcs.get_mut(pc)?;
        entry.info.os = os;
        entry.info.online = true;
        entry.info.last_seen = Some(now);
        entry.link = Some(Link {
            serial,
            address,
            knows,
            lanes,
            last_stream: 0,
            last_request: 0,
            waiting: HashMap::new(),
            streams: HashMap::new(),
            ending: Vec::new(),
            newest_event: [0; AgentEvent::KINDS],
        });
        s.tell_watched(pc, watched);
        s.announce_pcs();
        Some((serial, old))
    }

    /// False when a newer link has taken over, which must then stay online.
    pub fn link_down(&self, pc: &PcId, serial: u64, now: i64) -> bool {
        let mut s = self.lock();
        if s.link(pc, serial).is_none() {
            return false;
        }
        s.cut_link(pc, Close::Lost);
        if let Some(entry) = s.pcs.get_mut(pc) {
            entry.info.online = false;
            entry.info.last_seen = Some(now);
        }
        s.announce_pcs();
        true
    }

    pub fn answered(&self, pc: &PcId, serial: u64, id: u64, result: ReplyResult) {
        let waiting = self
            .lock()
            .link(pc, serial)
            .and_then(|l| l.waiting.remove(&id));
        if let Some(waiting) = waiting {
            // The viewer may have left meanwhile.
            let _ = waiting.send(result);
        }
    }

    pub fn opened(&self, pc: &PcId, serial: u64, link_stream: u32, result: Result<(), ApiError>) {
        self.lock().opened(pc, serial, link_stream, result);
    }

    /// `order` is the arrival order: a large event may finish decoding after a newer small one.
    pub fn event(&self, pc: &PcId, serial: u64, order: u64, event: AgentEvent) {
        let kind = event.kind();
        let is_current = |s: &mut State| {
            s.link(pc, serial)
                .is_some_and(|l| l.newest_event[usize::from(kind)] < order)
                && s.is_watched(pc)
        };
        if !is_current(&mut self.lock()) {
            return;
        }
        let message = Wire::Text(json(&HubToViewer::Event {
            pc: pc.clone(),
            event,
        }));
        let mut s = self.lock();
        if !is_current(&mut s) {
            return;
        }
        if let Some(link) = s.link(pc, serial) {
            link.newest_event[usize::from(kind)] = order;
        }
        for v in s.viewers.values() {
            if v.watching.as_ref() == Some(pc) {
                v.lanes.push_json(Some(Slot::Event(kind)), message.clone());
            }
        }
    }

    /// False when an agent may not send such a frame.
    pub fn deliver(&self, pc: &PcId, serial: u64, frame: Frame) -> bool {
        if matches!(
            frame.body,
            FrameBody::Input(_) | FrameBody::Paste { .. } | FrameBody::Resync | FrameBody::Size(_)
        ) {
            return false;
        }
        let mut s = self.lock();
        let Some(link) = s.link(pc, serial) else {
            return true;
        };
        // Unknown streams are normal: the viewer closed while this was on its way.
        let Some(route) = link.streams.get(&frame.stream) else {
            return true;
        };
        if !route.opened {
            return false;
        }
        let (viewer, stream) = (route.viewer, route.stream);
        let closed = frame.body == FrameBody::Closed;
        if closed {
            link.streams.remove(&frame.stream);
            link.lanes.drop_stream(frame.stream);
        }
        if let Some(v) = s.viewers.get_mut(&viewer) {
            if closed {
                v.streams.remove(&stream);
            }
            v.lanes.push_or_lose(stream, frame.body);
        }
        true
    }

    // ---- viewers

    pub fn viewer_up(
        &self,
        session: Digest32,
        lanes: Arc<Lanes>,
        used: Arc<AtomicBool>,
    ) -> Result<u64, Close> {
        let mut s = self.lock();
        if s.stopping {
            return Err(Close::GoingAway);
        }
        if s.viewers.len() >= self.t.max_viewers {
            return Err(Close::TooMany("too many viewers"));
        }
        lanes.push_json(Some(Slot::Pcs), s.pcs_message());
        let id = s.serial();
        s.viewers.insert(
            id,
            Viewer {
                session,
                lanes,
                used,
                watching: None,
                streams: HashMap::new(),
                in_flight: 0,
            },
        );
        Ok(id)
    }

    pub fn viewer_down(&self, id: u64) {
        self.lock().remove_viewer(id, Close::Lost);
    }

    /// Closes the viewers of every session for which `ended` is true. Input stops before this
    /// returns.
    pub fn end_sessions(&self, ended: impl Fn(&Digest32, u64) -> bool) {
        let mut s = self.lock();
        let gone: Vec<u64> = s
            .viewers
            .iter()
            .filter(|(id, v)| ended(&v.session, **id))
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            s.remove_viewer(id, Close::SessionEnded);
        }
        // Not even input that already waits may arrive after a logout, also when its viewer or
        // its stream was closed before.
        for link in s.pcs.values_mut().filter_map(|p| p.link.as_mut()) {
            for e in &link.ending {
                if ended(&e.session, e.viewer) && link.lanes.has_queued(e.stream) {
                    link.lanes.end_stream(e.stream, close_message(e.stream));
                }
            }
        }
    }

    /// Viewers with a smaller number were connected before this call.
    pub fn next_serial(&self) -> u64 {
        self.lock().last_serial + 1
    }

    /// Sessions whose user did something since the last call.
    pub fn used_sessions(&self) -> Vec<Digest32> {
        let s = self.lock();
        s.viewers
            .values()
            .filter(|v| v.used.swap(false, Ordering::Relaxed))
            .map(|v| v.session)
            .collect()
    }

    pub fn watch(&self, viewer: u64, pc: Option<PcId>) {
        self.lock().watch(viewer, pc);
    }

    pub fn request(&self, viewer: u64, pc: &PcId, req: AgentReq) -> Result<Waiting, ApiError> {
        let mut s = self.lock();
        let v = s.viewers.get_mut(&viewer).ok_or(ApiError::Internal)?;
        if v.in_flight >= self.t.max_requests_per_viewer {
            return Err(ApiError::Unavailable("too many requests at once".into()));
        }
        let entry = s.pcs.get_mut(pc).ok_or_else(|| unknown_pc(pc))?;
        let link = entry.link.as_mut().ok_or(ApiError::Offline)?;
        link.can_read(&req)?;
        if link.waiting.len() >= self.t.max_requests_per_pc {
            return Err(ApiError::Unavailable("this PC is busy".into()));
        }
        let waiting = link.ask(req);
        if let Some(v) = s.viewers.get_mut(&viewer) {
            v.in_flight += 1;
        }
        Ok(waiting)
    }

    /// For parts of the hub itself. They may use half of what a PC accepts, so that they never
    /// keep a viewer waiting.
    pub async fn request_from_hub(&self, pc: &PcId, req: AgentReq) -> ReplyResult {
        let waiting = {
            let mut s = self.lock();
            let entry = s.pcs.get_mut(pc).ok_or_else(|| unknown_pc(pc))?;
            let link = entry.link.as_mut().ok_or(ApiError::Offline)?;
            link.can_read(&req)?;
            if link.waiting.len() >= self.t.max_requests_per_pc / 2 {
                return Err(ApiError::Unavailable("this PC is busy".into()));
            }
            link.ask(req)
        };
        let _done = Forget(self, pc, waiting.link, waiting.request);
        match tokio::time::timeout(self.t.request_timeout, waiting.answer).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(ApiError::Offline),
            Err(_) => Err(ApiError::Unavailable(
                "this PC did not answer in time".into(),
            )),
        }
    }

    pub fn request_done(&self, viewer: u64, pc: &PcId, link: u64, request: u64) {
        let mut s = self.lock();
        if let Some(l) = s.link(pc, link) {
            l.waiting.remove(&request);
        }
        if let Some(v) = s.viewers.get_mut(&viewer) {
            v.in_flight -= 1;
        }
    }

    /// The serial of the link and the stream id on it.
    pub fn open(
        &self,
        viewer: u64,
        stream: u32,
        pc: &PcId,
        pane: PaneId,
    ) -> Result<(u64, u32), ApiError> {
        let mut s = self.lock();
        let v = s.viewers.get(&viewer).ok_or(ApiError::Internal)?;
        let session = v.session;
        if v.streams.contains_key(&stream) {
            return Err(ApiError::BadRequest("this stream is already open".into()));
        }
        if v.streams.len() >= self.t.max_streams_per_viewer {
            return Err(ApiError::Unavailable("too many open terminals".into()));
        }
        let entry = s.pcs.get_mut(pc).ok_or_else(|| unknown_pc(pc))?;
        let link = entry.link.as_mut().ok_or(ApiError::Offline)?;
        if link.streams.len() >= self.t.max_streams_per_pc {
            return Err(ApiError::Unavailable("too many open terminals".into()));
        }
        // Ids are never used twice, so a late frame cannot reach the wrong viewer.
        let link_stream = link
            .last_stream
            .checked_add(1)
            .ok_or_else(|| ApiError::Unavailable("reconnect this PC".into()))?;
        link.last_stream = link_stream;
        let opened = false;
        link.streams.insert(
            link_stream,
            Route {
                viewer,
                session,
                stream,
                opened,
            },
        );
        let message = HubToAgent::Open {
            stream: link_stream,
            pane,
        };
        link.lanes.push_text(link_stream, json(&message));
        let serial = link.serial;
        if let Some(v) = s.viewers.get_mut(&viewer) {
            v.lanes.drop_stream(stream);
            v.streams.insert(stream, (pc.clone(), link_stream));
        }
        Ok((serial, link_stream))
    }

    pub fn open_timed_out(&self, pc: &PcId, serial: u64, link_stream: u32) {
        let mut s = self.lock();
        let late = ApiError::Unavailable("this PC did not answer in time".into());
        if s.opened(pc, serial, link_stream, Err(late)) {
            s.close_on_agent(pc, link_stream);
        }
    }

    pub fn close_stream(&self, viewer: u64, stream: u32) {
        let mut s = self.lock();
        let Some(v) = s.viewers.get_mut(&viewer) else {
            return;
        };
        if let Some((pc, link_stream)) = v.streams.remove(&stream) {
            v.lanes.drop_stream(stream);
            s.close_on_agent(&pc, link_stream);
        }
    }

    /// Only a viewer's own streams can be found, whatever number it sends.
    pub fn stream_target(&self, viewer: u64, stream: u32) -> Option<(Arc<Lanes>, u32)> {
        let s = self.lock();
        let (pc, link_stream) = s.viewers.get(&viewer)?.streams.get(&stream)?;
        let link = s.pcs.get(pc)?.link.as_ref()?;
        Some((link.lanes.clone(), *link_stream))
    }

    #[cfg(test)]
    pub fn viewers(&self) -> usize {
        self.lock().viewers.len()
    }

    // ---- stopping

    pub fn stop(&self) {
        let mut s = self.lock();
        s.stopping = true;
        let links: Vec<_> = s.pcs.keys().cloned().collect();
        for pc in links {
            s.cut_link(&pc, Close::GoingAway);
        }
        for v in s.viewers.values() {
            v.lanes.close(Close::GoingAway);
        }
    }
}

fn unknown_pc(pc: &PcId) -> ApiError {
    let shown: String = pc.0.chars().take(40).collect();
    ApiError::NotFound(format!("PC {shown}"))
}
