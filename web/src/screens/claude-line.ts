// Claude Code's input line, as a terminal shows it.

import type { Terminal } from "@xterm/xterm";

type Shown = Pick<Terminal, "buffer" | "cols">;

/** The lines above and below it. The upper one may hold the name of the chat. */
const LINE = /^\s*─{10}|\s─\s*$/;
/** Then the keys belong to a list below the line, or to the list of all chats. */
const LISTS = /\b(enter|space) to \w/i;

/** Whether the cursor stands in the empty input line. An arrow to the left would open Claude Code's list of all chats there. */
export function inEmptyLine({ buffer, cols }: Shown): boolean {
  const b = buffer.active;
  const y = b.baseY + b.cursorY;
  const text = (at: number) => b.getLine(at)?.translateToString(true) ?? "";
  const line = b.getLine(y);
  if (!line || b.cursorX !== 2 || !/^[❯>](\s|$)/.test(text(y)) || !LINE.test(text(y - 1)) || !LINE.test(text(y + 1))) return false;
  // What Claude proposes there is dim, and the cursor may stand on its first letter.
  for (let x = 2; x < cols; x++) {
    const cell = line.getCell(x);
    if (cell?.getChars().trim() && !cell.isDim() && !cell.isInverse()) return false;
  }
  for (let at = y + 2; at < b.baseY + b.cursorY + 12 && at < b.length; at++) if (LISTS.test(text(at))) return false;
  return true;
}
