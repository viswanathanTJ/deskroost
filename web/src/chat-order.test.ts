import { expect, test } from "vitest";
import { beside, folderOf, inFolder, inRound, isActive, nextAtWork, pickChats, put, seated } from "./chat-order";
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

test("the last prompt first, whatever the chats do", () => {
  const some = [chat("a", "idle", 9), chat("b", "running", 0), chat("c", "waiting", 1), chat("new", "idle", 0)].map((c, i) => ({ ...c, prompted_at: NOW - [2, 5, 1, 0][i]! * 60_000 }));
  expect(ids(pickChats(some, "used", false, null, NOW))).toBe("new c a b");
  const later = some.map((c) => ({ ...c, state: "idle" as const, state_since: NOW }));
  expect(ids(pickChats(later, "used", false, null, NOW))).toBe("new c a b");
  // A PC with an older DeskRoost.
  expect(ids(pickChats([chat("x", "idle", 2), chat("y", "idle", 1)], "used", false, null, NOW))).toBe("y x");
});

test("the keys go through the row as it stands", () => {
  const row = ["a", "b", "c", "d"].map((id, pid) => ({ ...chat(id, "idle", 1), pid }));
  const go = (id: string | null, by: 1 | -1) => beside(row, id, by)?.id;
  expect([go("a", 1), go("b", 1), go("d", 1), go("a", -1), go("d", -1)]).toEqual(["b", "c", "a", "d", "c"]);
  // From nowhere.
  expect([go(null, 1), go(null, -1)]).toEqual(["a", "d"]);
  expect(beside(row.slice(0, 1), "a", 1)).toBeNull();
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

test("background work keeps a chat among the active ones", () => {
  const c = { state: "idle", state_since: 0 } as Chat;
  expect([isActive(c, 1e9), isActive({ ...c, background: true }, 1e9)]).toEqual([false, true]);
});

test("a tap goes round the chats at work", () => {
  const next = (id: string | null, of = all) => nextAtWork(of, id)?.id ?? null;
  expect(["works", "asks", "asks-long"].map((id) => next(id))).toEqual(["asks", "asks-long", "works"]);
  // From one that has finished, or that does not run.
  expect([next("done"), next("done-before"), next("elsewhere")]).toEqual(["asks-long", "works", "works"]);
  expect(next("works", all.slice(0, 2))).toBeNull();
});

test("the chats of a folder are those in it and below it", () => {
  const at = (cwd: string) => inFolder({ cwd } as Chat, "/work/shop");
  expect([at("/work/shop"), at("/work/shop/app"), at("/work/shop/.claude/worktrees/x"), at("/work"), at("/work/shop-old")]).toEqual([true, true, true, false, false]);
  expect(inFolder({ cwd: "/etc" } as Chat, "/")).toBe(true);
  // A worktree that Claude Code made belongs to the folder it was made in.
  expect([folderOf("/work/shop/.claude/worktrees/fix/app"), folderOf("/work/shop"), folderOf("/")]).toEqual(["/work/shop", "/work/shop", "/"]);
});
