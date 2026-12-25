import { expect, test } from "vitest";
import { chatsFor, foldersFor, inOrder, matches, named, visited } from "./recent";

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

test("few chats beside the folders, and all of them after c:", () => {
  const named = ["exam 1", "exam 2", "exam 3", "exam 4"].map((title) => ({ title }));
  const chats = [{ title: "Your task is exam", unnamed: true }, ...named, { title: "shop" }];
  expect(chatsFor(chats, "exam")).toEqual({ only: false, found: named.slice(0, 3), more: 2 });
  expect(chatsFor(chats, "C: exam")).toEqual({ only: true, found: [...named, chats[0]], more: 0 });
  expect(chatsFor(chats, "c:").found.length).toBe(6);
  expect(chatsFor(chats, "")).toEqual({ only: false, found: [], more: 0 });
});

test("a folder of that name comes before what lies in one", () => {
  const all = ["/w/exam/run/.work", "/w/exam", "/w/shop"].map((path) => ({ path }));
  const paths = (text: string) => Object.values(foldersFor(all, text)).map((l) => l.map((f) => f.path));
  expect(paths("exam")).toEqual([["/w/exam"], ["/w/exam/run/.work"]]);
  expect(paths("w exam")).toEqual([["/w/exam/run/.work", "/w/exam"], []]);
  expect(paths("/w")).toEqual([["/w/exam/run/.work", "/w/exam", "/w/shop"], []]);
  expect(paths("")).toEqual([["/w/exam/run/.work", "/w/exam", "/w/shop"], []]);
});
