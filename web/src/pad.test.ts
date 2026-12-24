import { expect, test } from "vitest";
import { follow, gain, hold, inView } from "./pad";

test("a zoomed picture can be moved to both of its edges and no further", () => {
  expect([hold(-900, 1000, 400), hold(900, 1000, 400), hold(50, 1000, 400)]).toEqual([-300, 300, 50]);
  expect(hold(50, 300, 400)).toBe(0);
});

test("the view goes with the pointer", () => {
  expect(follow(0, 0.5, 1000, 400)).toBe(0);
  // The corners of the PC's screen can be seen.
  expect([follow(0, 1, 1000, 400), follow(0, 0, 1000, 400)]).toEqual([-300, 300]);
  expect(follow(0, 0.7, 1000, 400)).toBeCloseTo(-56);
  expect(follow(0, 1, 300, 400)).toBe(0);
});

test("a pointer that was left behind comes back into view", () => {
  expect(inView(0, 0, 1000, 400)).toBeCloseTo(0.3);
  expect([inView(0.5, 0, 1000, 400), inView(0, 0, 300, 400)]).toEqual([0.5, 0]);
});

test("a slow finger is exact, a fast one goes far", () => {
  expect(gain(0)).toBeLessThan(0.5);
  expect(gain(1)).toBeGreaterThan(1.5);
  expect(gain(99)).toBe(3);
});
