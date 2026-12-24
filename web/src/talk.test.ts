import { expect, test } from "vitest";
import { answers, arrived, diffOf, type Item, matching, plain, rowsOf, workText } from "./talk";

const items: Item[] = [
  { id: "1", at: 1, kind: "user", text: "go", pictures: 0 },
  { id: "2", at: 2, kind: "tool", call: "a", name: "Bash", input: { command: "ls" } },
  { id: "3", at: 3, kind: "tool", call: "b", name: "Read", input: { file_path: "/x/y/z.rs" } },
  { id: "4", at: 4, kind: "result", call: "b", text: "B", error: false },
  { id: "5", at: 5, kind: "text", text: "done" },
];

test("steps stand together with their results, and unchanged rows stay the same", () => {
  const rows = rowsOf(items);
  expect(rows.map((r) => r.kind)).toEqual(["user", "work", "text"]);
  const work = rows[1];
  if (work?.kind !== "work") throw new Error();
  expect(work.steps.map((s) => s.result?.text)).toEqual([undefined, "B"]);
  expect(workText(work.steps)).toBe("Ran 1 command, read 1 file");
  const next = rowsOf([...items, { id: "6", at: 6, kind: "result", call: "a", text: "A", error: true }, ...items.slice(0, 1)], rows);
  expect(next[0]).toBe(rows[0]);
  expect(next[1]).not.toBe(work);
  expect(next[2]).toBe(rows[2]);
  expect(next).toHaveLength(3);
});

test("sent messages are found, joined ones too", () => {
  expect(arrived(["a b", "c"], "c")).toEqual([1]);
  expect(arrived(["up?", "how to", "other"], "how to\nup?").sort()).toEqual([0, 1]);
  expect(arrived(["one", "two"], "twoone").sort()).toEqual([0, 1]);
  expect(arrived(["yes"], "yes, but not now")).toEqual([]);
  expect(arrived(["look"], "[Image #3] look")).toEqual([0]);
});

test("a change shows only the lines that differ", () => {
  expect(diffOf("a\nb\nc", "a\nx\nc").map((l) => l.sign + l.text)).toEqual([" a", "-b", "+x", " c"]);
  expect(diffOf("", "a").map((l) => l.sign)).toEqual(["+"]);
});

test("lines without colours", () => {
  expect(plain("a\x1b[1;31mb\x1b[0m\x1b]8;;http://x\x1b\\f  ")).toBe("abf");
});

test("answers of a question", () => {
  const ask = [" 1. a step of the plan", " 2. another", "Run it?", "\x1b[34m ❯ 1. Yes\x1b[0m", "   2. No, and tell Claude why  ", " Esc to cancel"];
  expect(answers(ask)).toEqual([
    { key: 1, text: "Yes" },
    { key: 2, text: "No, and tell Claude why" },
  ]);
  expect(answers(["Pick a model"])).toEqual([]);
});

test("commands by the start of their name first", () => {
  const all = ["compact", "pr-review", "review", "x:revise"].map((name) => ({ name, about: "", from: "user" as const }));
  expect(matching(all, "rev").map((c) => c.name)).toEqual(["review", "pr-review", "x:revise"]);
});
