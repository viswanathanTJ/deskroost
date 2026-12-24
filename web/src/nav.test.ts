import { expect, test } from "vitest";
import { type Box, nearest } from "./nav";

const box = (left: number, top: number, width = 100, height = 20): Box => ({ left, top, right: left + width, bottom: top + height });

test("up and down a list, with nothing beyond its ends", () => {
  const rows = [box(0, 0), box(0, 20), box(0, 40)];
  expect(nearest(box(0, 20), [box(0, 0), box(0, 40)], "down")).toBe(1);
  expect(nearest(box(0, 20), [box(0, 0), box(0, 40)], "up")).toBe(0);
  expect(nearest(box(0, 40), rows.slice(0, 2), "down")).toBe(-1);
});
test("down prefers what is below over what is closer but aside", () => {
  expect(nearest(box(0, 0), [box(300, 25), box(0, 80)], "down")).toBe(1);
});
test("sideways stays in the row", () => {
  expect(nearest(box(0, 100), [box(120, 0), box(500, 100)], "right")).toBe(1);
  expect(nearest(box(0, 100), [box(120, 300)], "right")).toBe(0);
});
test("rows that overlap a little still follow each other", () => {
  expect(nearest(box(0, 0, 100, 24), [box(0, 20, 100, 24)], "down")).toBe(0);
});
test("the control at the end of the next row comes before one far below", () => {
  expect(nearest(box(0, 0), [box(800, 60), box(0, 900)], "down")).toBe(0);
});
