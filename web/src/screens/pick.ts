// Selecting text in a terminal with a finger, as elsewhere on a phone: hold a word, drag its ends, copy.

import type { IBuffer, Terminal } from "@xterm/xterm";

/** Cells, counted from the start of the oldest line. `to` is the first one after it. */
export interface Span {
  from: number;
  to: number;
}
type Lines = Pick<IBuffer, "getLine" | "length">;

/** Between two words. Frames around a text are no part of it. */
const GAP = /^[\s"'`()[\]{}<>,;│┃║|─━═╭╮╰╯┌┐└┘├┤┬┴┼]*$/;
/** Belongs to the sentence, not to the path or address before it. */
const STOP = /^[.:!?…]$/;

function reader(b: Lines, cols: number) {
  return (at: number): string => {
    const line = b.getLine(Math.floor(at / cols));
    const cell = line?.getCell(at % cols);
    // The second half of a wide character has no text of its own.
    if (cell?.getWidth() === 0 && at % cols) return line?.getCell((at % cols) - 1)?.getChars() || " ";
    return cell?.getChars() || " ";
  };
}

/** The line with this cell, over all rows that it was broken into. */
export function lineAt(b: Lines, cols: number, at: number): Span {
  let first = Math.floor(at / cols);
  let last = first;
  while (first > 0 && b.getLine(first)?.isWrapped) first--;
  while (last + 1 < b.length && b.getLine(last + 1)?.isWrapped) last++;
  return { from: first * cols, to: (last + 1) * cols };
}

/** The text of a line without the space and the frame around it. `null`: there is none. */
export function textAt(b: Lines, cols: number, at: number): Span | null {
  const read = reader(b, cols);
  let { from, to } = lineAt(b, cols, at);
  const edge = (i: number) => /^[\s│┃║|]$/.test(read(i));
  while (from < to && edge(from)) from++;
  while (to > from && edge(to - 1)) to--;
  return from < to ? { from, to } : null;
}

/** A word, path or address. `null`: the finger is between two of them. */
export function wordAt(b: Lines, cols: number, at: number): Span | null {
  const read = reader(b, cols);
  if (GAP.test(read(at))) return null;
  const line = lineAt(b, cols, at);
  let [from, to] = [at, at + 1];
  while (from > line.from && !GAP.test(read(from - 1))) from--;
  while (to < line.to && !GAP.test(read(to))) to++;
  while (to - 1 > at && STOP.test(read(to - 1))) to--;
  return { from, to };
}

const joined = (a: Span, b: Span): Span => ({ from: Math.min(a.from, b.from), to: Math.max(a.to, b.to) });

/** The finger is near an edge: what lies behind it comes into view. */
const EDGE = 28;
const NUDGE_EVERY = 70;
/** What can be seen of the ends to drag, in both directions. */
const GRIP = 20;

export interface Picking {
  readonly on: boolean;
  /** False when there is no text. */
  start(x: number, y: number): boolean;
  /** The finger that started it goes on. */
  extend(x: number, y: number): void;
  /** The finger left. Now the ends can be dragged. */
  rest(): void;
  /** Everything in view. */
  all(): void;
  stop(): void;
  dispose(): void;
}

/**
 * `el` scrolls, and has the terminal in it. `still` holds back new output while something is selected: else the text would
 * move away under the finger.
 */
export function picking(el: HTMLElement, term: Terminal, still: (on: boolean) => void, copy: (text: string) => void): Picking {
  let span: Span | null = null;
  /** The word that the finger began with. */
  let first: Span | null = null;
  let point = { x: 0, y: 0 };
  let nudging = 0;
  /** How far each end hangs above its place. */
  const lifted = [0, 0];

  const screen = () => (term.element?.querySelector(".xterm-screen") ?? el).getBoundingClientRect();
  const cell = () => {
    const s = screen();
    return { s, w: s.width / term.cols || 8, h: s.height / term.rows || 16 };
  };
  const within = (n: number, most: number) => Math.min(most, Math.max(0, n));
  /** `edge`: the nearest gap between two cells, and not the cell itself. */
  const cellAt = (x: number, y: number, edge = false) => {
    const { s, w, h } = cell();
    const row = within(Math.floor((y - s.top) / h), term.rows - 1) + term.buffer.active.viewportY;
    const col = (x - s.left) / w;
    return row * term.cols + (edge ? within(Math.round(col), term.cols) : within(Math.floor(col), term.cols - 1));
  };

  const button = (text: string, name: string, does: () => void) => {
    const b = document.createElement("button");
    b.className = "btn";
    b.textContent = text;
    b.setAttribute("aria-label", name);
    b.addEventListener("click", does);
    return b;
  };
  const bar = document.createElement("div");
  bar.className = "pickbar";
  bar.setAttribute("role", "toolbar");
  bar.setAttribute("aria-label", "Selected text");
  // The keyboard stays as it is.
  bar.addEventListener("pointerdown", (e) => (e.preventDefault(), e.stopPropagation()));
  const ends = (["from", "to"] as const).map((side) => {
    const grip = document.createElement("div");
    grip.className = `pickend ${side}`;
    return grip;
  });

  const place = () => {
    if (!span) return;
    const { s, w, h } = cell();
    const top = term.buffer.active.viewportY;
    const box = el.getBoundingClientRect();
    const at = (i: number, last: boolean) => {
      // The end of a full row is there, not at the start of the next one.
      const row = Math.floor((last ? i - 1 : i) / term.cols);
      return { x: s.left + (i - row * term.cols) * w, y: s.top + (row - top) * h };
    };
    const [a, b] = [at(span.from, false), at(span.to, true)];
    [a, b].forEach((p, i) => {
      const grip = ends[i];
      if (!grip) return;
      // At an edge it hangs to the other side, and in the last row it covers the text, or nobody could take it.
      grip.classList.toggle("flip", i ? p.x > box.right - GRIP : p.x < box.left + GRIP);
      const under = p.y + h;
      lifted[i] = p.y < box.bottom ? Math.max(0, under + GRIP - box.bottom) : 0;
      grip.style.left = `${p.x - box.left + el.scrollLeft}px`;
      grip.style.top = `${under - (lifted[i] ?? 0) - box.top + el.scrollTop}px`;
      grip.hidden = p.y < s.top - 1 || p.y > s.bottom - h / 2;
    });
    const home = bar.offsetParent?.getBoundingClientRect() ?? box;
    const [wide, high] = [bar.offsetWidth, bar.offsetHeight];
    const above = a.y - high - 8;
    // Below the grips, which hang under the text.
    const below = b.y + h + 34;
    const y = above >= box.top ? above : below + high <= box.bottom ? below : box.top + 8;
    const middle = a.y === b.y ? (a.x + b.x) / 2 : box.left + box.width / 2;
    bar.style.left = `${within(middle - wide / 2 - box.left - 8, box.width - wide - 16) + box.left + 8 - home.left}px`;
    bar.style.top = `${y - home.top}px`;
  };
  const show = (next: Span) => {
    const new_ = !span;
    span = next;
    if (new_) {
      still(true);
      el.append(...ends);
      el.parentElement?.append(bar);
    }
    term.select(next.from % term.cols, Math.floor(next.from / term.cols), next.to - next.from);
    place();
  };
  const stop = () => {
    clearInterval(nudging);
    nudging = 0;
    if (!span) return;
    span = first = null;
    bar.remove();
    for (const grip of ends) grip.remove();
    term.clearSelection();
    still(false);
  };

  /** Only the terminal's own older lines. A full-screen program would have to draw them. */
  const older = () => term.buffer.active.type === "normal" && term.modes.mouseTrackingMode === "none";
  const nudge = (again: () => void) => {
    clearInterval(nudging);
    nudging = window.setInterval(() => {
      const box = el.getBoundingClientRect();
      const { w, h } = cell();
      const way = (p: number, low: number, high: number) => (p < low + EDGE ? -1 : p > high - EDGE ? 1 : 0);
      const [dx, dy] = [way(point.x, box.left, box.right), way(point.y, box.top, box.bottom)];
      if (!dx && !dy) return;
      const [left, top, line] = [el.scrollLeft, el.scrollTop, term.buffer.active.viewportY];
      el.scrollLeft += dx * w * 2;
      el.scrollTop += dy * h;
      if (dy && el.scrollTop === top && older()) term.scrollLines(dy);
      if (el.scrollLeft !== left || el.scrollTop !== top || term.buffer.active.viewportY !== line) again();
    }, NUDGE_EVERY);
  };
  const reach = () => {
    if (!first) return;
    const at = cellAt(point.x, point.y);
    show(joined(first, wordAt(term.buffer.active, term.cols, at) ?? { from: at, to: at + 1 }));
  };

  ends.forEach((grip, i) => {
    let stays = 0;
    let off = { x: 0, y: 0 };
    const reachEnd = () => {
      const at = cellAt(point.x + off.x, point.y + off.y, true);
      // One end may be dragged past the other.
      if (at !== stays) show({ from: Math.min(at, stays), to: Math.max(at, stays) });
    };
    grip.addEventListener("touchstart", (e) => {
      const t = e.touches[0];
      if (!t || !span) return;
      e.preventDefault();
      e.stopPropagation();
      stays = i ? span.from : span.to;
      const r = grip.getBoundingClientRect();
      // The finger is below the text that it drags to, so that both can be seen.
      off = { x: r.left + r.width / 2 - t.clientX, y: r.top + (lifted[i] ?? 0) - t.clientY - cell().h / 2 };
      point = { x: t.clientX, y: t.clientY };
      nudge(reachEnd);
    });
    grip.addEventListener("touchmove", (e) => {
      const t = e.touches[0];
      if (!t) return;
      e.preventDefault();
      e.stopPropagation();
      point = { x: t.clientX, y: t.clientY };
      reachEnd();
    });
    for (const type of ["touchend", "touchcancel"]) {
      grip.addEventListener(type, (e) => {
        e.preventDefault();
        e.stopPropagation();
        clearInterval(nudging);
        place();
      });
    }
  });

  const all = () => {
    const top = term.buffer.active.viewportY * term.cols;
    show({ from: top, to: top + term.rows * term.cols });
  };
  bar.append(
    button("Copy", "Copy the selected text", () => {
      const text = term.getSelection();
      stop();
      if (text) copy(text);
    }),
    button("Line", "Select the whole line", () => {
      if (!span) return;
      const b = term.buffer.active;
      show(joined(textAt(b, term.cols, span.from) ?? span, textAt(b, term.cols, span.to - 1) ?? span));
    }),
    button("Screen", "Select everything in view", all),
    button("✕", "Select nothing", stop),
  );

  // Typing takes the selection away, and so does a new picture of the terminal.
  const gone = term.onSelectionChange(() => span && !term.hasSelection() && stop());
  const moved = term.onScroll(place);
  el.addEventListener("scroll", place, { passive: true });
  return {
    get on() {
      return !!span;
    },
    start(x, y) {
      const at = cellAt(x, y);
      const b = term.buffer.active;
      const found = wordAt(b, term.cols, at) ?? textAt(b, term.cols, at);
      if (!found) return false;
      point = { x, y };
      show(found);
      first = found;
      nudge(reach);
      return true;
    },
    extend(x, y) {
      point = { x, y };
      reach();
    },
    rest() {
      clearInterval(nudging);
      first = null;
      place();
    },
    all,
    stop,
    dispose() {
      stop();
      gone.dispose();
      moved.dispose();
      el.removeEventListener("scroll", place);
    },
  };
}
