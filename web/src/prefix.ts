// tmux keys: the prefix, then one key. Keys go straight to the program in a split, past tmux's own
// key table, so the page has to know them.

import type { TmuxPane } from "./proto";

export type Way = "left" | "right" | "up" | "down";
export type Act =
  | { do: "tab" | "split" | "below" | "zoom" | "close_split" | "close_tab" | "next" | "previous" | "last" | "next_split" | "list" | "help" | "leave" | "send" }
  | { do: "number"; n: number }
  | { do: "side"; way: Way };

export const HELP: [string, string][] = [
  ["c", "New tab in the same folder"],
  ["z", "Zoom one split"],
  ["s or %", "Split side by side"],
  ['v or "', "Split below"],
  ["x", "Close this split"],
  ["X or &", "Close this tab"],
  ["n / p", "Next, previous tab"],
  ["Tab", "The tab before"],
  ["1 … 9", "Tab by number"],
  ["h j k l, arrows", "Split to the left, below, above, right"],
  ["o", "Next split"],
  ["w or 0", "Search tabs"],
  ["d", "Leave the terminal"],
  ["a", "Send Ctrl+A to the program"],
  ["The same again", "Cancel"],
];
const KEYS: Record<string, Act> = {
  c: { do: "tab" },
  z: { do: "zoom" },
  s: { do: "split" },
  "%": { do: "split" },
  v: { do: "below" },
  '"': { do: "below" },
  x: { do: "close_split" },
  X: { do: "close_tab" },
  "&": { do: "close_tab" },
  n: { do: "next" },
  p: { do: "previous" },
  Tab: { do: "last" },
  o: { do: "next_split" },
  w: { do: "list" },
  "0": { do: "list" },
  "?": { do: "help" },
  d: { do: "leave" },
  a: { do: "send" },
  h: { do: "side", way: "left" },
  j: { do: "side", way: "down" },
  k: { do: "side", way: "up" },
  l: { do: "side", way: "right" },
  ArrowLeft: { do: "side", way: "left" },
  ArrowDown: { do: "side", way: "down" },
  ArrowUp: { do: "side", way: "up" },
  ArrowRight: { do: "side", way: "right" },
};
export function actOf(e: { key: string; code: string; ctrlKey: boolean; altKey: boolean; metaKey: boolean }): Act | null {
  // Ctrl may still be down from Ctrl+A.
  if (e.altKey || e.metaKey) return null;
  if (/^[1-9]$/.test(e.key)) return { do: "number", n: Number(e.key) };
  return Object.hasOwn(KEYS, e.key) ? (KEYS[e.key] ?? null) : null;
}

type Box = Pick<TmuxPane, "id" | "left" | "top" | "cols" | "rows">;
/** The split on that side: the nearest one, and of those the one that shares most of the edge. */
export function beside<P extends Box>(from: P, all: P[], way: Way): P | null {
  const across = way === "left" || way === "right";
  const span = (p: Box) => (across ? [p.top, p.top + p.rows] : [p.left, p.left + p.cols]) as [number, number];
  const gap = (p: Box) =>
    way === "left"
      ? from.left - (p.left + p.cols)
      : way === "right"
        ? p.left - (from.left + from.cols)
        : way === "up"
          ? from.top - (p.top + p.rows)
          : p.top - (from.top + from.rows);
  const [a, b] = span(from);
  const shared = (p: Box) => Math.min(b, span(p)[1]) - Math.max(a, span(p)[0]);
  const found = all.filter((p) => p.id !== from.id && gap(p) >= 0 && shared(p) > 0);
  return found.sort((x, y) => gap(x) - gap(y) || shared(y) - shared(x))[0] ?? null;
}
