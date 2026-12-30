import { expect, test } from "vitest";
import { type LastView, newest, usable } from "./last-view";
import type { Item } from "./talk";

const view = { at: 1_000, by: "a.js", pcs: [{ id: "1" }], data: {}, talk: null } as unknown as LastView;

test("only a recent view of the same page version is used", () => {
  expect(usable(view, "a.js", 2_000)).toBe(view);
  expect(usable(view, "b.js", 2_000)).toBe(null);
  expect(usable(view, "a.js", 1_000 + 13 * 3_600_000)).toBe(null);
  // The clock was put back.
  expect(usable(view, "a.js", 500)).toBe(null);
  expect(usable({ ...view, pcs: [] }, "a.js", 2_000)).toBe(null);
  expect(usable(null, "a.js", 2_000)).toBe(null);
});

test("the end of a long chat is kept", () => {
  const items = Array.from({ length: 50 }, (_, i): Item => ({ id: String(i), at: 0, kind: "text", text: "x".repeat(100) }));
  const kept = newest(items, 1_000);
  expect(kept.length).toBeGreaterThan(3);
  expect(kept.length).toBeLessThan(10);
  expect(kept.at(-1)?.id).toBe("49");
  expect(newest(items)).toHaveLength(50);
  // One huge result at the end: rather nothing than a page that opens slowly.
  expect(newest([...items, { id: "50", at: 0, kind: "text", text: "x".repeat(2_000) }], 1_000)).toEqual([]);
});
