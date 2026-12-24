import { expect, test } from "vitest";
import { chordName, chordOf, unfit } from "./chords";

const key = (code: string, more = {}) => ({ code, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...more });

test("chords and their names", () => {
  expect(chordOf(key("Semicolon", { ctrlKey: true }))).toBe("Ctrl+Semicolon");
  expect(chordName("Ctrl+Semicolon")).toBe("Ctrl+;");
  expect(chordName("Ctrl+Alt+KeyA")).toBe("Ctrl+Alt+A");
  expect(chordName("Home")).toBe("Home");
});

test("keys that write text cannot be taken", () => {
  for (const k of [key("Home"), key("F2"), key("KeyA", { ctrlKey: true })]) expect(unfit(k)).toBeNull();
  for (const k of [key("KeyA"), key("KeyA", { shiftKey: true }), key("Enter", { ctrlKey: true }), key("KeyA", { metaKey: true })]) expect(unfit(k)).toBeTruthy();
});
