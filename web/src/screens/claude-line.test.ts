import { expect, test } from "vitest";
import { inEmptyLine } from "./claude-line";

const COLS = 40;
const line = "─".repeat(COLS);
/** `~` begins dim text. The cursor stands behind the mark, or at `x`. */
function shown(rows: string[], x = 2) {
  const cells = rows.map((r) => {
    let dim = false;
    const row: [string, boolean][] = [];
    for (const c of r) c === "~" ? (dim = true) : row.push([c, dim]);
    return row;
  });
  const getLine = (y: number) => {
    const row = cells[y];
    return row && { translateToString: () => row.map(([c]) => c).join("").trimEnd(), getCell: (at: number) => ({ getChars: () => row[at]?.[0] ?? "", isDim: () => +!!row[at]?.[1], isInverse: () => 0 }) };
  };
  const cursorY = rows.findLastIndex((r) => /^[❯>]/.test(r));
  return inEmptyLine({ cols: COLS, buffer: { active: { baseY: 0, cursorX: x, cursorY, length: rows.length, getLine } } } as unknown as Parameters<typeof inEmptyLine>[0]);
}
const foot = "  ⏵⏵ auto mode on (shift+tab to cycle) · ← 2 agents";

test("the empty input line of Claude Code", () => {
  expect(shown([line, "❯\u00a0", line, foot])).toBe(true);
  expect(shown([`${"─".repeat(20)} my chat ─`, "❯\u00a0", line, foot])).toBe(true);
  // What it proposes is not written.
  expect(shown(["  text", line, "❯\u00a0~Press up to edit queued messages", line, foot])).toBe(true);
});

test("an arrow to the left is Claude Code's own elsewhere", () => {
  expect(shown([line, "❯\u00a0words", line, foot], 7)).toBe(false);
  // The cursor was moved to the start of what is written.
  expect(shown([line, "❯\u00a0words", line, foot])).toBe(false);
  expect(shown(["Do you want this?", "❯ 1. Yes", "  2. No"])).toBe(false);
  expect(shown([line, "❯\u00a0~describe a task for a new session", line, "  ⏵⏵ auto mode · enter to open · space to reply"])).toBe(false);
  expect(shown([line, "❯\u00a0", line, "  ↑/↓ to select · enter to view", "  ● main"])).toBe(false);
  expect(shown(["user@pc ~", "❯ ", ""])).toBe(false);
});
