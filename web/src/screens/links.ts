// Links in terminal text, also when a program broke a long one over several lines.
import type { IBufferLine, ILink, ILinkProvider, Terminal } from "@xterm/xterm";

const URL_TEXT = /https?:\/\/[^\s"'<>`{}|\\^│]*[^\s"'<>`{}|\\^│.,:;!?()[\]*…]/gi;
/** Programs leave up to this many cells free at the right edge. */
const EDGE = 3;
const MOST_ROWS = 20;

interface Row {
  text: string;
  /** Column of each character in `text`. */
  at: number[];
  /** tmux or xterm.js broke the line before this row. */
  wrapped: boolean;
}

function read(line: IBufferLine | undefined): Row | null {
  if (!line) return null;
  const row: Row = { text: "", at: [], wrapped: line.isWrapped };
  for (let x = 0; x < line.length; x++) {
    const cell = line.getCell(x);
    if (!cell || !cell.getWidth()) continue;
    for (const c of cell.getChars() || " ") {
      row.text += c;
      for (let i = 0; i < c.length; i++) row.at.push(x);
    }
  }
  row.text = row.text.trimEnd();
  return row;
}

/** Where the text of `next` begins when it carries on a link that `row` could not hold, or -1. */
function carriesOn(row: Row, next: Row, cols: number): number {
  if (next.wrapped) return 0;
  const end = row.at[row.text.length - 1] ?? 0;
  if (end + 1 < cols - EDGE || !/https?:\/\/\S*$|^\s*\S+$/i.test(row.text)) return -1;
  const [, indent = "", word = "", rest = ""] = /^(\s*)(\S*)(.*)$/.exec(next.text) ?? [];
  // A link that ended at the edge by chance is followed by an ordinary word.
  if (!word || indent.length > 12 || /^https?:/i.test(word) || (rest.trim() && /^[A-Za-z]+[.,:;!?]*$/.test(word))) return -1;
  return indent.length;
}

export interface Found {
  url: string;
  /** Columns from 0, the end is not included. One part for each row. */
  parts: { y: number; from: number; to: number }[];
}

/** The links that touch row `y`, counted from 0. */
export function linksAt(term: Terminal, y: number): Found[] {
  const b = term.buffer.active;
  const get = (n: number) => read(b.getLine(n));
  let top = y;
  let row = get(y);
  if (!row) return [];
  for (let above = get(top - 1); above && y - top < MOST_ROWS && carriesOn(above, row, term.cols) >= 0; above = get(top - 1)) {
    row = above;
    top--;
  }
  let text = "";
  const places: { y: number; x: number }[] = [];
  for (let n = top, skip = 0; row && n - top < 2 * MOST_ROWS; n++) {
    text += row.text.slice(skip);
    for (let i = skip; i < row.text.length; i++) places.push({ y: n, x: row.at[i] ?? 0 });
    const next = get(n + 1);
    skip = next ? carriesOn(row, next, term.cols) : -1;
    if (skip < 0) break;
    row = next;
  }
  const found: Found[] = [];
  for (const m of text.matchAll(URL_TEXT)) {
    const parts: Found["parts"] = [];
    for (const p of places.slice(m.index, m.index + m[0].length)) {
      const last = parts.at(-1);
      if (last?.y === p.y) last.to = p.x + 1;
      else parts.push({ y: p.y, from: p.x, to: p.x + 1 });
    }
    if (URL.canParse(m[0]) && parts.some((p) => p.y === y)) found.push({ url: m[0], parts });
  }
  return found;
}

export const openLink = (url: string) => void window.open(url, "_blank", "noopener,noreferrer");

export function linkProvider(term: Terminal): ILinkProvider {
  return {
    provideLinks(line, done) {
      const links = linksAt(term, line - 1).flatMap(({ url, parts }): ILink[] =>
        parts
          .filter((p) => p.y === line - 1)
          .map((p) => ({
            text: url,
            range: { start: { x: p.from + 1, y: line }, end: { x: p.to, y: line } },
            activate: () => openLink(url),
          })),
      );
      done(links.length ? links : undefined);
    },
  };
}
