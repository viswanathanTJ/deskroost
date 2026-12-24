import { expect, test } from "vitest";
import { find } from "./find";

const screen = (cols: number, rows: [string, boolean?][]) => ({
  length: rows.length,
  getLine: (y: number) => {
    const row = rows[y];
    if (!row) return undefined;
    const cells = Array.from(row[0]).flatMap((c) => (c > "\u2fff" ? [[c, 2], ["", 0]] : [[c, 1]])) as [string, number][];
    while (cells.length < cols) cells.push(["", 1]);
    return { isWrapped: !!row[1], length: cols, getCell: (x: number) => ({ getChars: () => cells[x]?.[0] ?? "", getWidth: () => cells[x]?.[1] ?? 1 }) };
  },
});

test("finds text in any case, over wrapped rows and after wide letters", () => {
  const s = screen(10, [["Error: abc"], ["see erro"], ["日本 error"], ["12345678er"], ["ror done", true]]);
  expect(find(s, "error", 10)).toEqual([
    { row: 0, col: 0, length: 5 },
    { row: 2, col: 5, length: 5 },
    { row: 3, col: 8, length: 5 },
  ]);
  expect(find(s, "本", 10)).toEqual([{ row: 2, col: 2, length: 2 }]);
  expect(find(s, "", 10)).toEqual([]);
  // Not over the end of a line that was not wrapped.
  expect(find(s, "abcsee", 10)).toEqual([]);
});
