import { expect, test } from "vitest";
import type { Chat, TmuxTree } from "./proto";
import { sessionLabel, tabsAsChats, tabsWithChat, withMoved } from "./tab-order";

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
test("a session with only a number says what it is", () => {
  expect([sessionLabel("3"), sessionLabel("work"), sessionLabel("3d")]).toEqual(["Session 3", "work", "3d"]);
});
