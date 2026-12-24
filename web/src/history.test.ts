import text from "../../crates/tmux/history.sample?raw";
import { Terminal } from "@xterm/xterm";
import { expect, it } from "vitest";

it("keeps every line of a history that is longer than the screen", async () => {
  const t = new Terminal({ cols: 20, rows: 6, scrollback: 100, allowProposedApi: true });
  await new Promise<void>((done) => t.write(text, done));
  const b = t.buffer.active;
  const lines = Array.from({ length: b.length }, (_, i) => b.getLine(i)?.translateToString(true));
  expect(lines).toEqual(Array.from({ length: 40 }, (_, i) => `line ${i + 1}`));
  // The red background of line 40 starts there and runs on nowhere else.
  expect(b.getLine(37)?.getCell(0)?.isBgDefault()).toBe(true);
  expect(b.getLine(39)?.getCell(0)?.isBgDefault()).toBe(false);
});
