import { expect, test } from "vitest";
import { labels } from "./hints";

const none = new Set<string>();
const clear = (all: string[]) => all.every((a) => all.every((b) => a === b || !b.startsWith(a)));

test("one letter for everything that fits", () => {
  const all = labels([3, 20, 3], none).flat();
  expect(all).toHaveLength(26);
  expect(all.every((l) => l.length === 1)).toBe(true);
  expect(new Set(all).size).toBe(26);
});
test("only the largest area gets two letters, with one first letter", () => {
  const [small = [], large = [], other = []] = labels([5, 40, 6], new Set(["T", "C", "1"]));
  expect([...small, ...other].every((l) => l.length === 1)).toBe(true);
  const two = large.filter((l) => l.length === 2);
  expect(new Set(two.map((l) => l[0])).size).toBeLessThanOrEqual(2);
  // No letter is wasted.
  expect(large.filter((l) => l.length === 1).length).toBe(24 - 11 - 2);
  const all = [...small, ...large, ...other];
  expect(all).toHaveLength(51);
  expect(new Set(all).size).toBe(51);
  expect(clear([...all, "T", "C", "1"])).toBe(true);
});
test("very many at once still never collide", () => {
  const all = labels([90, 80, 70, 12, 9], new Set(["T"])).flat();
  expect(all).toHaveLength(261);
  expect(clear([...all, "T"])).toBe(true);
});
test("with few free letters every area still gets its labels", () => {
  const taken = new Set("ABCDEFGIMNOPQRSTUVXZ");
  const all = labels([10, 1, 2, 8, 9, 3, 7, 4], taken);
  expect(all.map((l) => l.length)).toEqual([10, 1, 2, 8, 9, 3, 7, 4]);
  expect(clear([...all.flat(), ...taken])).toBe(true);
  expect(new Set(all.flat()).size).toBe(44);
});
