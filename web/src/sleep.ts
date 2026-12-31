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
  | { do: "wake"; chat: ChatId; text: string; pictures: string[]; once?: string }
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
  /** Nobody let it sleep: its terminal went on with a branch of it. Older PCs do not tell. */
  branched?: boolean;
}

type Sleeper = Pick<Chat, "sleep" | "detached">;
export const isAsleep = (c: Sleeper | null | undefined) => c?.sleep?.state === "asleep";
/** No Claude runs for it right now, also not yet. */
export const isClosed = (c: Sleeper | null | undefined) => c?.sleep?.since != null;
/** It takes messages only through its PC, which hands them on when Claude is ready. */
export const isAway = (c: Sleeper | null | undefined) => !!c?.detached || (!!c?.sleep && c.sleep.state !== "awake");

/**
 * The chat to show instead of the one with this id, which was `before` when it was last awake. `undefined`: it stays.
 * After /clear, /resume and /branch the same program goes on with another one, and in the background a chat gets another id.
 */
export function goesOnAs(chats: Chat[], id: string, before: Chat | null): string | undefined {
  const live = chats.find((c) => c.id === id);
  // Whoever branches a chat goes on in the branch. The original has just fallen asleep.
  if (live && !(live.sleep?.branched && before && !isAsleep(before))) return;
  const next =
    chats.find((c) => c.was === id) ??
    chats.find((c) => c.pid === before?.pid) ??
    // Its program ended when it went there, so only the name is left to tell.
    chats.find((c) => c.detached && !!c.name && c.name === before?.name && c.cwd === before.cwd);
  return next?.id && next.id !== id ? next.id : undefined;
}

const MINUTE = 60_000;
/** The original of a new branch was in use just before, so it stays among the others for a while. */
const BRANCH_STAYS = 60 * MINUTE;
export const isFolded = (c: Sleeper | null | undefined, now: number) => isAsleep(c) && !(c?.sleep?.branched && now - (c.sleep.since ?? 0) < BRANCH_STAYS);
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
