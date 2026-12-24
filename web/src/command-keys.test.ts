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

const SCREEN_KEYS = [..."TCRDMUAP"];
test("the letters of the screens are the same everywhere, and others stay free", () => {
  for (const place of PLACES) {
    const { of, taken } = keysOf(place);
    expect(SCREEN_KEYS.filter((k) => taken.has(k))).toEqual([]);
    expect([of.get("swap"), of.get("choose"), of.get("commands")]).toEqual(["w", "n", ":"]);
    expect([..."FJKGHLDSAEIOWRUVNMCTPBXYZQ"].filter((c) => !taken.has(c) && !SCREEN_KEYS.includes(c)).length).toBeGreaterThanOrEqual(4);
  }
});

test("keys after the prefix", () => {
  const shift = { shiftKey: true };
  expect(doesOf(key("N", shift), "chat")).toEqual({ does: "next" });
  expect(doesOf(key("n"), "chat")).toEqual({ does: "choose" });
  expect(doesOf(key("Q", shift), "terminal")).toEqual({ does: "close" });
  expect(doesOf(key("X", shift), "terminal")).toEqual({ does: "close_split" });
  expect(doesOf(key("Tab"), "other")).toEqual({ does: "last" });
  expect(doesOf(key(" "), "chat")).toEqual({ does: "labels" });
  expect(doesOf(key("?", shift), "other")).toEqual({ does: "help" });
  expect(doesOf(key("0"), "terminal")).toEqual({ does: "tabs" });
  expect(doesOf(key("4"), "terminal")).toEqual({ does: "number", n: 4 });
  expect(doesOf(key("ArrowLeft"), "terminal")).toEqual({ does: "side", way: "left" });
  expect([doesOf(key("x"), "chat"), doesOf(key("z"), "chat")]).toEqual([{ does: "close_doc" }, { does: "grow" }]);
  // Those are labels there.
  for (const k of ["t", "x", "s", "constructor", "Enter"]) expect(doesOf(key(k), "terminal")).toBeNull();
});

test("Caps Lock changes nothing", () => {
  expect(doesOf(key("F"), "chat")).toEqual({ does: "files" });
  expect(doesOf(key("x", { shiftKey: true }), "terminal")).toEqual({ does: "close_split" });
});

test("what is held down, and other alphabets", () => {
  // Ctrl+L goes to the address bar.
  for (const held of ["ctrlKey", "altKey", "metaKey"]) expect(doesOf(key("l", { [held]: true }), "chat")).toBeNull();
  expect(doesOf(key("т", { code: "KeyN" }), "terminal")).toEqual({ does: "choose" });
  expect(doesOf(key("Ч", { code: "KeyX", shiftKey: true }), "terminal")).toEqual({ does: "close_split" });
  // Dvorak and others write Latin letters elsewhere, and what they write counts.
  expect(doesOf(key("n", { code: "KeyL" }), "terminal")).toEqual({ does: "choose" });
});
