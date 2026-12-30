import { expect, test } from "vitest";
import type { Chat, TmuxTree } from "./proto";
import { movesTo, sessionLabel, tabsArrangedBy, tabsAsChats, tabsWithChat, withMoved } from "./tab-order";

const w = (id: string) => ({ id, panes: [{ id: `%${id}` }] });
const tree = { sessions: [{ id: "$0", windows: ["a", "b", "c"].map(w) }, { id: "$1", windows: [w("x")] }] } as unknown as TmuxTree;
const order = (t: TmuxTree | null) => t?.sessions.map((s) => s.windows.map((x) => x.id).join("")).join(" ");

test("a tab put elsewhere", () => {
  expect(order(withMoved(tree, "a", "c", true))).toBe("bca x");
  expect(order(withMoved(tree, "c", "a", false))).toBe("cab x");
  expect(order(tree)).toBe("abc x");
});
test("a tab stays in its session", () => {
  for (const [from, to] of [["a", "x"], ["a", "a"], ["gone", "a"], ["a", "gone"]] as const) expect(withMoved(tree, from, to, true)).toBeNull();
});
test("the chat view has only tabs with a chat", () => {
  const all = tree.sessions.flatMap((s) => s.windows);
  expect(tabsWithChat(all, [{ pane: "%b" }, { pane: "%x" }, { pane: null }] as Chat[]).map((x) => x.id)).toEqual(["b", "x"]);
  expect(tabsWithChat(all, null)).toEqual([]);
});
test("tabs stand as their chats do", () => {
  const all = tree.sessions.flatMap((s) => s.windows);
  expect(tabsAsChats(all, [{ pane: "%x" }, { pane: null }, { pane: "%b" }] as Chat[]).map((x) => x.id).join("")).toBe("xbac");
});
test("in tmux too, tabs without a chat stay where they are", () => {
  const all = ["a", "sh", "b", "c"].map(w) as unknown as TmuxTree["sessions"][0]["windows"];
  const by = (...panes: string[]) => tabsArrangedBy(all, panes.map((p) => ({ pane: `%${p}` })) as Chat[]).map((x) => x.id);
  expect(by("c", "a", "b")).toEqual(["c", "sh", "a", "b"]);
  expect(by("a", "b", "c")).toEqual(["a", "sh", "b", "c"]);
  expect(by()).toEqual(["a", "sh", "b", "c"]);
});
test("the moves lead to the wanted order", () => {
  const after = (now: string, then: string) => {
    const row = [...now];
    const moves = movesTo([...now], [...then]);
    for (const { window, beside } of moves) {
      row.splice(row.indexOf(window), 1);
      row.splice(row.indexOf(beside), 0, window);
    }
    return [row.join(""), moves.length];
  };
  expect(after("abcd", "dabc")).toEqual(["dabc", 1]);
  expect(after("abcd", "abcd")).toEqual(["abcd", 0]);
  for (const then of ["dcba", "bcda", "badc", "cadb"]) expect(after("abcd", then)[0]).toBe(then);
});
test("a session with only a number says what it is", () => {
  expect([sessionLabel("3"), sessionLabel("work"), sessionLabel("3d")]).toEqual(["Session 3", "work", "3d"]);
});
