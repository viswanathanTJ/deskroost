import { expect, test } from "vitest";
import { inOrder, matches, named, visited } from "./recent";

const tabs = ["a", "b", "c", "d"].map((id) => ({ id }));
const ids = (used: string[], here: string | null) => inOrder(tabs, used, here).map((t) => t.id).join("");

test("the last used tab comes first and the one in view last", () => {
  expect(visited(visited(["b", "a"], "c"), "a")).toEqual(["a", "c", "b"]);
  expect(ids(["c", "b", "a"], "c")).toBe("badc");
  expect(ids([], null)).toBe("abcd");
  // Closed tabs do not matter.
  expect(ids(["x", "d"], "x")).toBe("dabc");
});

test("words in any order", () => {
  expect(matches("2 checkout ~/code/shop-web waiting", "shop CHECK")).toBe(true);
  expect(matches("2 checkout ~/code/shop-web waiting", "shop api")).toBe(false);
  expect(matches("anything", "  ")).toBe(true);
});

test("chats by name", () => {
  const all = ["Fix the desk lamp", "desk-voice", "shop", "Desk-brag"].map((title) => ({ title }));
  const found = (query: string) => named(all, query).map((c) => c.title);
  expect(found("desk-")).toEqual(["desk-voice", "Desk-brag"]);
  expect(found(" desk")).toEqual(["desk-voice", "Desk-brag", "Fix the desk lamp"]);
  expect(found("voice desk")).toEqual(["desk-voice"]);
  expect(found("  ")).toEqual([]);
});
