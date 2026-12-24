import { expect, test } from "vitest";
import { runningIn } from "./claude-view";
import type { Screen } from "./talk";

const screen = (foot: string[], tasks: string[] = []): Screen => ({ mark: 1, work: [], ask: [], foot, tasks: tasks.map((id) => ({ id, name: id, since: 0 })) });
const count = (s: Screen) => {
  const r = runningIn(s);
  return [r.count, r.unnamed];
};
const AGENTS = ["  ● main", "  ○ general-purpose  T1  3s · ↑ 1k tokens", "  ○ general-purpose  T2  3s · ↑ 1k tokens"];

test("agents are not counted a second time as background tasks", () => {
  expect(count(screen(["  ⏵⏵ auto mode on · 3 background tasks · ↓ to manage", ...AGENTS], ["a"]))).toEqual([3, 0]);
  expect(count(screen(["  ⏵⏵ auto mode on · 4 background tasks · ↓ to manage", ...AGENTS], ["a"]))).toEqual([4, 1]);
});
test("commands without a known name are counted", () => {
  expect(count(screen(["  ⏵⏵ auto mode on · 2 shells · ↓ to manage"]))).toEqual([2, 2]);
  expect(count(screen(["  ⏵⏵ auto mode on"], ["a"]))).toEqual([1, 0]);
  expect(runningIn(null).count).toBe(0);
});
