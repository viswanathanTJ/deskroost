import { expect, test } from "vitest";
import { sticks } from "./stick";

const at = (top: number, height = 1000) => ({ top, height, view: 400 });
test("a small move up lets go of the newest line", () => {
  expect(sticks({ stuck: true, top: 600 }, at(595))).toBe(false);
  expect(sticks({ stuck: false, top: 595 }, at(570))).toBe(false);
});
test("it holds while nobody scrolls, and takes hold again near the end", () => {
  // New lines came, and then the text got shorter.
  expect(sticks({ stuck: true, top: 600 }, at(600, 1100))).toBe(true);
  expect(sticks({ stuck: true, top: 600 }, at(580, 980))).toBe(true);
  expect(sticks({ stuck: false, top: 500 }, at(560))).toBe(true);
  expect(sticks({ stuck: false, top: 300 }, at(400))).toBe(false);
});
