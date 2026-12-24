// Which chats the list shows, in which order, and the way through them by swiping.

import type { Chat } from "./proto";

export type ChatOrder = "needs" | "latest" | "tabs";
export const ORDERS: [ChatOrder, string][] = [
  ["needs", "Needs you first"],
  ["latest", "Latest first"],
  ["tabs", "As the tabs"],
];
/** A finished chat stays among the active ones this long. */
export const ACTIVE_HOURS = 3;

export const isActive = (c: Chat, now: number) =>
  c.state !== "idle" || c.state_since === null || now - c.state_since < ACTIVE_HOURS * 3_600_000;

const RANK: Record<Chat["state"], number> = { waiting: 0, idle: 1, unknown: 2, running: 3 };
/** `chats` come in the order of the tabs, which also decides between equals. */
export function pickChats(chats: Chat[], order: ChatOrder, activeOnly: boolean, here: string | null, now: number): Chat[] {
  const some = activeOnly ? chats.filter((c) => isActive(c, now) || (c.id !== null && c.id === here)) : chats;
  if (order === "tabs") return some;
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
