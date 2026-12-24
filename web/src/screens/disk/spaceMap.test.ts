import { expect, test } from "vitest";
import type { Entry, Folder } from "../../space";
import { inside, join, squarify, tiles, trail } from "./spaceMap";

const entry = (name: string, bytes: number): Entry => ({ name, kind: "folder", bytes, files: 1, inside: [] });
const folder = (entries: Entry[], more: Partial<Folder> = {}): Folder => ({
  path: "/data",
  scan: { root: "/data", at: 0, took_ms: 0, bytes: 0, files: 0, folders: 0, denied: 0 },
  bytes: entries.reduce((sum, e) => sum + e.bytes, 0),
  files: 0,
  folders: 0,
  entries,
  other_folders: { count: 0, bytes: 0 },
  other_files: { count: 0, bytes: 0 },
  denied: [],
  ...more,
});

test("boxes fill the whole area in proportion and do not overlap", () => {
  const sizes = [600, 300, 200, 100, 50, 20, 5];
  const boxes = squarify(sizes, (s) => s, 640, 300);
  expect(boxes).toHaveLength(sizes.length);
  const scale = (640 * 300) / 1275;
  for (const b of boxes) {
    expect(b.w * b.h).toBeCloseTo(b.item * scale, 3);
    expect(b.x).toBeGreaterThanOrEqual(0);
    expect(b.x + b.w).toBeLessThanOrEqual(640.001);
    expect(b.y + b.h).toBeLessThanOrEqual(300.001);
  }
  for (const [i, a] of boxes.entries())
    for (const b of boxes.slice(i + 1)) {
      const apart = a.x + a.w <= b.x + 0.001 || b.x + b.w <= a.x + 0.001 || a.y + a.h <= b.y + 0.001 || b.y + b.h <= a.y + 0.001;
      expect(apart).toBe(true);
    }
});

test("no boxes without items or room", () => {
  expect(squarify([], (s: number) => s, 100, 100)).toEqual([]);
  expect(squarify([1], (s) => s, 0, 100)).toEqual([]);
});

test("small things and what the scan left out become one box", () => {
  const many = Array.from({ length: 30 }, (_, i) => entry(`small-${i}`, 10));
  const all = tiles(folder([entry("large", 9_000), ...many, entry("empty", 0)], { bytes: 9_800, other_files: { count: 5, bytes: 500 } }));
  expect(all.map((t) => t.text)).toEqual(["large", "35 smaller items"]);
  expect(all[1]?.bytes).toBe(800);
});

test("paths", () => {
  expect(trail("/", "/home/me").map((t) => t.path)).toEqual(["/", "/home", "/home/me"]);
  expect(trail("/home/me", "/home/me/src/app").map((t) => t.path)).toEqual(["/home/me", "/home/me/src", "/home/me/src/app"]);
  expect(trail("/home/me", "/home/me")).toHaveLength(1);
  expect([inside("/home/me", "/home/me2"), inside("/", "/x"), inside("/home/me", "/home/me/x")]).toEqual([false, true, true]);
  expect([join("/", "etc"), join("/etc", "x")]).toEqual(["/etc", "/etc/x"]);
});
