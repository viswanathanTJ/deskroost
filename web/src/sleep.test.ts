import { describe, expect, it } from "vitest";
import type { Chat } from "./proto";
import { busy, goesOnAs, isAsleep, isAway, isClosed, isFolded, type Sleep, unused } from "./sleep";

const NOW = 100 * 60_000;
const nap = (part: Partial<Sleep> = {}): Sleep => ({ state: "awake", since: null, freed: 0, keep: false, trouble: null, ...part });
const chat = (id: string, minutes: number, part: Partial<Chat> = {}): Chat => ({ id, name: id, profile: "default", pid: 1, pane: `%${id}`, cwd: "/a", state: "idle", state_since: NOW - minutes * 60_000, model: null, rss_bytes: 1, sleep: nap(), ...part });

describe("chats that can sleep", () => {
  const found = (...chats: Chat[]) => unused(chats, "here", NOW).map((c) => c.id);
  it("are those that nobody used for a while", () => {
    expect(found(chat("old", 20), chat("new", 14), chat("here", 90))).toEqual(["old"]);
    expect(found(chat("asked", 50, { prompted_at: NOW - 60_000 }))).toEqual([]);
  });
  it("are not at work, waiting, kept, outside tmux, asleep or on an older PC", () => {
    const old = (part: Partial<Chat>) => chat("x", 90, part);
    expect(found(old({ state: "running" }), old({ state: "waiting" }), old({ state: "unknown" }), old({ background: true }), old({ running: 2 }))).toEqual([]);
    expect(found(old({ pane: null }), old({ sleep: undefined }), old({ sleep: nap({ keep: true }) }), old({ sleep: nap({ state: "asleep", since: 1 }) }))).toEqual([]);
  });
  it("tell why not", () => {
    expect(busy(chat("a", 1))).toBeNull();
    expect(busy(chat("a", 1, { state: "running" }))).toBe("it is at work");
  });
});

it("a chat that wakes has a Claude again before it can take messages", () => {
  const as = (sleep?: Sleep) => ({ sleep });
  const [asleep, called, started] = [as(nap({ state: "asleep", since: 1 })), as(nap({ state: "waking", since: 1 })), as(nap({ state: "waking" }))];
  expect([asleep, called, started, as(nap()), as()].map((c) => [isAsleep(c), isAway(c), isClosed(c)])).toEqual([
    [true, true, true],
    [false, true, true],
    [false, true, false],
    [false, false, false],
    [false, false, false],
  ]);
});

it("the page goes along when a chat goes on under another id", () => {
  const old = chat("old", 1, { pid: 7 });
  const other = chat("other", 1, { pid: 8 });
  const branch = chat("new", 1, { pid: 7 });
  // After /clear, and after /branch, where the original is still listed.
  expect(goesOnAs([branch, other], "old", old)).toBe("new");
  const original = chat("old", 1, { pid: 9, sleep: nap({ state: "asleep", since: 1, branched: true }) });
  expect(goesOnAs([branch, original], "old", old)).toBe("new");
  // Opened later, it stays.
  expect(goesOnAs([branch, original], "old", null)).toBeUndefined();
  expect(goesOnAs([branch, original], "old", original)).toBeUndefined();
  // In the background: with its program, and without.
  expect(goesOnAs([other, chat("job", 1, { pid: 10, was: "old" })], "old", null)).toBe("job");
  expect(goesOnAs([other, chat("job", 1, { pid: 10, name: "old", detached: true })], "old", old)).toBe("job");
  expect(goesOnAs([other, chat("job", 1, { pid: 10, name: "old" })], "old", old)).toBeUndefined();
  expect(goesOnAs([old, other], "old", old)).toBeUndefined();
});

it("the original of a new branch stays among the others for an hour", () => {
  const at = (minutes: number, branched: boolean) => ({ sleep: nap({ state: "asleep", since: NOW - minutes * 60_000, branched }) });
  expect([at(5, true), at(61, true), at(5, false)].map((c) => isFolded(c, NOW))).toEqual([false, true, true]);
  expect(isAway({ detached: true })).toBe(true);
});
