import { expect, test } from "vitest";
import { linesOf } from "./git";

test("a diff becomes numbered lines", () => {
  const text = [
    "diff --git a/x b/x",
    "--- a/x",
    "+++ b/x",
    "@@ -1,3 +1,3 @@ fn main()",
    " one",
    "--- a comment",
    "+two",
    " three",
    "@@ -9 +9,2 @@",
    " nine",
    "+",
    "\\ No newline at end of file",
    "",
  ].join("\n");
  expect(linesOf(text)).toEqual([
    { kind: "part", old: null, now: null, text: "fn main()" },
    { kind: "same", old: 1, now: 1, text: "one" },
    { kind: "del", old: 2, now: null, text: "-- a comment" },
    { kind: "add", old: null, now: 2, text: "two" },
    { kind: "same", old: 3, now: 3, text: "three" },
    { kind: "part", old: null, now: null, text: "" },
    { kind: "same", old: 9, now: 9, text: "nine" },
    { kind: "add", old: null, now: 10, text: "" },
  ]);
  expect(linesOf("")).toEqual([]);
});
