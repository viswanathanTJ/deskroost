// Finding text in a terminal, its history included. The browser's own search cannot see it: the
// terminal is a picture.

export interface Hit {
  row: number;
  col: number;
  /** In cells. It may go on in the next rows. */
  length: number;
}
interface Cell {
  getChars(): string;
  getWidth(): number;
}
interface Line {
  isWrapped: boolean;
  length: number;
  getCell(x: number): Cell | undefined;
}
export interface Lines {
  length: number;
  getLine(y: number): Line | undefined;
}

export function find(lines: Lines, wanted: string, cols: number): Hit[] {
  const needle = wanted.toLowerCase();
  const hits: Hit[] = [];
  if (!needle) return hits;
  let text = "";
  /** The cell of each letter, counted over all rows. */
  let cells: number[] = [];
  const search = () => {
    // Lower case can be longer than the letter, so each letter was lowered by itself.
    for (let at = text.indexOf(needle); at >= 0; at = text.indexOf(needle, at + needle.length)) {
      const from = cells[at] ?? 0;
      const to = cells[at + needle.length] ?? (cells[at + needle.length - 1] ?? from) + 1;
      hits.push({ row: Math.floor(from / cols), col: from % cols, length: Math.max(1, to - from) });
    }
    text = "";
    cells = [];
  };
  for (let y = 0; y < lines.length; y++) {
    const line = lines.getLine(y);
    if (!line) continue;
    if (!line.isWrapped) search();
    for (let x = 0; x < Math.min(line.length, cols); x++) {
      const cell = line.getCell(x);
      // The second half of a wide letter.
      if (!cell || cell.getWidth() === 0) continue;
      const chars = (cell.getChars() || " ").toLowerCase();
      for (let i = 0; i < chars.length; i++) cells.push(y * cols + x);
      text += chars;
    }
  }
  search();
  return hits;
}
