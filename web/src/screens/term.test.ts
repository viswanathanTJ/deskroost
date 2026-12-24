import { expect, it } from "vitest";
import { fitText, keyBytes, type Mod } from "./term";

const mods = (...m: Mod[]) => new Set(m);

it("keys of the key row send what a keyboard sends", () => {
  expect(keyBytes("c", mods("ctrl"), false)).toBe("\x03");
  expect(keyBytes(" ", mods("ctrl"), false)).toBe("\0");
  expect(keyBytes("h", mods("alt"), false)).toBe("\x1bh");
  expect(keyBytes("Tab", mods("shift"), false)).toBe("\x1b[Z");
  expect(keyBytes("ArrowUp", mods(), false)).toBe("\x1b[A");
  expect(keyBytes("ArrowUp", mods(), true)).toBe("\x1bOA");
  expect(keyBytes("ArrowLeft", mods("ctrl", "shift"), true)).toBe("\x1b[1;6D");
  expect(keyBytes("PageDown", mods(), false)).toBe("\x1b[6~");
  expect(keyBytes("Escape", mods(), false)).toBe("\x1b");
});

it("text is as large as every split allows, within the limits", () => {
  const size = (px: number) => ({ w: px / 2, h: px });
  const box = { w: 800, h: 400, cols: 100, rows: 20 };
  expect(fitText([box], 20, 6, size)).toBe(16);
  expect(fitText([box], 14, 6, size)).toBe(14);
  expect(fitText([box, { ...box, rows: 40 }], 20, 6, size)).toBe(10);
  expect(fitText([{ ...box, cols: 1000 }], 20, 6, size)).toBe(6);
});
