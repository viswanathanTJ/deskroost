import { expect, test, vi } from "vitest";

vi.mock("./state", () => ({ getState: () => ({ docs: {} }), setState: () => {} }));
vi.mock("./ui", () => ({ toast: () => {} }));
const { closed, NONE, opened, stepped } = await import("./docs");

test("open, step and close files", () => {
  const abc = ["a", "b", "c"].reduce((d, p) => opened(d, p), NONE);
  const shown = (d: typeof NONE) => d.paths[d.at];
  expect(shown(abc)).toBe("c");
  expect(shown(stepped(abc, 1))).toBe("a");
  // Again only goes there.
  const a = opened({ ...abc, hidden: true }, "a", "changes");
  expect([a.paths.length, shown(a), a.hidden, a.as.a]).toEqual([3, "a", false, "changes"]);
  expect(shown(closed(a, "a"))).toBe("b");
  expect(shown(closed(abc, "a"))).toBe("c");
  expect(shown(closed(abc, "c"))).toBe("b");
  const one = opened(NONE, "x");
  expect(closed({ ...one, large: true }, "x")).toMatchObject({ paths: [], at: 0, large: false });
  expect(stepped(NONE, 1)).toBe(NONE);
});
