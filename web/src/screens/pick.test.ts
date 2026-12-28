import { expect, test } from "vitest";
import { lineAt, textAt, wordAt } from "./pick";

const COLS = 20;
const screen = (...rows: [string, boolean?][]) =>
  ({
    length: rows.length,
    getLine: (y: number) => {
      const row = rows[y];
      if (!row) return undefined;
      const cells = Array.from(row[0]).flatMap((c) => (c > "\u2fff" ? [[c, 2], ["", 0]] : [[c, 1]])) as [string, number][];
      return { isWrapped: !!row[1], getCell: (x: number) => ({ getChars: () => cells[x]?.[0] ?? "", getWidth: () => cells[x]?.[1] ?? 1 }) };
    },
  }) as unknown as Parameters<typeof wordAt>[0];
const at = (row: number, col: number) => row * COLS + col;

test("a held finger takes a whole path or address, without what belongs to the sentence", () => {
  const s = screen(["see (src/a-b.rs:12)."], ["│ run “npm i”. │"], ["go to https://a.b/c?", false], ["d=1&e=2 now.", true]);
  expect(wordAt(s, COLS, at(0, 8))).toEqual({ from: at(0, 5), to: at(0, 18) });
  expect(wordAt(s, COLS, at(1, 3))).toEqual({ from: at(1, 2), to: at(1, 5) });
  // Over the end of a row that was broken.
  expect(wordAt(s, COLS, at(2, 10))).toEqual({ from: at(2, 6), to: at(3, 7) });
  expect(wordAt(s, COLS, at(3, 9))).toEqual({ from: at(3, 8), to: at(3, 11) });
  expect(wordAt(s, COLS, at(0, 3))).toBeNull();
});

test("both halves of a wide letter are the same word", () => {
  const s = screen(["a 日本 b"]);
  for (const col of [2, 3, 4, 5]) expect(wordAt(s, COLS, at(0, col))).toEqual({ from: 2, to: 6 });
});

test("a line is taken without its frame and over all its rows", () => {
  const s = screen(["│  first line   │"], ["01234567890123456789"], ["56  ", true], [""]);
  expect(textAt(s, COLS, at(0, 1))).toEqual({ from: 3, to: 13 });
  expect(lineAt(s, COLS, at(2, 0))).toEqual({ from: at(1, 0), to: at(3, 0) });
  expect(textAt(s, COLS, at(1, 5))).toEqual({ from: at(1, 0), to: at(2, 2) });
  expect(textAt(s, COLS, at(3, 4))).toBeNull();
});
