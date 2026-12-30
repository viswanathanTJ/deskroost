// What the page showed last, so that it opens with that instead of empty. The hub corrects it a moment later.
//
// Android ends an app in the background whenever it wants the memory, so on a phone this is most of the times it opens.

import type { Chat, Limits, PcId, PcInfo, TmuxTree } from "./proto";
import type { Item } from "./talk";

const KEPT = "deskroost-last-view";
/** After that it says little about now. */
const OLDEST = 12 * 3_600_000;
/** Of one chat, in characters. The rest of it comes from its PC. */
const MOST_TEXT = 200_000;

export interface LastView {
  at: number;
  /** The page that wrote it. Another version may expect other data. */
  by: string;
  pcs: PcInfo[];
  data: Record<PcId, { tmux: TmuxTree | null; chats: Chat[] | null; limits: Limits[] | null }>;
  talk: { key: string; items: Item[] } | null;
}
const page = () => (typeof document === "undefined" ? "" : (document.querySelector<HTMLScriptElement>("script[type=module]")?.src ?? ""));

export function usable(view: LastView | null, by: string, now: number): LastView | null {
  return view?.by === by && Array.isArray(view.pcs) && view.pcs.length > 0 && view.at <= now && now - view.at < OLDEST ? view : null;
}
function read(): LastView | null {
  try {
    return usable(JSON.parse(localStorage.getItem(KEPT) ?? "null") as LastView | null, page(), Date.now());
  } catch {
    return null;
  }
}
/** As it was when the page opened. */
export const lastView = read();

/** The end of a chat. */
export function newest(items: Item[], most = MOST_TEXT): Item[] {
  let left = most;
  let from = items.length;
  while (from > 0 && (left -= JSON.stringify(items[from - 1]).length) >= 0) from--;
  return items.slice(from);
}

type Part = () => Partial<LastView>;
const parts: Part[] = [];
/** `part` is asked when the page goes out of view. Without PCs nothing is kept. */
export const keepInView = (part: Part) => void parts.push(part);

/** Nobody who has to log in may see it. */
export function forgetView() {
  try {
    localStorage.removeItem(KEPT);
  } catch {
    // Then nothing was kept either.
  }
}
function save() {
  const view: LastView = Object.assign({ at: Date.now(), by: page(), pcs: [], data: {}, talk: null }, ...parts.map((p) => p()));
  if (!view.pcs.length) return;
  try {
    localStorage.setItem(KEPT, JSON.stringify(view));
  } catch {
    // Private mode or full: the page opens empty.
    forgetView();
  }
}
if (typeof document !== "undefined") {
  // On a phone this is the last thing a page is told.
  document.addEventListener("visibilitychange", () => document.visibilityState === "hidden" && save());
  addEventListener("pagehide", save);
}
