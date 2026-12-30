import { expect, test } from "vitest";
import { answers, arrived, commandAt, diffOf, type Item, matching, plain, rowsOf, waiting, withCommand, withSlash, workText } from "./talk";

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
  const long = "adb port 44173. take the latest\nscreenshots, those pages are too tight";
  expect(arrived(["yes", long], `\n\n<pasted_content id="11b5">\n${long}\n</pasted_content id="11b5">\n`)).toEqual([1]);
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

test("a command anywhere in the message", () => {
  expect(commandAt("/rev", 4)).toEqual({ from: 0, typed: "rev" });
  expect(commandAt("fix it, then /rev and go", 17)).toEqual({ from: 13, typed: "rev" });
  expect(commandAt("line\n/", 6)).toEqual({ from: 5, typed: "" });
  for (const t of ["and/or", "see /etc/fstab", "/review now", "1 / 2", ""]) expect(commandAt(t, t.length)).toBeNull();
});
test("what was written stays around a command", () => {
  expect(withCommand("then /rev and go", 9, "review")).toEqual({ text: "then /review and go", at: 13 });
  expect(withCommand("fix /this", 5, "review")).toEqual({ text: "fix /review this", at: 12 });
  expect(withCommand("a /review b", 6, "review")).toEqual({ text: "a /review b", at: 10 });
  expect(withCommand("/rev", 4, "review")).toEqual({ text: "/review ", at: 8 });
  expect(withSlash("", 0)).toEqual({ text: "/", at: 1 });
  expect(withSlash("my words", 8)).toEqual({ text: "my words /", at: 10 });
  expect(withSlash("my words", 3)).toEqual({ text: "my / words", at: 4 });
  expect(withSlash("my /re", 6)).toEqual({ text: "my /re", at: 6 });
});

test("what waits is what the PC tells and what is on its way there", () => {
  const sent = [{ text: "look at this" }, { text: "and this" }];
  expect(waiting(sent, ["from the phone", "[Image #1] look at this"])).toEqual([
    { text: "from the phone", waits: "from the phone", mine: null },
    { text: "look at this", waits: "[Image #1] look at this", mine: sent[0] },
    { text: "and this", waits: null, mine: sent[1] },
  ]);
  // The same words twice are two messages.
  expect(waiting([{ text: "go on" }], ["go on", "go on"]).map((w) => !!w.mine)).toEqual([true, false]);
  // An older PC.
  expect(waiting(sent)).toHaveLength(2);
});
