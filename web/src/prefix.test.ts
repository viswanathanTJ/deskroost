import { expect, test } from "vitest";
import { actOf, beside } from "./prefix";

const key = (k: string, more = {}) => ({ key: k, code: "", ctrlKey: false, altKey: false, metaKey: false, ...more });

test("keys after the prefix", () => {
  expect(actOf(key("c"))).toEqual({ do: "tab" });
  expect(actOf(key("z", { ctrlKey: true }))).toEqual({ do: "zoom" });
  expect(actOf(key("a"))).toEqual({ do: "send" });
  expect(actOf(key("X"))).toEqual({ do: "close_tab" });
  expect(actOf(key("0"))).toEqual({ do: "list" });
  expect(actOf(key("4"))).toEqual({ do: "number", n: 4 });
  for (const k of ["y", "constructor"]) expect(actOf(key(k))).toBeNull();
});

test("the split beside another", () => {
  // One on the left, two on the right.
  const [a, b, c] = [
    { id: "a", left: 0, top: 0, cols: 50, rows: 40 },
    { id: "b", left: 51, top: 0, cols: 49, rows: 12 },
    { id: "c", left: 51, top: 13, cols: 49, rows: 27 },
  ] as const;
  const all = [a, b, c];
  const go = (from: (typeof all)[number], way: "left" | "right" | "up" | "down") => beside(from, all, way)?.id ?? null;
  expect([go(a, "right"), go(b, "left"), go(b, "down"), go(c, "up"), go(c, "left")]).toEqual(["c", "a", "c", "b", "a"]);
  expect([go(a, "left"), go(b, "up")]).toEqual([null, null]);
});
