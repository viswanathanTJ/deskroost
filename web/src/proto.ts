// The messages of crates/proto, as the browser sees them.

import type * as git from "./git";
import type * as files from "./files";
import type * as power from "./power";
import type * as space from "./space";
import type * as sleep from "./sleep";
import type * as talk from "./talk";

export type PcId = string;
export type PaneId = string;
export type WindowId = string;
/** Milliseconds since 1970, UTC. */
export type Millis = number;

export interface TmuxTree {
  sessions: TmuxSession[];
}
export interface TmuxSession {
  id: string;
  name: string;
  other_clients: number;
  windows: TmuxWindow[];
}
export interface TmuxWindow {
  id: WindowId;
  index: number;
  name: string;
  active: boolean;
  cols: number;
  rows: number;
  panes: TmuxPane[];
}
export interface TmuxPane {
  id: PaneId;
  pid: number;
  active: boolean;
  left: number;
  top: number;
  cols: number;
  rows: number;
  command: string;
  cwd: string;
  title: string;
}

export type ChatState = "running" | "waiting" | "idle" | "unknown";
export interface Chat {
  id: string | null;
  name: string | null;
  profile: string;
  pid: number;
  pane: PaneId | null;
  cwd: string;
  state: ChatState;
  /** Idle, but commands that Claude started still run. Older agents do not tell. */
  background?: boolean;
  /** Agents and background commands at work. Older PCs do not tell. */
  running?: number;
  state_since: Millis | null;
  /** The last prompt of the user, or the start of the chat. Older PCs do not tell. */
  prompted_at?: Millis | null;
  model: string | null;
  rss_bytes: number;
  /** It runs in the background of Claude Code, and no terminal shows it. */
  detached?: boolean;
  /** The id it had in a terminal, before it went on in the background. */
  was?: string | null;
  /** Not there when it cannot sleep: it runs outside tmux, or its PC is older. */
  sleep?: sleep.Sleep;
}
export interface Tokens {
  input: number;
  output: number;
  cache_read: number;
  cache_write: number;
  replies: number;
}
export interface UsageRow {
  hour: Millis;
  profile: string;
  model: string;
  project: string;
  chat: string;
  tokens: Tokens;
}
export interface LimitWindow {
  used_percent: number;
  resets_at: Millis;
}
export interface Limits {
  profile: string;
  five_hour: LimitWindow | null;
  seven_day: LimitWindow | null;
  updated_at: Millis;
}

/** `null` means "not available on this PC", never zero. */
export interface Sample {
  at: Millis;
  cpu_percent: number | null;
  cores_percent: number[];
  load1: number | null;
  cpu_temp_c: number | null;
  mem_total: number;
  mem_available: number;
  swap_total: number;
  swap_used: number;
  gpu_percent: number | null;
  drives: DriveSample[];
  nets: NetSample[];
  temps: SensorSample[];
  fans: SensorSample[];
}
export interface SensorSample {
  name: string;
  value: number;
}
export interface DriveSample {
  mount: string;
  device: string;
  fs: string;
  total: number;
  available: number;
  read_bps: number | null;
  write_bps: number | null;
}
export type NetKind = "wifi" | "ethernet" | "tailscale" | "other";
export interface NetSample {
  name: string;
  kind: NetKind;
  up: boolean;
  /** Bytes per second, like every `_bps` here. */
  rx_bps: number | null;
  tx_bps: number | null;
  rx_total: number;
  tx_total: number;
}
export interface Process {
  pid: number;
  ppid: number;
  start_ticks: number;
  name: string;
  app: string;
  user: string;
  /** 100 is one full core. */
  cpu_percent: number;
  rss_bytes: number;
  read_bps: number | null;
  write_bps: number | null;
}
export interface HistoryPage {
  resolution: "raw" | "minute" | "quarter";
  samples: Sample[];
}

export interface Replies {
  files: files.Reply;
  space: space.Reply;
  power: power.Reply;
  talk: talk.Reply;
  sleep: sleep.Reply;
  git: git.Reply;
  tmux: TmuxTree;
  chats: Chat[];
  usage: UsageRow[];
  limits: Limits[];
  sample: Sample;
  processes: Process[];
  history: HistoryPage;
  processes_at: { at: Millis | null; processes: Process[] };
  /** A window or split was made; its first pane. */
  created: PaneId;
}
export type AgentReq =
  | { op: "tmux" | "chats" | "limits" | "sample" | "processes" }
  | { op: "usage" | "history"; from: Millis; to: Millis }
  | { op: "processes_at"; at: Millis }
  | { op: "new_window"; session: string; beside: PaneId; folder: string | null }
  /** In `folder`, else where `beside` is, else in the home folder. */
  | { op: "new_session" | "new_shell"; beside: PaneId | null; folder: string | null }
  | { op: "split_pane"; pane: PaneId; below: boolean }
  /** Within its session. */
  | { op: "move_window"; window: WindowId; beside: WindowId; after: boolean }
  | { op: "close_window"; window: WindowId }
  | { op: "close_pane"; pane: PaneId }
  /** `start_ticks` guards against a pid that now belongs to another program. */
  | { op: "end_process"; pid: number; start_ticks: number; force: boolean }
  | ({ op: "files" } & files.Req)
  | ({ op: "space" } & space.Req)
  | ({ op: "power" } & power.Req)
  | ({ op: "talk" } & talk.Req)
  | ({ op: "sleep" } & sleep.Req)
  | ({ op: "git" } & git.Req);
export type ReplyTo<R extends AgentReq> = R["op"] extends "new_window" | "new_session" | "new_shell" | "split_pane"
  ? PaneId
  : R["op"] extends "move_window" | "close_window" | "close_pane" | "end_process"
    ? null
  : R["op"] extends keyof Replies
    ? Replies[R["op"]]
    : never;

export interface ApiError {
  code: "not_found" | "unavailable" | "bad_request" | "offline" | "internal";
  message?: string;
}
export type Result<T> = { Ok: T } | { Err: ApiError };

export interface PcInfo {
  id: PcId;
  name: string;
  os: string;
  online: boolean;
  last_seen: Millis | null;
}
export type AgentEvent =
  | { event: "tmux"; data: TmuxTree }
  | { event: "chats"; data: Chat[] }
  | { event: "limits"; data: Limits[] }
  | { event: "sample"; data: Sample }
  | { event: "files"; data: files.State }
  | { event: "space"; data: space.State }
  | { event: "power"; data: power.State };

export type ViewerToHub =
  | { type: "watch"; pc: PcId | null }
  | { type: "request"; id: number; pc: PcId; req: AgentReq }
  | { type: "open"; stream: number; pc: PcId; pane: PaneId }
  | { type: "close"; stream: number };
export type HubToViewer =
  | { type: "pcs"; pcs: PcInfo[] }
  | { type: "reply"; id: number; result: Result<{ op: string; data: unknown }> }
  | { type: "opened"; stream: number; result: Result<null> }
  | { type: "event"; pc: PcId; event: AgentEvent };

export interface Size {
  cols: number;
  rows: number;
}
export type ToViewer =
  | { kind: "output"; data: Uint8Array }
  | { kind: "snapshot"; cols: number; rows: number; data: Uint8Array }
  | { kind: "closed" };

const HEAD = 5;
function frame(stream: number, kind: number, body: Uint8Array, extra?: number): Uint8Array<ArrayBuffer> {
  const at = HEAD + (extra === undefined ? 0 : 1);
  const out = new Uint8Array(at + body.length);
  new DataView(out.buffer).setUint32(0, stream);
  out[4] = kind;
  if (extra !== undefined) out[HEAD] = extra;
  out.set(body, at);
  return out;
}
const NONE = new Uint8Array();
export const inputFrame = (stream: number, data: Uint8Array) => frame(stream, 1, data);
export const resyncFrame = (stream: number) => frame(stream, 2, NONE);
/** Without columns and rows: leave the size to the other terminals. */
export const sizeFrame = (stream: number, size: Size | null) => {
  const body = new Uint8Array(size ? 4 : 0);
  if (size) {
    const view = new DataView(body.buffer);
    view.setUint16(0, size.cols);
    view.setUint16(2, size.rows);
  }
  return frame(stream, 7, body);
};
export const pasteFrame = (stream: number, data: Uint8Array, last: boolean) =>
  frame(stream, 6, data, last ? 1 : 0);

export function decodeFrame(raw: ArrayBuffer): { stream: number; body: ToViewer } | null {
  if (raw.byteLength < HEAD) return null;
  const view = new DataView(raw);
  const stream = view.getUint32(0);
  switch (view.getUint8(4)) {
    case 3:
      return { stream, body: { kind: "output", data: new Uint8Array(raw, HEAD) } };
    case 4:
      if (raw.byteLength < HEAD + 4) return null;
      return {
        stream,
        body: {
          kind: "snapshot",
          cols: view.getUint16(HEAD),
          rows: view.getUint16(HEAD + 2),
          data: new Uint8Array(raw, HEAD + 4),
        },
      };
    case 5:
      return { stream, body: { kind: "closed" } };
    default:
      return null;
  }
}
