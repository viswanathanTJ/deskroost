import { type Address, address, chatAddress, fileAddress, folderAddress, readAddress } from "./address";
import { beside, type ChatOrder, inRound, nextAtWork, pickChats, type Seat } from "./chat-order";
import { parentOf } from "./files";
import { changeText, ownText, type TermLook, type TermText, termText } from "./fonts";
import { useSyncExternalStore } from "react";
import { Hub, type LinkState, sessionState, type SessionState } from "./hub";
import { forgetView, keepInView, lastView } from "./last-view";
import type { Dock } from "./docks";
import type { Docs } from "./docs";
import type * as files from "./files";
import { BAR, type Bar, readBar } from "./bar";
import type * as power from "./power";
import { isFolded } from "./sleep";
import type * as space from "./space";
import { tabsAsChats, tabsWithChat } from "./tab-order";
import type {
  Chat,
  Limits,
  PaneId,
  PcId,
  PcInfo,
  Sample,
  TmuxTree,
  TmuxWindow,
  WindowId,
} from "./proto";

export type Screen = "terminal" | "chats" | "resources" | "disk" | "remote" | "usage" | "alerts" | "power" | "settings";
export const SCREENS: { id: Screen; label: string; icon: string; key: string }[] = [
  { id: "chats", label: "Chats", icon: "chats", key: "C" },
  { id: "terminal", label: "Terminal", icon: "term", key: "T" },
  { id: "resources", label: "Resources", icon: "act", key: "R" },
  { id: "disk", label: "Disk", icon: "disk", key: "D" },
  { id: "remote", label: "Desktop", icon: "monitor", key: "M" },
  { id: "usage", label: "Claude usage", icon: "gauge", key: "U" },
  { id: "alerts", label: "Alerts", icon: "bell", key: "A" },
  { id: "power", label: "Power", icon: "power", key: "P" },
  { id: "settings", label: "Settings", icon: "set", key: "S" },
];

/** The bottom bar of a phone has room for these; the rest is under "More". */
export const PHONE_BAR: Screen[] = ["chats", "terminal", "resources", "disk"];

/** What is known about one PC. `null` until the first answer. */
export interface PcData {
  tmux: TmuxTree | null;
  chats: Chat[] | null;
  limits: Limits[] | null;
  sample: Sample | null;
  /** The last few minutes of samples, oldest first. */
  recent: Sample[];
  files: files.State | null;
  space: space.State | null;
  power: power.State | null;
  /** From before the page was opened. It may have changed since. */
  old?: boolean;
}
const NOTHING: PcData = { tmux: null, chats: null, limits: null, sample: null, recent: [], files: null, space: null, power: null };
const RECENT = 150;
export const RECENT_MS = 5 * 60_000;

export type Prefs = "look" | "bar" | "sleep" | "pcs" | "login";

export interface Look extends TermLook {
  /** A theme name, or `system`. */
  theme: string;
  light: string;
  dark: string;
  density: "comfortable" | "compact";
  /** Interface text size in px. */
  ui: number;
  /** Let tmux lay a window out for this screen while it is shown here. */
  fit: boolean;
  rail: "auto" | "labels" | "icons";
  /** Where files, changes, agents and chats stand on the chats screen. */
  side: "left" | "right";
  chatOrder: ChatOrder;
  /** Chats that were quiet for hours are left out. */
  chatActive: boolean;
  /** Tabs of sleeping chats stand behind one button instead of in the row. */
  foldAsleep: boolean;
  /** Keys that show the labels, as [`chordOf`](./chords.ts) writes them. Never empty. */
  labels: string[];
  /** Keys that start the tmux keys in a terminal. */
  prefixes: string[];
  /** What the top bar shows. */
  bar: Bar;
}
export const isPhone = () => innerWidth <= 760 || (innerHeight <= 500 && innerWidth <= 960);
const LOOK: Look = {
  theme: "tokyo-night",
  light: "tokyo-day",
  dark: "tokyo-night",
  density: "comfortable",
  ui: 14,
  term: isPhone() ? 11 : 16,
  font: "",
  own: {},
  fit: true,
  labels: ["Ctrl+Semicolon"],
  // Key remappers turn Ctrl+A into Home in browsers.
  prefixes: ["Ctrl+KeyA", "Home"],
  rail: "auto",
  side: "left",
  // A phone shows one chat at a time, so there the ones that need an answer come first.
  chatOrder: isPhone() ? "needs" : "tabs",
  chatActive: isPhone(),
  foldAsleep: true,
  bar: BAR,
};

export type Left = "files" | "changes" | "agents" | "chats" | null;

export interface State {
  auth: SessionState | "unknown";
  link: LinkState;
  pcs: PcInfo[];
  data: Record<PcId, PcData>;
  pc: PcId | null;
  screen: Screen;
  look: Look;
  /** Last window per PC, and last pane per PC and window. */
  window: Record<PcId, WindowId>;
  pane: Record<string, PaneId>;
  zoomed: boolean;
  phone: boolean;
  narrow: boolean;
  /** The open file, and the ones to step to from it. */
  file: string | null;
  around: string[];
  /** The one the disk screen shows. `null` is the home folder. */
  folder: string | null;
  /** The own order of the chats of each PC. */
  seats: Record<PcId, Seat[]>;
  /** The chat that is open on the chats screen. */
  chat: string | null;
  /** What the side bar of a chat shows. */
  left: Left;
  /** The same for each chat, by PC and chat. */
  lefts: Record<string, Left>;
  /** Agents and background commands of the chat in view, and files that changed in its folder. */
  running: number;
  changed: number;
  /** What the files of a chat are searched for, and in which folder. */
  seek: { pc: PcId; cwd: string; text: string } | null;
  /** The file to mark in the list of its folder, as soon as that is drawn. */
  locate: { pc: PcId; path: string } | null;
  /** Files that are open beside a chat, by PC and chat. */
  docs: Record<string, Docs>;
  /** The terminals below a chat, in the same way. */
  docks: Record<string, Dock>;
  /** The part of the settings that is open. */
  prefs: Prefs;
}

function read<T>(key: string, fallback: T): T {
  try {
    const kept = localStorage.getItem(key);
    return kept ? { ...fallback, ...(JSON.parse(kept) as T) } : fallback;
  } catch {
    return fallback;
  }
}
function keep(key: string, value: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // Private mode. The choice lasts until the page closes.
  }
}

/** Only choices are kept, so that better defaults reach everybody. */
function readLook(): Look {
  const look = read("deskroost-look", LOOK);
  // The first version kept everything; these were its defaults.
  if (!("chosen" in look) && look.ui === 15) look.ui = LOOK.ui;
  if (!("chosen" in look) && look.term === 16) look.term = LOOK.term;
  if (look.bar !== BAR) look.bar = readBar(look.bar);
  return look;
}
const screenOf = (hash: string): Screen => SCREENS.find((s) => s.id === readAddress(hash).screen)?.id ?? "chats";
/** The folder waits behind a file. */
const folderIn = (a: Address) => (a.file ? parentOf(a.file) : a.folder);
/** The PC named in the address, until the list of PCs is known. It wins over the last one used. */
let named = readAddress(location.hash).pc;
const place = read<{ pc: PcId | null; window: Record<PcId, WindowId> }>("deskroost-place", {
  pc: null,
  window: {},
});
/** Each browser tab keeps its own terminal tabs, so two of them do not disturb each other. */
try {
  const own = sessionStorage.getItem("deskroost-place");
  if (own) Object.assign(place, JSON.parse(own));
} catch {
  // The last place of any tab is used.
}
function keepPlace(at: { pc: PcId | null; window: Record<PcId, WindowId> }) {
  keep("deskroost-place", at);
  try {
    sessionStorage.setItem("deskroost-place", JSON.stringify(at));
  } catch {
    // As above.
  }
}

let state: State = {
  // Kept only while logged in. If that is over, the hub refuses the connection and the login comes.
  auth: lastView ? "ready" : "unknown",
  link: "connecting",
  pcs: lastView?.pcs ?? [],
  data: Object.fromEntries(Object.entries(lastView?.data ?? {}).map(([pc, d]) => [pc, { ...NOTHING, ...d, old: true }])),
  pc: lastView?.pcs.find((p) => p.name === named)?.id ?? place.pc,
  screen: screenOf(location.hash),
  look: readLook(),
  window: place.window,
  pane: {},
  zoomed: false,
  phone: isPhone(),
  narrow: innerWidth < 1180,
  file: readAddress(location.hash).file,
  folder: folderIn(readAddress(location.hash)),
  around: [],
  chat: readAddress(location.hash).chat,
  left: read<{ left: Left }>("deskroost-left", { left: "chats" }).left,
  running: 0,
  changed: 0,
  seek: null,
  locate: null,
  docs: {},
  docks: {},
  lefts: {},
  seats: read<Record<PcId, Seat[]>>("deskroost-chat-order", {}),
  prefs: "look",
};
const listeners = new Set<() => void>();

export const getState = () => state;
export function setState(change: Partial<State>) {
  state = { ...state, ...change };
  for (const l of listeners) l();
}
export function onChange(l: () => void) {
  listeners.add(l);
}
/** `pick` must return something that keeps its identity while it does not change. */
export function useApp<T>(pick: (s: State) => T): T {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => pick(state),
  );
}
export const usePcData = (): PcData => useApp((s) => (s.pc && s.data[s.pc]) || NOTHING);
export const useCurrentPc = (): PcInfo | null => useApp((s) => s.pcs.find((p) => p.id === s.pc) ?? null);

function patch(pc: PcId, change: Partial<PcData>) {
  const data = { ...(state.data[pc] ?? NOTHING), ...change };
  setState({ data: { ...state.data, [pc]: data } });
}

// ------------------------------------------------------------ hub

export const hub = new Hub({
  link: (link) => {
    // Whatever changed while the link was down was not reported.
    if (link !== "online") fresh = true;
    setState({ link });
  },
  loggedOut: () => {
    // Not "ready", so that a session that still holds starts the hub again.
    setState({ auth: "unknown" });
    void checkSession();
  },
  pcs: (pcs) => {
    const before = state.pcs;
    const current =
      pcs.find((p) => p.name === named) ?? pcs.find((p) => p.id === state.pc) ?? pcs.find((p) => p.online) ?? pcs[0];
    const changed = current && current.id !== state.pc;
    setState({ pcs });
    if (pcs.length) named = null;
    // The address the page began with is about this PC.
    if (changed) selectPc(current.id, !listed);
    listed = true;
    // The name may be new too.
    showAddress(false);
    // The hub says this once after connecting, so it is also the moment to ask for everything.
    for (const p of pcs) {
      const was = before.find((b) => b.id === p.id);
      if (p.online && (!was?.online || fresh)) void refresh(p.id);
    }
    fresh = false;
  },
  event: (pc, e) => {
    if (e.event === "sample") addSample(pc, e.data);
    else patch(pc, { [e.event]: e.data });
  },
});
let fresh = true;
/** The hub has sent its PCs since the page was opened. */
let listed = false;

keepInView(() => {
  // What was never brought up to date does not become newer by being kept again.
  if (state.auth !== "ready" || !listed) return {};
  const data = Object.entries(state.data).map(([pc, d]) => [pc, { tmux: d.tmux, chats: d.chats, limits: d.limits }]);
  return { pcs: state.pcs, data: Object.fromEntries(data) };
});

function addSample(pc: PcId, sample: Sample) {
  const recent = state.data[pc]?.recent ?? [];
  if ((recent.at(-1)?.at ?? 0) >= sample.at) return;
  patch(pc, { sample, recent: [...recent, sample].slice(-RECENT) });
}

/** Events carry changes only, so the current state is asked for. */
async function refresh(pc: PcId) {
  if (pc !== state.pc) {
    await refreshChats(pc);
    return;
  }
  const put = <K extends keyof PcData>(key: K) => (value: PcData[K]) => patch(pc, { [key]: value });
  // A failure means the link broke again; the next connection asks again.
  const quiet = () => {};
  const lists = [hub.request(pc, { op: "tmux" }).then(put("tmux")), hub.request(pc, { op: "chats" }).then(put("chats"))];
  await Promise.all([
    Promise.all(lists).then(() => state.data[pc]?.old && patch(pc, { old: false }), quiet),
    hub.request(pc, { op: "limits" }).then(put("limits"), quiet),
    hub.request(pc, { op: "files", do: "state" }).then((r) => r.is === "state" && patch(pc, { files: r.data }), quiet),
    hub.request(pc, { op: "space", do: "state" }).then((r) => r.is === "state" && patch(pc, { space: r.data }), quiet),
    hub.request(pc, { op: "power", do: "state" }).then((r) => r.is === "state" && patch(pc, { power: r.data }), quiet),
    hub.request(pc, { op: "sample" }).then((s) => addSample(pc, s), quiet),
    hub.request(pc, { op: "history", from: Date.now() - RECENT_MS, to: Date.now() }).then(({ samples }) => {
      const first = samples.at(0)?.at ?? 0;
      const last = samples.at(-1)?.at ?? 0;
      const others = state.data[pc]?.recent.filter((s) => s.at < first || s.at > last) ?? [];
      patch(pc, { recent: [...others, ...samples].sort((a, b) => a.at - b.at).slice(-RECENT) });
    }, quiet),
  ]);
}
const refreshChats = (pc: PcId) =>
  hub.request(pc, { op: "chats" }).then(
    (chats) => patch(pc, { chats }),
    () => {},
  );

// Only the current PC sends events; the others matter for their waiting count.
let asked = 0;
function askOthers() {
  asked = Date.now();
  for (const p of state.pcs) if (p.online && p.id !== state.pc) void refreshChats(p.id);
}
// A hidden page shows the count in its title, so it asks too, but only about once a minute. A little less than
// that: a browser may wake a hidden page only once a minute, and not to the millisecond.
setInterval(() => {
  if (!document.hidden || Date.now() - asked >= 55_000) askOthers();
}, 10_000);
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) askOthers();
});

/** With the last view on the screen there is no need to ask first whether the login holds. */
export function begin() {
  if (state.auth !== "ready") return void checkSession();
  hub.watch(state.pc);
  hub.start();
}
export async function checkSession() {
  const auth = await sessionState();
  if (auth === null) {
    setTimeout(() => void checkSession(), 2_000);
    return;
  }
  const was = state.auth;
  setState({ auth });
  if (auth !== "ready") {
    hub.stop();
    forgetView();
  } else if (was !== "ready") {
    hub.watch(state.pc);
    hub.start();
  }
}

// ------------------------------------------------------------ actions

export function selectPc(pc: PcId, linked = false) {
  if (pc !== state.pc) {
    leaveChat();
    setState({ pc, zoomed: false, ...(state.pc && !linked && { chat: null, folder: null }) });
    keepPlace({ pc, window: state.window });
    showAddress(false);
  }
  hub.watch(pc);
  if (state.pcs.find((p) => p.id === pc)?.online) void refresh(pc);
}
export function stepPc(by: number) {
  const { pcs, pc } = state;
  const next = pcs[(pcs.findIndex((p) => p.id === pc) + by + pcs.length) % pcs.length];
  if (next) selectPc(next.id);
}

/** The chats screen comes back to it. */
const lastChat = new Map<PcId, string>();
const leaveChat = () => state.pc && state.chat && lastChat.set(state.pc, state.chat);
export function go(screen: Screen) {
  leaveChat();
  round = null;
  setState({ screen, chat: null });
  showAddress(true);
}
/** `follow`: the same chat goes on under a new id, so it takes the place of the last one. */
export function openChat(chat: string, follow = false) {
  // A file on top would hide it.
  setState({ screen: "chats", chat, ...(!follow && state.file !== null && { file: null, around: [] }) });
  holdRound();
  showAddress(!follow);
}
/** `step`: the back button returns to the address before. */
function showAddress(step: boolean) {
  // The list is not here yet: the name in the address is still needed.
  if (named) return;
  const name = state.pcs.find((p) => p.id === state.pc)?.name;
  const to = state.file && name ? fileAddress(name, state.file) : state.chat && name ? chatAddress(name, state.chat) : state.screen === "disk" && state.folder && name ? folderAddress(name, state.folder) : address(name, state.screen);
  if (to === location.hash) return;
  if (step) history.pushState(null, "", to);
  else history.replaceState(null, "", to);
}
/** The page before this one in the history is the screen under the file. */
let fileOnTop = false;
export function openFile(file: string, around?: string[]) {
  const step = state.file === null;
  if (step) fileOnTop = true;
  setState({ file, around: around ?? [] });
  showAddress(step);
}
export function closeFile() {
  if (fileOnTop) return history.back();
  setState({ file: null });
  showAddress(true);
}
/** On the disk screen. `null` is the home folder. */
export function openFolder(folder: string | null) {
  setState({ folder });
  showAddress(true);
}
/** What looked like a folder in the address is a file. */
export function folderIsFile(file: string) {
  fileOnTop = false;
  setState({ folder: parentOf(file), file, around: [] });
  showAddress(false);
}
function followAddress() {
  const at = readAddress(location.hash);
  const { file, chat, pc: name } = at;
  if (!file) fileOnTop = false;
  const pc = state.pcs.find((p) => p.name === name);
  setState({ screen: screenOf(location.hash), file });
  if (pc && pc.id !== state.pc) selectPc(pc.id);
  // The disk screen comes back to its folder.
  setState({ chat, ...(state.screen === "disk" && { folder: folderIn(at) }) });
  showAddress(false);
}

export const TERM_MIN = 6;
export const TERM_MAX = 24;
export function setLook(change: Partial<Look>) {
  if ("chatOrder" in change || "chatActive" in change) round = null;
  const look = { ...state.look, ...change };
  const chosen = Object.entries(look).filter(([key, v]) => v !== LOOK[key as keyof Look]);
  keep("deskroost-look", { ...Object.fromEntries(chosen), chosen: true });
  setState({ look });
}

/** Size and font of the terminals of the current PC. */
export const currentText = (s: State = state): TermText => termText(s.look, s.pc);
export function setText(change: Partial<TermText>) {
  const term = change.term === undefined ? {} : { term: Math.min(TERM_MAX, Math.max(TERM_MIN, change.term)) };
  setLook(changeText(state.look, state.pc, { ...change, ...term }));
}
export const resetText = () => setText({ term: LOOK.term });
export function setOwnText(on: boolean) {
  if (state.pc) setLook(ownText(state.look, state.pc, on));
}

/** The tabs of a PC: every tmux window, session after session. */
export const windowsOf = (tree: TmuxTree | null | undefined): TmuxWindow[] =>
  tree?.sessions.flatMap((s) => s.windows) ?? [];

/** The session that is none: terminals without tmux. */
export const NORMAL = "shells";
/** Not in tmux. tmux ids start with `@` and `%`. */
export const isNormal = (id: string | null | undefined) => !!id && /^s\d/.test(id);
export const tmuxSessions = (tree: TmuxTree | null | undefined) => tree?.sessions.filter((s) => s.id !== NORMAL) ?? [];

/** The chosen window, or the one tmux shows when that is gone. */
export function currentWindow(s: State = state): TmuxWindow | null {
  if (!s.pc) return null;
  const all = windowsOf(s.data[s.pc]?.tmux);
  return all.find((w) => w.id === s.window[s.pc ?? ""]) ?? all.find((w) => w.active) ?? all[0] ?? null;
}
export function currentPane(s: State = state): PaneId | null {
  const w = currentWindow(s);
  if (!w) return null;
  const chosen = s.pane[`${s.pc} ${w.id}`];
  const pane = w.panes.find((p) => p.id === chosen) ?? w.panes.find((p) => p.active) ?? w.panes[0];
  return pane?.id ?? null;
}
export function selectWindow(id: WindowId) {
  if (!state.pc) return;
  const window = { ...state.window, [state.pc]: id };
  keepPlace({ pc: state.pc, window });
  setState({ window, zoomed: false });
}
export function selectPane(pane: PaneId) {
  const w = windowsOf(state.data[state.pc ?? ""]?.tmux).find((x) => x.panes.some((p) => p.id === pane));
  if (!w) return;
  if (w.id !== currentWindow()?.id) selectWindow(w.id);
  setState({ pane: { ...state.pane, [`${state.pc} ${w.id}`]: pane } });
}
export function setLeft(left: Left) {
  keep("deskroost-left", { left });
  const { pc, chat, lefts } = state;
  setState({ left, ...(pc && chat && { lefts: { ...lefts, [`${pc} ${chat}`]: left } }) });
}
/** Shows a pane on the terminal screen, wherever it is. */
export function showPane(pane: PaneId) {
  selectPane(pane);
  go("terminal");
}
export function stepWindow(by: number) {
  const all = terminalRow().row;
  const at = all.findIndex((w) => w.id === currentWindow()?.id);
  const next = all[(at + by + all.length) % all.length];
  if (next) selectWindow(next.id);
  go("terminal");
}
export function stepPane(by: number) {
  const w = currentWindow();
  if (!w) return;
  const at = w.panes.findIndex((p) => p.id === currentPane());
  const next = w.panes[(at + by + w.panes.length) % w.panes.length];
  if (next) selectPane(next.id);
}

export const waitingIn = (chats: Chat[] | null | undefined): Chat[] =>
  chats?.filter((c) => c.state === "waiting") ?? [];
/** In the order of the tmux tabs. Others come last. */
export function chatsInOrder(data: Pick<PcData, "chats" | "tmux"> | undefined): Chat[] {
  const panes = windowsOf(data?.tmux).flatMap((w) => w.panes.map((p) => p.id));
  const at = (c: Chat) => (c.pane && panes.includes(c.pane) ? panes.indexOf(c.pane) : panes.length);
  return [...(data?.chats ?? [])].sort((a, b) => at(a) - at(b) || a.pid - b.pid);
}
/** Its text, or the terminal while its id is not known. */
export function showChat(c: Chat) {
  // Chosen from the list or the tabs, so swiping goes on from there in the order that they show.
  if (state.look.chatOrder === "used") round = null;
  if (c.id) openChat(c.id);
  else if (c.pane) showPane(c.pane);
}
/** The chat in the split that has the focus, else the first one in the tab. */
export function chatHere(s: State = state): Chat | null {
  const chats = s.data[s.pc ?? ""]?.chats?.filter((c) => c.id) ?? [];
  const pane = currentPane(s);
  return chats.find((c) => c.pane === pane) ?? chats.find((c) => currentWindow(s)?.panes.some((p) => p.id === c.pane)) ?? null;
}
/** The one with the last prompt first. */
export const chatsByUse = (data: Parameters<typeof chatsInOrder>[0]) => pickChats(chatsInOrder(data), "used", false, null, Date.now());
/** The tabs of a view: those in its row, then the sleeping ones that are folded away. A tab has the number of its place in both together. */
export interface Row {
  row: TmuxWindow[];
  folded: TmuxWindow[];
}
function foldAsleep(tabs: TmuxWindow[], s: State): Row {
  if (!s.look.foldAsleep) return { row: tabs, folded: [] };
  const chats = s.data[s.pc ?? ""]?.chats ?? [];
  // Beside another terminal it stays: that one is not asleep.
  const naps = tabs.filter((w) => w.panes.every((p) => isFolded(chats.find((c) => c.pane === p.id), Date.now())));
  const here = s.screen === "chats" ? chats.find((c) => c.id && c.id === s.chat)?.pane : currentPane(s);
  // The one in view is in the row too, behind the others, so that these keep their numbers.
  const open = naps.filter((w) => w.panes.some((p) => p.id === here));
  return { row: [...tabs.filter((w) => !naps.includes(w)), ...open], folded: naps.filter((w) => !open.includes(w)) };
}
export const terminalRow = (s: State = state): Row => foldAsleep(windowsOf(s.data[s.pc ?? ""]?.tmux), s);
export function chatRow(s: State = state): Row {
  const data = s.data[s.pc ?? ""];
  const tabs = tabsWithChat(windowsOf(data?.tmux), data?.chats);
  return foldAsleep(tabsArranged(s) ? tabsAsChats(tabs, chatsByUse(data)) : tabs, s);
}
const both = ({ row, folded }: Row) => [...row, ...folded];
/** The tabs above a terminal and above a chat, in the order of their numbers. */
export const terminalTabs = (s: State = state) => both(terminalRow(s));
export const chatTabs = (s: State = state) => both(chatRow(s));
/** They arrange themselves. `tmux-order.ts` does the same in tmux. */
export const tabsArranged = (s: State = state) => s.look.chatOrder === "used";

/** The chat to start with on a PC: the last one, or the first in the list. */
export function usualChat(): string | null {
  const known = chatsInOrder(state.data[state.pc ?? ""]).flatMap((c) => c.id ?? []);
  const last = lastChat.get(state.pc ?? "");
  return last && known.includes(last) ? last : (known[0] ?? null);
}
/** The order in which someone goes through the chats. It holds until they come to its end. */
let round: { pc: PcId; ids: string[] } | null = null;
const roundOf = (chats: Chat[]) => (round = state.pc ? { pc: state.pc, ids: chats.flatMap((c) => c.id ?? []) } : null);
export function holdRound() {
  if (!state.data[state.pc ?? ""]?.chats) return;
  if (round && round.pc === state.pc && (!state.chat || round.ids.includes(state.chat))) return;
  round = null;
  roundOf(chatsToStep());
}
/** The chats that a swipe or key goes through. */
export function chatsToStep(): Chat[] {
  const { chatOrder, chatActive } = state.look;
  const all = chatsInOrder(state.data[state.pc ?? ""]).filter((c) => c.id && (!isFolded(c, Date.now()) || c.id === state.chat));
  const now = pickChats(all, chatOrder, chatActive, state.chat, Date.now(), state.seats[state.pc ?? ""]);
  // Tabs and an own order do not move by themselves.
  return round && round.pc === state.pc && chatOrder !== "tabs" && chatOrder !== "mine" ? inRound(round.ids, all, now) : now;
}
export function seatChats(chats: Chat[]) {
  if (!state.pc) return;
  const seats = { ...state.seats, [state.pc]: chats.map(({ id, pid }) => ({ id, pid })) };
  keep("deskroost-chat-order", seats);
  setState({ seats });
  if (state.look.chatOrder !== "mine") setLook({ chatOrder: "mine" });
}
/** `instead`: the back button does not go through each of them. */
export function stepChat(by: 1 | -1, instead = false) {
  if (!state.phone) {
    // As the tabs above stand right now. A tab with two chats has both.
    const all = chatsInOrder(state.data[state.pc ?? ""]).filter((c) => c.id && (!isFolded(c, Date.now()) || c.id === state.chat));
    const row = chatTabs().flatMap((w) => all.filter((c) => w.panes.some((p) => p.id === c.pane)));
    const next = beside(row, state.chat, by);
    if (next?.id) openChat(next.id, instead);
    return;
  }
  let all = chatsToStep();
  const at = all.findIndex((c) => c.id === state.chat);
  let next = at < 0 ? undefined : all[at + by];
  if (!next) {
    round = null;
    all = chatsToStep();
    const others = all.filter((c) => c.id !== state.chat);
    next = by > 0 ? others[0] : others.at(-1);
  }
  if (!next?.id) return;
  roundOf(all);
  openChat(next.id, instead);
}
/** Past those that have finished. `false`: no other one is at work. */
export function stepAtWork(): boolean {
  const all = chatsToStep();
  const next = nextAtWork(all, state.chat);
  if (!next?.id) return false;
  roundOf(all);
  openChat(next.id, true);
  return true;
}
/** From every screen to the chat, not to its terminal. */
export function nextWaiting(): boolean {
  const all = chatsInOrder(state.data[state.pc ?? ""]).filter((c) => c.state === "waiting" && (c.id || c.pane));
  const at = state.screen === "chats" ? all.findIndex((c) => c.id === state.chat) : -1;
  const next = all[(at + 1) % all.length];
  if (next) showChat(next);
  return !!next;
}

addEventListener("hashchange", followAddress);
addEventListener("popstate", followAddress);
addEventListener("resize", () => {
  const phone = isPhone();
  const narrow = innerWidth < 1180;
  if (phone !== state.phone || narrow !== state.narrow) setState({ phone, narrow });
});
