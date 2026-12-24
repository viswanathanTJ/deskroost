// Terminals below a chat: the other splits of its tmux tab, Claude's own screen, and new ones opened from there.

import { getState, hub, setState, windowsOf } from "./state";
import type { Chat, PaneId, TmuxTree } from "./proto";
import { toast } from "./ui";

export interface Dock {
  open: boolean;
  large: boolean;
  pane: PaneId | null;
}
export const SHUT: Dock = { open: false, large: false, pane: null };
export interface Docked {
  pane: PaneId;
  window: string;
  name: string;
  /** A tmux tab of its own, which may take the size of the panel. The splits beside Claude may not: it would shrink too. */
  own: boolean;
}

/** One that was opened below a chat. tmux counts its panes from 0 again after a restart, so the program is part of it. */
export interface Made {
  id: PaneId;
  pid: number;
}
/** `made`: those of this chat. */
export function dockedIn(tree: TmuxTree | null | undefined, chatPane: PaneId | null | undefined, made: Made[], /** Panes with a Claude. */ claudes: ReadonlySet<PaneId | null> = new Set()): Docked[] {
  const all = windowsOf(tree);
  const w = all.find((x) => x.panes.some((p) => p.id === chatPane));
  const beside = (w?.panes ?? []).map((p): Docked => ({ pane: p.id, window: w?.id ?? "", name: p.id === chatPane ? "Claude’s screen" : p.command, own: false }));
  const own = made.flatMap(({ id, pid }): Docked[] => {
    const at = all.find((x) => x.panes.some((p) => p.id === id && p.pid === pid));
    // Split later on the terminal screen it is no longer only for this panel.
    return at && at.id !== w?.id ? [{ pane: id, window: at.id, name: at.panes.find((p) => p.id === id)?.command ?? "shell", own: at.panes.length === 1 && !claudes.has(id) }] : [];
  });
  return [...beside.filter((d) => d.pane !== chatPane), ...own, ...beside.filter((d) => d.pane === chatPane)];
}

const KEPT = "deskroost-docked";
/** By PC and chat. */
let made: Record<string, Made[]> = {};
/** Again before each change: another browser tab may have added some. */
function read() {
  try {
    made = JSON.parse(localStorage.getItem(KEPT) ?? "{}") as Record<string, Made[]>;
  } catch {
    // Only those of this page are known then. They are still tabs on the terminal screen.
  }
}
read();
function keep() {
  try {
    localStorage.setItem(KEPT, JSON.stringify(made));
  } catch {
    // Private mode. Known until the page closes.
  }
}
export const madeFor = (key: string): Made[] => made[key] ?? [];
/** After /clear or /resume the same Claude has another chat. What was open around it stays. */
export function followChat(pc: string, from: string, to: string) {
  const [a, b] = [`${pc} ${from}`, `${pc} ${to}`];
  const s = getState();
  read();
  const moved = made[a];
  if (moved) {
    made = { ...made, [b]: [...(made[b] ?? []), ...moved] };
    delete made[a];
    keep();
  }
  const move = <T,>(all: Record<string, T>): Record<string, T> => {
    const { [a]: old, ...rest } = all;
    return old === undefined ? all : { [b]: old, ...rest };
  };
  setState({ docks: move(s.docks), docs: move(s.docs), lefts: move(s.lefts) });
}

const keyNow = () => `${getState().pc} ${getState().chat}`;
/** Something else than the screen of Claude itself. */
export const hasShell = (all: Docked[], chat: PaneId | null | undefined) => all.some((d) => d.pane !== chat);
/** Until someone opens or closes it: open when a terminal runs beside this Claude and there is room. */
export const usualDock = (all: Docked[], chat: PaneId | null | undefined, room = !getState().phone && innerHeight >= 640): Dock => ({ ...SHUT, open: room && hasShell(all, chat) });
export const dockNow = (): Dock => getState().docks[keyNow()] ?? usualDock(dockedNow(), chatPane());
export function setDock(change: Partial<Dock>) {
  setState({ docks: { ...getState().docks, [keyNow()]: { ...dockNow(), ...change } } });
}
export const chatPane = () => {
  const s = getState();
  return s.data[s.pc ?? ""]?.chats?.find((c) => c.id && c.id === s.chat)?.pane ?? null;
};
export const dockedNow = () => {
  const data = getState().data[getState().pc ?? ""];
  return dockedIn(data?.tmux, chatPane(), madeFor(keyNow()), claudesIn(data?.chats));
};
export const claudesIn = (chats: Chat[] | null | undefined) => new Set(chats?.map((c) => c.pane));
export const shownIn = (all: Docked[], d: Dock) => all.find((x) => x.pane === d.pane) ?? all[0];

const panesOf = (pc: string) => windowsOf(getState().data[pc]?.tmux).flatMap((w) => w.panes);
/** The program in the new pane, once it is known here. */
async function arrived(pc: string, id: PaneId): Promise<number | null> {
  for (let i = 0; i < 100; i++) {
    const pane = panesOf(pc).find((p) => p.id === id);
    if (pane) return pane.pid;
    await new Promise((r) => setTimeout(r, 30));
  }
  return null;
}
/** A new tmux tab in the folder of the chat, shown here. */
export async function addDocked(): Promise<boolean> {
  const { pc, data } = getState();
  const pane = chatPane();
  const session = data[pc ?? ""]?.tmux?.sessions.find((s) => s.windows.some((w) => w.panes.some((p) => p.id === pane)));
  const key = keyNow();
  if (!pc || !pane || !session) {
    toast("This chat does not run in tmux, so there is no place for a terminal");
    return false;
  }
  try {
    const id = await hub.request(pc, { op: "new_window", session: session.id, beside: pane, folder: null });
    // The answer can be faster than the news about the tab. Shown before that, the panel would have another terminal.
    const pid = await arrived(pc, id);
    if (pid === null) {
      toast("The terminal is open, but did not show up here. Look on the Terminal screen", "err");
      return false;
    }
    const live = new Map(panesOf(pc).map((p) => [p.id, p.pid]));
    read();
    // Of this PC only those that still exist, so that the list does not grow.
    made = Object.fromEntries(Object.entries(made).map(([k, all]) => [k, k.startsWith(`${pc} `) ? all.filter((x) => live.get(x.id) === x.pid) : all] as const).filter(([, all]) => all.length));
    made[key] = [...(made[key] ?? []), { id, pid }];
    keep();
    if (keyNow() === key) setDock({ open: true, pane: id });
    return true;
  } catch (e) {
    toast(`No terminal was opened: ${e instanceof Error ? e.message : "no answer"}`, "err");
    return false;
  }
}
export function stepDocked(by: number) {
  const all = dockedNow();
  const now = shownIn(all, dockNow());
  const next = now && all[(all.indexOf(now) + by + all.length) % all.length];
  if (next) setDock({ open: true, pane: next.pane });
}
