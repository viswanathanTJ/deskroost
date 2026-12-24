// Which programs belong together, and what ends with them. No page and no hub in here.

import type { Chat, PaneId, Process, TmuxPane, TmuxTree, WindowId } from "../proto";

/** As `NORMAL` in state.ts. */
const tmuxSessions = (tree: TmuxTree) => tree.sessions.filter((s) => s.id !== "shells");

const SHELLS = new Set(["bash", "zsh", "fish", "sh", "dash", "ksh", "nu", "tcsh", "csh", "ash", "elvish", "xonsh"]);
export const isShell = (name: string) => SHELLS.has(name);
/** Without these the desktop logs out. */
const SESSION = /^(gnome-shell|gnome-session|plasmashell|plasma_session|startplasma|ksmserver|kwin_|xfce4-session|cinnamon|mate-session|lxqt-session|sway|Hyprland|hyprland|niri|river|labwc|i3$|Xorg|gdm-|sddm|systemd$|dbus-daemon|dbus-broker)/;
export const isSession = (name: string) => SESSION.test(name);

type Exact = Pick<Process, "pid" | "start_ticks">;
export const same = (a: Exact, b: Exact) => a.pid === b.pid && a.start_ticks === b.start_ticks;

/** From a process up to the first one, itself included. */
function* upwards(pid: number, parent: Map<number, number>) {
  let at: number | undefined = pid;
  for (let i = 0; at && i < 64; i++) {
    yield at;
    at = parent.get(at);
  }
}
const parents = (all: Process[]) => new Map(all.map((p) => [p.pid, p.ppid]));

/** The chat a process belongs to. Every chat is an app of its own, together with what it started. */
export function chatFinder(all: Process[], chats: Chat[]): (p: Process) => Chat | null {
  const parent = parents(all);
  const byPid = new Map(chats.map((c) => [c.pid, c]));
  return (p) => {
    for (const pid of upwards(p.pid, parent)) {
      const chat = byPid.get(pid);
      if (chat) return chat;
    }
    return null;
  };
}
export const chatApp = (pid: number) => `chat ${pid}`;
export function appFinder(all: Process[], chats: Chat[]): (p: Process) => string {
  const chatOf = chatFinder(all, chats);
  return (p) => {
    const chat = chatOf(p);
    return chat ? chatApp(chat.pid) : p.app;
  };
}

/** Why a process cannot be ended, as far as the list tells. The PC decides again. */
export function refusal(p: Process, me: string | undefined): string | null {
  if (p.pid === 1) return "is the first process of the PC";
  if (p.app === "kernel") return "is part of the Linux kernel";
  if (p.name.startsWith("tmux: server")) return "holds every tab and chat";
  if (me && p.user !== me) return `belongs to ${p.user}`;
  return null;
}
/** The user DeskRoost runs as: whoever owns the shells in the tabs. */
export function userOf(all: Process[], tree: TmuxTree | null): string | undefined {
  const pids = new Set(tree?.sessions.flatMap((s) => s.windows).flatMap((w) => w.panes).map((p) => p.pid));
  return all.find((p) => pids.has(p.pid))?.user;
}

export interface Loss {
  /** Chats that are in the group or were started from it. */
  chats: Chat[];
  /** Other programs started from the group. */
  below: Process[];
  session: boolean;
  /** A Claude program that is not in the list of chats, such as one outside a terminal. */
  claude: boolean;
}
export function lossOf(group: Process[], all: Process[], chats: Chat[]): Loss {
  const parent = parents(all);
  const pids = new Set(group.map((p) => p.pid));
  const inside = (pid: number) => [...upwards(pid, parent)].some((x) => pids.has(x));
  const lost = chats.filter((c) => inside(c.pid));
  const chatOf = chatFinder(all, lost);
  const below = all.filter((p) => !pids.has(p.pid) && inside(p.pid));
  return {
    chats: lost,
    below: below.filter((p) => !chatOf(p)),
    claude: [...group, ...below].some((p) => p.name === "claude" && !chatOf(p)),
    session: [...group, ...below].some((p) => isSession(p.name)),
  };
}

/** What runs in a pane besides a shell that waits for a command. Nothing when it can close at once. */
export function runningIn(pane: TmuxPane, all: Process[], chats: Chat[]): string | null {
  const root = all.find((p) => p.pid === pane.pid);
  if (!root) return null;
  const alive = chats.some((c) => c.pane === pane.id && all.some((p) => p.pid === c.pid));
  if (alive) return "Claude";
  const programs = isShell(root.name) ? all.filter((p) => p.ppid === root.pid) : [root];
  const front = programs.find((p) => p.name === pane.command) ?? programs[0];
  if (!front) return null;
  const more = programs.length - 1;
  return `${front.name === "claude" ? "Claude" : front.name}${more ? ` and ${more} more` : ""}`;
}

/** What is shown after `gone`: the one that takes its place, else the one before it. */
export function neighbour<T extends string>(list: T[], gone: T, exists: (x: T) => boolean): T | null {
  const at = list.indexOf(gone);
  if (at < 0) return null;
  const usable = (x: T) => x !== gone && exists(x);
  return list.slice(at + 1).find(usable) ?? list.slice(0, at).reverse().find(usable) ?? null;
}

export interface Last {
  sessions: string[];
  /** Ordinary terminals that show one of these sessions. */
  terminals: number;
  /** tmux ends as well. */
  all: boolean;
}
/** The sessions that end when this window closes. */
export function lastIn(tree: TmuxTree, window: WindowId): Last | null {
  // Normal terminals are listed as a session, too, but nothing ends with the last of them.
  const sessions = tmuxSessions(tree);
  const ending = sessions.filter((s) => s.windows.every((w) => w.id === window));
  if (!ending.length) return null;
  return {
    sessions: ending.map((s) => s.name),
    terminals: ending.reduce((n, s) => n + s.other_clients, 0),
    all: ending.length === sessions.length,
  };
}
export const windowOfPane = (tree: TmuxTree | null | undefined, pane: PaneId) =>
  tree?.sessions.flatMap((s) => s.windows).find((w) => w.panes.some((p) => p.id === pane));
