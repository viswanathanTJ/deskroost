// Arrow keys go to the nearest control on that side, on every screen. Lists with keys of their own handle them first
// and let go at their ends. Text fields keep the arrows while they need them.

import { closeHints, hintsFrom, hintsOpen, PRESSABLE, press } from "./hints";

export type Way = "up" | "down" | "left" | "right";
export interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}
const WAYS: Record<string, Way> = { ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", ArrowRight: "right" };
const upDown = (way: Way) => way === "up" || way === "down";

/** How far aside something may be, compared with how far ahead. */
const ASIDE = 3;
/** But a control at the other end of the next row is still closer than one far below. */
const MOST_ASIDE = 150;
/** The place of the nearest box on that side, or -1. */
export function nearest(from: Box, boxes: Box[], way: Way): number {
  let best = -1;
  let least = Infinity;
  boxes.forEach((b, i) => {
    const ahead = { up: from.top - b.bottom, down: b.top - from.bottom, left: from.left - b.right, right: b.left - from.right }[way];
    // Neighbours may touch or overlap a little.
    const size = upDown(way) ? Math.min(from.bottom - from.top, b.bottom - b.top) : Math.min(from.right - from.left, b.right - b.left);
    if (ahead < -size / 2) return;
    const aside = upDown(way) ? Math.max(0, b.left - from.right, from.left - b.right) : Math.max(0, b.top - from.bottom, from.top - b.bottom);
    // Left and right stay in the row, unless there is nothing.
    const cost = Math.max(0, ahead) + (upDown(way) ? Math.min(MOST_ASIDE, aside * ASIDE) : aside * ASIDE + (aside ? 400 : 0)) + middle(from, b, way) / 100;
    if (cost < least) [best, least] = [i, cost];
  });
  return best;
}
const middle = (a: Box, b: Box, way: Way) => (upDown(way) ? Math.abs(a.left - b.left) : Math.abs(a.top + a.bottom - b.top - b.bottom) / 2);

/** Parts of the page. Going sideways into one comes back to where one was in it. */
const PARTS = "dialog,#rail,.tlist,.tside,.tconv,.dkside,.mleft,.panes,#status,#main,header";
const lastIn = new WeakMap<Element, HTMLElement>();
let last: HTMLElement | null = null;
/** The mouse was used since: the browser scrolls what was clicked. */
let mouse = false;

const partOf = (el: Element) => el.closest(PARTS);
const usable = (el: HTMLElement) => el.isConnected && !el.matches(":disabled,[aria-disabled=true]") && el.checkVisibility({ visibilityProperty: true }) && el.getClientRects().length > 0;

function controls(root: ParentNode): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>(PRESSABLE)].filter(
    (el) => usable(el) && !el.matches("[type=hidden],.skip,.xterm-helper-textarea,.xterm *,.rdkeys") && (el.tabIndex >= 0 || el.matches(".xt")),
  );
}

const canScroll = (el: Element, way: Way) =>
  /auto|scroll/.test(getComputedStyle(el)[upDown(way) ? "overflowY" : "overflowX"]) &&
  { up: el.scrollTop > 1, down: el.scrollTop + el.clientHeight < el.scrollHeight - 1, left: el.scrollLeft > 1, right: el.scrollLeft + el.clientWidth < el.scrollWidth - 1 }[way];
function scrollerOf(el: Element | null, way: Way): Element | null {
  for (let e = el; e && e !== document.body; e = e.parentElement) if (canScroll(e, way)) return e;
  return null;
}

/** Whether the field needs this arrow itself. */
function keeps(el: Element, way: Way): boolean {
  if (el.matches("video,audio,iframe,[contenteditable=true],.rdkeys,.xterm-helper-textarea")) return true;
  if (el instanceof HTMLSelectElement) return isOpen(el);
  if (el instanceof HTMLTextAreaElement) return !!el.value;
  if (!(el instanceof HTMLInputElement) || /^(checkbox|button|submit|file)$/.test(el.type)) return false;
  if (el.type === "range") return !upDown(way);
  if (/^(number|date|time|datetime-local|month|week|color|radio)$/.test(el.type)) return true;
  return !upDown(way) && !!el.value;
}
function isOpen(el: HTMLSelectElement): boolean {
  try {
    return el.matches(":open");
  } catch {
    return false;
  }
}

function goTo(el: HTMLElement, again: boolean) {
  if (el.matches(".xt")) return press(el);
  el.focus({ preventScroll: true });
  // Smooth scrolling falls behind a key that is held down.
  el.scrollIntoView({ block: "nearest", inline: "nearest", behavior: again || matchMedia("(prefers-reduced-motion:reduce)").matches ? "instant" : "smooth" });
}

/** Where to begin when nothing has the keyboard. */
function start(root: ParentNode, all: HTMLElement[]): HTMLElement | undefined {
  const main = document.getElementById("main");
  return root.querySelector<HTMLElement>(".tscroll") ?? all.find((el) => main?.contains(el) && el.matches("[aria-current=true],[aria-selected=true]")) ?? all.find((el) => main?.contains(el)) ?? all[0];
}

/** Moves the keyboard. False: the browser should do what it does with this key. */
function move(from: HTMLElement | null, way: Way, again: boolean): boolean {
  const root = [...document.querySelectorAll("dialog[open]")].at(-1) ?? document;
  const all = controls(root);
  if (!from || !root.contains(from)) {
    const first = start(root, all);
    if (first) goTo(first, again);
    return !!first;
  }
  // Something that scrolls and has the keyboard itself, such as the messages of a chat.
  if (canScroll(from, way)) return false;
  const part = partOf(from);
  const others = [...all, ...root.querySelectorAll<HTMLElement>(".tscroll")].filter((el) => el !== from && !el.contains(from) && !from.contains(el));
  // A list is one step, so its rows are not taken for places beside it.
  const near = upDown(way) ? others.filter((el) => partOf(el) === part) : others;
  const at = from.getBoundingClientRect();
  const pick = (els: HTMLElement[]) => els[nearest(at, els.map((el) => el.getBoundingClientRect()), way)];
  let to = pick(near) ?? (near === others ? undefined : pick(others.filter((el) => beside(at, el.getBoundingClientRect()))));
  const scroller = scrollerOf(from, way);
  if (scroller && upDown(way)) {
    const r = scroller.getBoundingClientRect();
    const t = to?.getBoundingClientRect();
    const far = !t || !scroller.contains(to ?? null) || (way === "down" ? t.top > r.bottom + r.height / 2 : t.bottom < r.top - r.height / 2);
    if (far) {
      // Text without anything to press must be readable, too.
      scroller.scrollBy({ top: (way === "down" ? 1 : -1) * Math.min(120, r.height / 2), behavior: again ? "instant" : "smooth" });
      return true;
    }
  }
  if (!to) return false;
  const other = partOf(to);
  if (other && other !== part && !upDown(way)) {
    const known = lastIn.get(other);
    const current = [...other.querySelectorAll<HTMLElement>("[aria-current=true],[aria-current=page]")].find((el) => partOf(el) === other && usable(el));
    to = (other.matches("#rail,.tlist") ? current : undefined) ?? (known && usable(known) ? known : undefined) ?? current ?? to;
  }
  goTo(to, again);
  return true;
}
const beside = (a: Box, b: Box) => a.left < b.right && b.left < a.right;

/** While the labels are shown, before they see the key: arrows go on from where the keyboard was, also from a terminal. */
export function arrowInHints(e: KeyboardEvent): boolean {
  const way = WAYS[e.key];
  if (!way || !hintsOpen()) return false;
  const from = hintsFrom()?.closest<HTMLElement>(".xt") ?? hintsFrom() ?? last;
  closeHints();
  // The text that is being written stays; only the keyboard moves on.
  move(from && usable(from) ? from : null, way, false);
  return true;
}

let before = -1000;
/** One step from where the keyboard was, also from a terminal. */
export function arrowFrom(from: HTMLElement | null, way: Way) {
  const el = from?.closest<HTMLElement>(".xt") ?? from ?? last;
  move(el && usable(el) ? el : null, way, false);
}
/** After everything else on the page had the key. */
export function arrowKeys(e: KeyboardEvent) {
  if (e.defaultPrevented || e.isComposing || e.ctrlKey || e.altKey || e.metaKey || e.shiftKey) return;
  const at = document.activeElement;
  const el = at instanceof HTMLElement && at !== document.body && at.id !== "main" ? at : null;
  if (e.key === "Enter" && el instanceof HTMLSelectElement && !isOpen(el)) {
    e.preventDefault();
    el.showPicker();
    return;
  }
  const way = WAYS[e.key];
  if (!way || (el && keeps(el, way))) return;
  if (!el && mouse) return;
  const fast = e.repeat || e.timeStamp - before < 160;
  before = e.timeStamp;
  if (move(el ?? (last && usable(last) ? last : null), way, fast)) e.preventDefault();
}

export function followFocus(): () => void {
  const focused = (e: FocusEvent) => {
    if (!(e.target instanceof HTMLElement) || e.target.id === "main" || e.target.matches("dialog")) return;
    const el = e.target.closest<HTMLElement>(".xt") ?? e.target;
    last = el;
    mouse = false;
    const part = partOf(el);
    if (part) lastIn.set(part, el);
  };
  const pressed = () => {
    mouse = true;
  };
  document.addEventListener("focusin", focused);
  document.addEventListener("pointerdown", pressed, true);
  addEventListener("keydown", arrowKeys);
  return () => {
    document.removeEventListener("focusin", focused);
    document.removeEventListener("pointerdown", pressed, true);
    removeEventListener("keydown", arrowKeys);
  };
}
