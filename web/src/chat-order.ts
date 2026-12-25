// Which chats the list shows, in which order, and the way through them by swiping.

import type { Chat } from "./proto";

export type ChatOrder = "needs" | "used" | "latest" | "tabs" | "mine";
/** A chat in someone's own order. After /clear only the program is the same, after a resume only the id. */
export type Seat = Pick<Chat, "id" | "pid">;
/** When someone last opened a chat and stayed. */
export type Opened = Seat & { at: number };
export const ORDERS: [ChatOrder, string][] = [
  ["needs", "Needs you first"],
  ["used", "Last used first"],
  ["latest", "Latest first"],
  ["tabs", "As the tabs"],
  ["mine", "My own order"],
];
/** A finished chat stays among the active ones this long. */
export const ACTIVE_HOURS = 3;

export const isActive = (c: Chat, now: number) =>
  c.state !== "idle" || !!c.background || c.state_since === null || now - c.state_since < ACTIVE_HOURS * 3_600_000;

/** Opened by the user, or got a message, or finished: whatever was last. */
const lastUsed = (c: Chat, opened: Opened[]) => {
  const seen = opened.find((o) => o.id !== null && o.id === c.id) ?? opened.find((o) => o.pid === c.pid);
  return Math.max(seen?.at ?? 0, c.state_since ?? 0);
};

const RANK: Record<Chat["state"], number> = { waiting: 0, idle: 1, unknown: 2, running: 3 };
/** `chats` come in the order of the tabs, which also decides between equals. */
export function pickChats(chats: Chat[], order: ChatOrder, activeOnly: boolean, here: string | null, now: number, mine: Seat[] = [], opened: Opened[] = []): Chat[] {
  const some = activeOnly ? chats.filter((c) => isActive(c, now) || (c.id !== null && c.id === here)) : chats;
  if (order === "tabs") return some;
  if (order === "mine") {
    const at = (c: Chat) => {
      const byId = c.id === null ? -1 : mine.findIndex((m) => m.id === c.id);
      const n = byId < 0 ? mine.findIndex((m) => m.pid === c.pid) : byId;
      // New ones come last.
      return n < 0 ? mine.length : n;
    };
    return [...some].sort((a, b) => at(a) - at(b));
  }
  if (order === "used") {
    const at = new Map(some.map((c) => [c, lastUsed(c, opened)]));
    const time = (c: Chat) => at.get(c) ?? 0;
    // One that works for hours stays before those that nobody uses.
    const quiet = (c: Chat) => Number(c.state !== "running" && c.state !== "waiting" && !c.background && now - time(c) >= ACTIVE_HOURS * 3_600_000);
    return [...some].sort((a, b) => quiet(a) - quiet(b) || time(b) - time(a));
  }
  const latest = (a: Chat, b: Chat) => (b.state_since ?? 0) - (a.state_since ?? 0);
  return [...some].sort((a, b) => {
    if (order === "latest") return latest(a, b);
    // Whoever waits longest is first, but what finished last is freshest in mind.
    return RANK[a.state] - RANK[b.state] || (a.state === "waiting" ? latest(b, a) : latest(a, b));
  });
}

/** The chats of a round that still run, in its order, then those that came since. An answer changes the order, but nobody loses their place. */
export function inRound(round: string[], chats: Chat[], now: Chat[]): Chat[] {
  const kept = round.flatMap((id) => chats.find((c) => c.id === id) ?? []);
  return [...kept, ...now.filter((c) => c.id !== null && !round.includes(c.id))];
}

export const put = <T>(list: T[], from: number, to: number): T[] => {
  const next = [...list];
  next.splice(to, 0, ...next.splice(from, 1));
  return next;
};
/** `all` with the shown ones in the order of `next`. The ones that are not shown stay where they are. */
export function seated<T>(all: T[], next: T[]): T[] {
  const left = [...next];
  return all.map((c) => (next.includes(c) ? (left.shift() ?? c) : c));
}
/** Swiping leaves it out. */
export const isAside = (c: Seat, aside: Seat[]) => aside.some((m) => (m.id !== null && m.id === c.id) || m.pid === c.pid);

/** The next one after `id` that is at work or waits for the user, round and round. `null`: there is no other. */
export function nextAtWork(all: Chat[], id: string | null): Chat | null {
  const at = all.findIndex((c) => c.id === id);
  return [...all.slice(at + 1), ...all.slice(0, Math.max(0, at))].find((c) => c.state === "running" || c.state === "waiting") ?? null;
}
