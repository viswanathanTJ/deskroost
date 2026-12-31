import { expect, it } from "vitest";
import { forecast, nice, paths, runs } from "./chart";

it("time without samples is a hole, not a line", () => {
  const at = (...t: number[]) => t.map((at) => ({ at, v: 1 }));
  expect(runs(at(0, 2_000, 4_000, 60_000, 62_000)).map((r) => r.length)).toEqual([3, 2]);
  // No page was open for a while.
  expect(runs(at(0, 2_000, 4_000, 14_000, 24_000, 26_000, 28_000, 30_000)).length).toBe(1);
  expect(runs([{ at: 0, v: 1 }, { at: 2, v: null }, { at: 4, v: 3 }]).map((r) => r.length)).toEqual([1, 1]);
  expect(runs([])).toEqual([]);
  expect(paths(at(0, 10), 0, 10, 2).line).toBe("M0.00 50.00L100.00 50.00");
});

it("scales end on round numbers", () => {
  expect([0, 0.3, 7, 20, 130].map(nice)).toEqual([1, 0.5, 10, 20, 200]);
});

it("a limit runs out before its reset only when the pace is too high", () => {
  const h = 3_600_000;
  const fast = forecast(60, 3 * h, 5, 0);
  expect(fast.rate).toBe(30);
  expect(fast.end).toBe(150);
  expect(fast.out).toBeCloseTo(40 / 30);
  const slow = forecast(20, 1 * h, 5, 0);
  expect([slow.end, slow.out, slow.sustainable, slow.early]).toEqual([25, null, 80, false]);
  expect(forecast(1, 4.9 * h, 5, 0).early).toBe(true);
});
