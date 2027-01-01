import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ASKS_FOR, twice } from "./twice";

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

it("does it only the second time, and then asks anew", () => {
  const show = vi.fn();
  const run = vi.fn();
  const t = twice(show);
  t.press("tap", run);
  expect([show.mock.lastCall, run.mock.calls.length]).toEqual([["tap"], 0]);
  t.press("tap", run);
  expect([show.mock.lastCall, run.mock.calls.length]).toEqual([[null], 1]);
  t.press("key", run);
  expect([show.mock.lastCall, run.mock.calls.length]).toEqual([["key"], 1]);
});
it("forgets the first press after a while, or when there is nothing to do any more", () => {
  const show = vi.fn();
  const run = vi.fn();
  const t = twice(show);
  t.press("tap", run);
  vi.advanceTimersByTime(ASKS_FOR);
  expect(show.mock.lastCall).toEqual([null]);
  t.press("tap", run);
  t.end();
  t.press("tap", run);
  expect(run).not.toHaveBeenCalled();
});
it("can go on with each further press until there is a pause", () => {
  const run = vi.fn();
  const t = twice(() => {}, true);
  for (let i = 0; i < 4; i++) {
    t.press("tap", run);
    vi.advanceTimersByTime(ASKS_FOR - 1);
  }
  expect(run).toHaveBeenCalledTimes(3);
  vi.advanceTimersByTime(1);
  t.press("tap", run);
  expect(run).toHaveBeenCalledTimes(3);
});
