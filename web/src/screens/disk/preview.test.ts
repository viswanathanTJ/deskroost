import { expect, test } from "vitest";
import { zoomed } from "./preview";

test("a picture never gets smaller than its space, nor endlessly large", () => {
  expect(zoomed(400, 1.25, 400, 1000)).toBe(500);
  expect(zoomed(500, 0.8, 400, 1000)).toBeNull();
  expect(zoomed(420, 0.5, 400, 1000)).toBeNull();
  expect(zoomed(7900, 2, 400, 1000)).toBe(4000);
  // A tiny one may grow far beyond its real size.
  expect(zoomed(16, 100, 16, 16)).toBe(512);
});

test("a double click shows the real size, or more when that is hardly larger", () => {
  expect(zoomed(400, "real", 400, 1000)).toBe(1000);
  expect(zoomed(400, "real", 400, 420)).toBe(1000);
  expect(zoomed(16, "real", 16, 16)).toBe(40);
  expect(zoomed(1000, "fit", 400, 1000)).toBeNull();
});
