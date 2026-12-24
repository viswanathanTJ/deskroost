import { expect, test } from "vitest";
import { doesOf, keysOf, type Place, rowsFor, shownKeys } from "./command-keys";

const key = (k: string, more = {}) => ({ key: k, code: "", ctrlKey: false, altKey: false, metaKey: false, shiftKey: false, ...more });
const PLACES: Place[] = ["terminal", "chat", "other"];

test("a key does one thing in a place", () => {
  for (const place of PLACES) {
    const keys = rowsFor(place).flatMap((r) => r.keys);
    expect(keys.filter((k, i) => keys.indexOf(k) !== i)).toEqual([]);
    expect(rowsFor(place).every((r) => shownKeys(r))).toBe(true);
  }
});

test("letters stay free for the labels on everything else", () => {
  for (const place of PLACES) {
    const { of, taken } = keysOf(place);
    expect([..."FJKGHLDSAEIOWRUVNMCTPBXYZQ"].filter((c) => !taken.has(c)).length).toBeGreaterThanOrEqual(6);
    expect(of.get("commands")).toBe(":");
  }
  expect([keysOf("chat").of.get("files"), keysOf("chat").of.get("mode")]).toEqual(["f", "P"]);
});

test("keys after the prefix", () => {
  expect(doesOf(key("n"), "chat")).toEqual({ does: "next" });
  expect(doesOf(key("X", { shiftKey: true }), "terminal")).toEqual({ does: "close" });
  expect(doesOf(key("x"), "terminal")).toEqual({ does: "close_split" });
  expect(doesOf(key("Tab"), "other")).toEqual({ does: "last" });
  expect(doesOf(key(" "), "chat")).toEqual({ does: "labels" });
  expect(doesOf(key("?", { shiftKey: true }), "other")).toEqual({ does: "help" });
  expect(doesOf(key("0"), "terminal")).toEqual({ does: "tabs" });
  expect(doesOf(key("4"), "terminal")).toEqual({ does: "number", n: 4 });
  expect(doesOf(key("ArrowLeft"), "terminal")).toEqual({ does: "side", way: "left" });
  expect(doesOf(key("ArrowDown"), "chat")).toEqual({ does: "side", way: "down" });
  // Only where there are splits.
  for (const k of ["z", "x", "s"]) expect(doesOf(key(k), "other")).toBeNull();
  expect([doesOf(key("x"), "chat"), doesOf(key("z"), "chat")]).toEqual([{ does: "close_doc" }, { does: "grow" }]);
  for (const k of ["y", "constructor", "Enter"]) expect(doesOf(key(k), "terminal")).toBeNull();
});

test("Caps Lock changes nothing", () => {
  expect(doesOf(key("X"), "terminal")).toEqual({ does: "close_split" });
  expect(doesOf(key("P"), "chat")).toEqual({ does: "previous" });
  expect(doesOf(key("x", { shiftKey: true }), "terminal")).toEqual({ does: "close" });
});

test("what is held down, and other alphabets", () => {
  // Ctrl+L goes to the address bar.
  for (const held of ["ctrlKey", "altKey", "metaKey"]) expect(doesOf(key("l", { [held]: true }), "terminal")).toBeNull();
  expect(doesOf(key("т", { code: "KeyN" }), "terminal")).toEqual({ does: "next" });
  expect(doesOf(key("Ч", { code: "KeyX", shiftKey: true }), "terminal")).toEqual({ does: "close" });
  // Dvorak and others write Latin letters elsewhere, and what they write counts.
  expect(doesOf(key("n", { code: "KeyL" }), "terminal")).toEqual({ does: "next" });
});
