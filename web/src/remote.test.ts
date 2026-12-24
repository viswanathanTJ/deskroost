import { expect, test } from "vitest";
import { code, KEYS, Parts, typed } from "./remote";

const part = (kind: number, body: number[]) => [0, 0, 0, body.length, kind, ...body];

test("parts are found wherever the data was cut", () => {
  const all = [...part(1, [9, 8, 7]), ...part(0, []), ...part(0, [5])];
  for (let cut = 0; cut <= all.length; cut++) {
    const p = new Parts();
    const got = [...p.push(new Uint8Array(all.slice(0, cut))), ...p.push(new Uint8Array(all.slice(cut)))];
    expect(got.map((x) => [x.kind, ...x.body])).toEqual([[1, 9, 8, 7], [0], [0, 5]]);
  }
});

test("a text field followed by a program", () => {
  expect(typed("  he", "  hel")).toEqual({ erase: 0, text: "l" });
  // A phone keyboard corrects a word.
  expect(typed("  teh", "  the ")).toEqual({ erase: 2, text: "he " });
  expect(typed("  ", " ")).toEqual({ erase: 1, text: "" });
});

test("key codes are those of Linux", () => {
  const known: [string, number][] = [["KeyA", 30], ["Enter", 28], ["ControlLeft", 29], ["Space", 57], ["F10", 68], ["Numpad0", 82], ["F12", 88], ["Delete", 111], ["ArrowDown", 108], ["AltRight", 100], ["Slash", 53]];
  for (const [name, n] of known) expect([name, code(name)]).toEqual([name, n]);
  expect(new Set(KEYS.values()).size).toBe(KEYS.size);
});
