// One WebSocket to the hub: requests, events and terminal streams, all restored after a break.
//
// A phone ends every connection of an app that is not in view for some seconds, so coming back always begins with a
// break. It is over in a moment, and until then the page stays as it was: what it asks for waits.

import { BROWSER, canUnpack, Unpacker } from "./unpack";
import {
  type AgentEvent,
  type AgentReq,
  type ApiError,
  decodeFrame,
  type HubToViewer,
  inputFrame,
  pasteFrame,
  type PaneId,
  type PcId,
  type PcInfo,
  type ReplyTo,
  resyncFrame,
  type Size,
  sizeFrame,
  type ToViewer,
  type ViewerToHub,
} from "./proto";

/** `connecting`: a break that is too short to tell anybody. `offline`: it takes longer. */
export type LinkState = "connecting" | "online" | "offline";

export interface HubEvents {
  link(state: LinkState): void;
  pcs(pcs: PcInfo[]): void;
  event(pc: PcId, event: AgentEvent): void;
  loggedOut(): void;
}

export interface PaneHandler {
  /** Clear the terminal, set the size, write the data. Comes first and again after every break. */
  snapshot(cols: number, rows: number, data: Uint8Array): void;
  output(data: Uint8Array): void;
  /** False while the picture is stale because the hub or PC cannot be reached. */
  live(live: boolean): void;
  /** Opening failed and is tried again. */
  trouble?(why: string): void;
  /** The pane no longer exists. Nothing follows. */
  closed(): void;
}
export interface PaneLink {
  type(data: Uint8Array): void;
  paste(text: string): void;
  resync(): void;
  /** Asks for a window of this size, until `null` or the end. Repeating it says that somebody looks here now. */
  size(size: Size | null): void;
  close(): void;
}

export class RequestFailed extends Error {
  constructor(readonly error: ApiError) {
    super(error.message ?? error.code);
  }
}

interface Waiting {
  pc: PcId;
  req: AgentReq;
  resolve(data: unknown): void;
  reject(e: RequestFailed): void;
  timer: number;
  /** Sent over the present connection. */
  sent: boolean;
  /** Was asked again after a break. Once is enough: its answer may be what breaks the connection. */
  again: boolean;
}
interface Stream {
  pc: PcId;
  pane: PaneId;
  handler: PaneHandler;
  retry?: number;
  size: Size | null;
}

const ANSWER_WITHIN = 20_000;
/** The browser hides WebSocket pings, so the page asks something cheap to notice a dead link. */
const ALIVE_EVERY = 10_000;
const ALIVE_WITHIN = 8_000;
/** The same after some time away, when the connection is probably gone. */
const BACK_WITHIN = 1_500;
const AWAY = 5_000;
/** A break is told after this time. */
const QUIET = 3_000;
/** The browser would wait minutes for an attempt that began in a network that is gone. */
const CONNECT_WITHIN = 10_000;
/** A connection that ends sooner may end the same way again. */
const LASTS = 5_000;
const PASTE_PART = 32 * 1024;
const REOPEN_AFTER = 1_000;
const LOGGED_OUT = 4005;
/** No PC has this id, so the hub answers by itself. A PC that hangs must not look like a dead hub. */
const NOBODY = "-";

/** Requests that change nothing, so they may be sent twice. */
const READS: { [op in AgentReq["op"]]?: readonly string[] } = {
  tmux: [],
  chats: [],
  limits: [],
  sample: [],
  processes: [],
  usage: [],
  history: [],
  processes_at: [],
  talk: ["page", "more", "commands", "folders", "earlier", "typed"],
  git: ["state", "diff"],
  files: ["state", "places", "list", "more", "found"],
  space: ["state", "folder", "plan"],
  power: ["state"],
  sleep: ["rules", "drafts"],
};
const reads = (req: AgentReq) => {
  const parts = READS[req.op];
  return !!parts && (!("do" in req) || parts.includes(req.do));
};
/** These answer what stands on the screen now. A moment later that may be something else. */
const isForNow = (req: AgentReq) => req.op === "talk" && (req.do === "press" || req.do === "agent" || req.do === "take_back");

export class Hub {
  private socket: WebSocket | null = null;
  private open = false;
  private stopped = true;
  private tries = 0;
  private next = 1;
  private watched: PcId | null = null;
  private readonly waiting = new Map<number, Waiting>();
  private readonly streams = new Map<number, Stream>();
  private retry = 0;
  private alive = 0;
  /** When the present attempt or connection began. */
  private began = 0;
  private giveUp = 0;
  /** The present break is not told yet. */
  private quiet = true;
  private patience = 0;
  /** Back after some time away, and the old connection has not answered yet. */
  private doubt = false;
  private left = Date.now();
  private readonly ready = new Set<() => void>();

  constructor(
    private readonly events: HubEvents,
    private readonly url = `${location.origin.replace(/^http/, "ws")}/ws`,
  ) {
    addEventListener("online", this.now);
    document.addEventListener("visibilitychange", this.now);
    document.addEventListener("resume", this.now);
  }

  /** Only after a login. Does nothing when it already runs. */
  start() {
    this.stopped = false;
    clearTimeout(this.retry);
    if (this.socket) return;
    this.hush();
    this.connect();
  }

  stop() {
    this.stopped = true;
    clearTimeout(this.retry);
    this.socket?.close();
  }

  watch(pc: PcId | null) {
    this.watched = pc;
    this.send({ type: "watch", pc });
  }

  request<R extends AgentReq>(pc: PcId, req: R, within = ANSWER_WITHIN): Promise<ReplyTo<R>> {
    return new Promise((resolve, reject) => {
      const now = this.open && (!this.doubt || pc === NOBODY || isForNow(req));
      const waits = !this.stopped && (this.open || this.quiet) && !isForNow(req);
      if (!now && !waits) {
        reject(new RequestFailed({ code: "offline" }));
        return;
      }
      const id = this.next++;
      const w: Waiting = { pc, req, resolve: (d) => resolve(d as ReplyTo<R>), reject, timer: 0, sent: false, again: false };
      this.time(id, w, within);
      this.waiting.set(id, w);
      if (now) this.ask(id, w);
    });
  }

  /** Settles when the page is connected, however long that takes. */
  online(): Promise<void> {
    return this.open ? Promise.resolve() : new Promise((r) => this.ready.add(r));
  }

  private time(id: number, w: Waiting, within: number) {
    const due = Date.now() + within;
    w.timer = window.setTimeout(() => {
      // The page slept meanwhile, so no answer could come.
      if (Date.now() > due + 2_000) return this.time(id, w, within);
      this.waiting.delete(id);
      w.reject(new RequestFailed(this.open ? { code: "unavailable", message: "no answer in time" } : { code: "offline" }));
    }, within);
  }

  private ask(id: number, w: Waiting) {
    w.sent = true;
    this.send({ type: "request", id, pc: w.pc, req: w.req });
  }
  private askAll() {
    for (const [id, w] of this.waiting) if (!w.sent) this.ask(id, w);
  }

  openPane(pc: PcId, pane: PaneId, handler: PaneHandler): PaneLink {
    let stream = this.next++;
    const entry: Stream = { pc, pane, handler, size: null };
    this.streams.set(stream, entry);
    this.send({ type: "open", stream, pc, pane });
    const current = () => {
      // A reopened pane gets a new number.
      if (this.streams.get(stream) !== entry) {
        for (const [n, s] of this.streams) if (s === entry) stream = n;
      }
      return this.streams.get(stream) === entry ? stream : null;
    };
    const raw = (make: (n: number) => Uint8Array<ArrayBuffer>) => {
      const n = current();
      if (n !== null && this.open) this.socket?.send(make(n));
    };
    return {
      type: (data) => raw((n) => inputFrame(n, data)),
      paste: (text) => {
        const all = new TextEncoder().encode(text);
        for (let at = 0; at < all.length; at += PASTE_PART) {
          const part = all.subarray(at, at + PASTE_PART);
          raw((n) => pasteFrame(n, part, at + PASTE_PART >= all.length));
        }
      },
      resync: () => raw(resyncFrame),
      size: (size) => {
        if (!size && !entry.size) return;
        entry.size = size;
        raw((n) => sizeFrame(n, size));
      },
      close: () => {
        const n = current();
        if (n === null) return;
        clearTimeout(entry.retry);
        this.streams.delete(n);
        this.send({ type: "close", stream: n });
      },
    };
  }

  /** The page is in view again, or the browser has a network again. Several signs may come for one return. */
  private readonly now = (e: Event) => {
    if (document.visibilityState !== "visible") {
      if (e.type === "visibilitychange") this.left = Date.now();
      return;
    }
    if (this.stopped) return;
    if (this.open) {
      void this.checkAlive(Date.now() - this.left > AWAY ? BACK_WITHIN : ALIVE_WITHIN);
      this.left = Date.now();
      return;
    }
    this.hush();
    const { socket } = this;
    // One that began before is probably stuck in a network that is gone.
    if (socket && Date.now() - this.began < 1_000) return;
    this.tries = 0;
    clearTimeout(this.retry);
    clearTimeout(this.giveUp);
    this.socket = null;
    socket?.close();
    this.connect();
  };

  /** From now on a break is kept quiet for a moment. */
  private hush() {
    this.quiet = true;
    clearTimeout(this.patience);
    this.patience = window.setTimeout(this.tell, QUIET);
    this.events.link("connecting");
  }
  private readonly tell = () => {
    // Nobody sees it. Coming back begins anew.
    if (document.visibilityState !== "visible") return;
    this.quiet = false;
    this.events.link("offline");
    this.drop(() => true);
  };
  /** These get no answer any more. */
  private drop(which: (w: Waiting) => boolean) {
    for (const [id, w] of this.waiting) {
      if (!which(w)) continue;
      clearTimeout(w.timer);
      this.waiting.delete(id);
      w.reject(new RequestFailed({ code: "offline" }));
    }
  }

  private send(message: ViewerToHub) {
    if (this.open) this.socket?.send(JSON.stringify(message));
  }

  private connect() {
    const socket = canUnpack() ? new WebSocket(this.url, BROWSER) : new WebSocket(this.url);
    socket.binaryType = "arraybuffer";
    this.socket = socket;
    this.began = Date.now();
    const end = () => {
      socket.close();
      this.lost(socket, 1006);
    };
    this.giveUp = window.setTimeout(end, CONNECT_WITHIN);
    const text = (data: string) => this.message(JSON.parse(data) as HubToViewer);
    let packed: Unpacker | null = null;
    socket.onopen = () => {
      if (this.socket !== socket) return;
      clearTimeout(this.giveUp);
      clearTimeout(this.patience);
      if (socket.protocol === BROWSER) {
        packed = new Unpacker(
          (data) => this.socket === socket && (typeof data === "string" ? text(data) : this.frame(data)),
          end,
        );
      }
      this.open = true;
      this.quiet = false;
      this.began = Date.now();
      this.events.link("online");
      this.send({ type: "watch", pc: this.watched });
      for (const n of [...this.streams.keys()]) this.reopen(n);
      this.askAll();
      for (const r of this.ready) r();
      this.ready.clear();
      this.alive = window.setInterval(() => void this.checkAlive(), ALIVE_EVERY);
    };
    socket.onmessage = (m: MessageEvent<string | ArrayBuffer>) => {
      if (this.socket !== socket) return;
      if (typeof m.data === "string") text(m.data);
      else if (packed) packed.add(m.data);
      else this.frame(m.data);
    };
    socket.onclose = (e) => this.lost(socket, e.code);
  }

  /** The browser may take minutes to report a dead connection, so do not wait for its `close`. */
  private lost(socket: WebSocket, code: number) {
    if (this.socket !== socket) return;
    const never = !this.open;
    const over = this.stopped || code === LOGGED_OUT;
    this.socket = null;
    this.open = false;
    this.doubt = false;
    clearTimeout(this.giveUp);
    clearInterval(this.alive);
    if (!never && Date.now() - this.began > LASTS) this.tries = 0;
    if (!never && !over) this.hush();
    // What only reads is asked again. The rest may have been done already, and nobody knows.
    this.drop((w) => over || (w.sent && (w.again || !reads(w.req))));
    for (const w of this.waiting.values()) {
      w.again ||= w.sent;
      w.sent = false;
    }
    for (const s of this.streams.values()) {
      clearTimeout(s.retry);
      s.handler.live(false);
    }
    if (over) {
      clearTimeout(this.patience);
      this.events.link("offline");
      if (!this.stopped) this.events.loggedOut();
      return;
    }
    // A refused upgrade looks like any other failure, so ask whether the login still holds.
    if (never) void this.checkLogin();
    // The first time at once: most breaks are over by then.
    const wait = this.tries ? Math.min(10_000, 400 * 2 ** (this.tries - 1)) * (0.7 + Math.random() * 0.6) : 0;
    this.tries++;
    this.retry = window.setTimeout(() => this.connect(), wait);
  }

  private async checkLogin() {
    const state = await sessionState();
    // Two refused attempts ask twice, but it is told once.
    if (this.stopped || (state !== "login" && state !== "setup")) return;
    this.stop();
    this.events.loggedOut();
  }

  private async checkAlive(within = ALIVE_WITHIN) {
    const socket = this.socket;
    if (!socket || !this.open) return;
    if (within < ALIVE_WITHIN) this.doubt = true;
    try {
      await this.request(NOBODY, { op: "tmux" }, within);
    } catch (e) {
      if (this.socket !== socket) return;
      // The expected answer is "not found".
      if (e instanceof RequestFailed && e.message === "no answer in time") {
        socket.close();
        this.lost(socket, 1006);
        return;
      }
    }
    if (this.doubt) {
      this.doubt = false;
      this.askAll();
    }
  }

  private message(m: HubToViewer) {
    switch (m.type) {
      case "pcs":
        this.events.pcs(m.pcs);
        break;
      case "event":
        this.events.event(m.pc, m.event);
        break;
      case "reply": {
        const w = this.waiting.get(m.id);
        if (!w) break;
        this.waiting.delete(m.id);
        clearTimeout(w.timer);
        if ("Ok" in m.result) w.resolve(m.result.Ok.data);
        else w.reject(new RequestFailed(m.result.Err));
        break;
      }
      case "opened": {
        const s = this.streams.get(m.stream);
        if (!s || !("Err" in m.result)) break;
        const { code, message } = m.result.Err;
        if (code === "not_found" || code === "bad_request") {
          this.streams.delete(m.stream);
          s.handler.closed();
        } else {
          if (message) s.handler.trouble?.(message);
          this.reopenSoon(m.stream, s);
        }
      }
    }
  }

  private frame(raw: ArrayBuffer) {
    const f = decodeFrame(raw);
    const s = f && this.streams.get(f.stream);
    if (!f || !s) return;
    const body: ToViewer = f.body;
    switch (body.kind) {
      case "output":
        s.handler.output(body.data);
        break;
      case "snapshot":
        s.handler.snapshot(body.cols, body.rows, body.data);
        s.handler.live(true);
        break;
      case "closed":
        // The PC may only be away. Opening again tells: a missing pane is "not found".
        this.reopenSoon(f.stream, s);
    }
  }

  private reopenSoon(stream: number, s: Stream) {
    s.handler.live(false);
    clearTimeout(s.retry);
    s.retry = window.setTimeout(() => this.reopen(stream), REOPEN_AFTER);
  }

  private reopen(old: number) {
    const s = this.streams.get(old);
    if (!s || !this.open) return;
    clearTimeout(s.retry);
    this.streams.delete(old);
    const stream = this.next++;
    this.streams.set(stream, s);
    this.send({ type: "open", stream, pc: s.pc, pane: s.pane });
    if (s.size) this.socket?.send(sizeFrame(stream, s.size));
  }
}

export type SessionState = "setup" | "login" | "ready";

/** `null` when the hub cannot be reached. */
export async function sessionState(): Promise<SessionState | null> {
  try {
    const r = await fetch("/api/session");
    return r.ok ? ((await r.json()) as { state: SessionState }).state : null;
  } catch {
    return null;
  }
}

export interface Answer<T> {
  status: number;
  body: T | null;
  retryAfter: number | null;
}

export async function api<T>(path: string, body?: unknown): Promise<Answer<T>> {
  const r = await fetch(
    path,
    body === undefined
      ? {}
      : {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(body),
        },
  );
  const text = await r.text();
  return {
    status: r.status,
    body: text ? (JSON.parse(text) as T) : null,
    retryAfter: Number(r.headers.get("retry-after")) || null,
  };
}
