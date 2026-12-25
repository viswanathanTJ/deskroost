import { expect, test } from "vitest";
import { inRound, isActive, isAside, nextAtWork, pickChats, put, seated } from "./chat-order";
import type { Chat } from "./proto";

const NOW = 100 * 3_600_000;
const chat = (id: string, state: Chat["state"], hours: number | null) =>
  ({ id, state, state_since: hours === null ? null : NOW - hours * 3_600_000 }) as Chat;
const ids = (all: Chat[]) => all.map((c) => c.id).join(" ");
const all = [chat("works", "running", 1), chat("old", "idle", 9), chat("asks", "waiting", 0.1), chat("done", "idle", 0.2), chat("asks-long", "waiting", 5), chat("done-before", "idle", 2)];

test("the order of chats", () => {
  expect(ids(pickChats(all, "needs", false, null, NOW))).toBe("asks-long asks done done-before old works");
  expect(ids(pickChats(all, "latest", false, null, NOW))).toBe("asks done works done-before asks-long old");
  expect(pickChats(all, "tabs", false, null, NOW)).toEqual(all);
});

test("last used first", () => {
  const some = [chat("quiet", "idle", 9), chat("works-long", "running", 8), chat("done", "idle", 1), chat("read", "idle", 20), chat("new", "idle", 0)].map((c, pid) => ({ ...c, pid }));
  const used = (opened: { id: string | null; pid: number; at: number }[]) => ids(pickChats(some, "used", false, null, NOW, [], opened));
  expect(used([])).toBe("new done works-long quiet read");
  // Opened a moment ago. After /clear only the program is the same.
  expect(used([{ id: "read", pid: 77, at: NOW - 60_000 }])).toBe("new read done works-long quiet");
  expect(used([{ id: "before", pid: 0, at: NOW + 1 }])).toBe("quiet new done works-long read");
});

test("only active chats, and the open one", () => {
  expect(ids(pickChats(all, "tabs", true, null, NOW))).toBe("works asks done asks-long done-before");
  expect(ids(pickChats(all, "tabs", true, "old", NOW))).toBe(ids(all));
  // Nothing says how long it is quiet.
  expect(ids(pickChats([chat("x", "idle", null)], "needs", true, null, NOW))).toBe("x");
});

test("an answer does not change the round", () => {
  const answered = all.map((c) => (c.id === "asks" ? chat("asks", "running", 0) : c)).filter((c) => c.id !== "done");
  const now = pickChats([...answered, chat("new", "waiting", 0)], "needs", true, null, NOW);
  expect(ids(inRound(["asks-long", "asks", "done", "done-before"], answered, now))).toBe("asks-long asks done-before new works");
});

test("an own order", () => {
  const some = [chat("a", "idle", 1), chat("b", "running", 1), chat("c", "waiting", 1), chat("new", "idle", 1)].map((c, pid) => ({ ...c, pid }));
  // "b" got a new id through /clear, and "a" another program through a resume.
  const mine = [{ id: "c", pid: 2 }, { id: "before", pid: 1 }, { id: "a", pid: 77 }];
  expect(ids(pickChats(some, "mine", false, null, NOW, mine))).toBe("c b a new");
});

test("a row put elsewhere", () => {
  expect([put(["a", "b", "c"], 0, 2), put(["a", "b", "c"], 2, 0)]).toEqual([["b", "c", "a"], ["c", "a", "b"]]);
  // "x" is hidden and stays second.
  expect(seated(["a", "x", "b", "c"], ["c", "a", "b"])).toEqual(["c", "x", "a", "b"]);
});

test("a chat that is left out stays so after /clear and after a resume", () => {
  const aside = [{ id: "a", pid: 1 }];
  expect([{ id: "a", pid: 9 }, { id: "new", pid: 1 }, { id: "b", pid: 2 }].map((c) => isAside(c, aside))).toEqual([true, true, false]);
  expect(isAside({ id: null, pid: 3 }, [{ id: null, pid: 4 }])).toBe(false);
});

test("background work keeps a chat among the active ones", () => {
  const c = { state: "idle", state_since: 0 } as Chat;
  expect([isActive(c, 1e9), isActive({ ...c, background: true }, 1e9)]).toEqual([false, true]);
});

test("a tap goes round the chats at work", () => {
  const next = (id: string | null, of = all) => nextAtWork(of, id)?.id ?? null;
  expect(["works", "asks", "asks-long"].map((id) => next(id))).toEqual(["asks", "asks-long", "works"]);
  // From one that has finished, or that swiping skips.
  expect([next("done"), next("done-before"), next("elsewhere")]).toEqual(["asks-long", "works", "works"]);
  expect(next("works", all.slice(0, 2))).toBeNull();
});
