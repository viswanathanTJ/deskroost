// Chats that nobody uses for a while sleep: Claude is closed on the PC, and opened again with the next message.

import type { Chat, Millis } from "./proto";

type ChatId = string;

export interface Rules {
  on: boolean;
  after_minutes: number;
  when_short: boolean;
  after_restart: boolean;
}
export type Req =
  | { do: "rules" }
  | { do: "set_rules"; rules: Rules }
  | { do: "sleep"; chats: ChatId[] }
  | { do: "wake"; chat: ChatId; text: string; pictures: string[] }
  | { do: "keep"; chat: ChatId; on: boolean }
  | { do: "drafts"; chats: ChatId[] }
  | { do: "forget"; chat: ChatId };
export interface Slept {
  chats: ChatId[];
  freed: number;
  why: string[];
}
export type Reply = { is: "rules"; data: Rules } | { is: "slept"; data: Slept } | { is: "done" };
export interface Sleep {
  state: "awake" | "asleep" | "waking";
  since: Millis | null;
  freed: number;
  keep: boolean;
  trouble: string | null;
}

type Sleeper = Pick<Chat, "sleep">;
export const isAsleep = (c: Sleeper | null | undefined) => c?.sleep?.state === "asleep";
/** No Claude runs for it right now, also not yet. */
export const isClosed = (c: Sleeper | null | undefined) => c?.sleep?.since != null;
/** It takes messages only through its PC, which hands them on when Claude is ready. */
export const isAway = (c: Sleeper | null | undefined) => !!c?.sleep && c.sleep.state !== "awake";

const MINUTE = 60_000;
/** A chat that was just used is left alone, also when memory is short. */
const NOT_BEFORE = 15 * MINUTE;
/** Why it cannot sleep now. As on the PC, which also looks at its screen. */
export function busy(c: Chat): string | null {
  if (c.state === "running") return "it is at work";
  if (c.state === "waiting") return "it waits for you";
  if (c.background || c.running) return "commands or agents still run";
  return c.state === "unknown" ? "its state is not known" : null;
}
/** Those that can sleep now without anybody missing them. `here` is the one in view. */
export const unused = (chats: Chat[], here: string | null, now: number): Chat[] =>
  chats.filter((c) => c.id && c.id !== here && c.pane && c.sleep?.state === "awake" && !c.sleep.keep && !busy(c) && now - Math.max(c.state_since ?? now, c.prompted_at ?? 0) >= NOT_BEFORE);
export const held = (chats: Chat[]) => chats.reduce((n, c) => n + c.rss_bytes, 0);
export const freed = (chats: Chat[]) => chats.reduce((n, c) => n + (c.sleep?.freed ?? 0), 0);
