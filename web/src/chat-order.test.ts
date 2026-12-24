import { expect, test } from "vitest";
import { inRound, moved, pickChats } from "./chat-order";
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
  expect(moved(["a", "b", "c"], ["a", "b", "c"], 0, 2)).toEqual(["b", "c", "a"]);
  expect(moved(["a", "b", "c"], ["a", "b", "c"], 2, 0)).toEqual(["c", "a", "b"]);
  // "x" is hidden and stays second.
  expect(moved(["a", "x", "b", "c"], ["a", "b", "c"], 2, 0)).toEqual(["c", "x", "a", "b"]);
});
