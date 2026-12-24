// Rows of a list that are dragged to another place by a handle.

import { type KeyboardEvent, type PointerEvent, type RefObject, useEffect, useRef } from "react";

interface Drag {
  from: number;
  to: number;
  /** Where the finger and the list were. */
  y: number;
  scrolled: number;
  now: number;
  rows: { el: HTMLElement; middle: number; height: number }[];
  frame: number;
}
/** This near to the end of the list, it scrolls. */
const EDGE = 48;
/** The same for tabs, of which a phone shows only two or three. */
const SIDE = 24;
/** A finger that stays this long takes the row or tab along. Shorter than the browser's own long press. */
const HOLD = 350;
/** Further than this a finger scrolls, and a mouse drags. */
const SLOP = 7;

/** Else the list scrolls with the finger that carries. It has to listen before the touch starts. */
function useStill(box: RefObject<HTMLElement | null>, busy: () => boolean) {
  useEffect(() => {
    const el = box.current;
    const move = (e: TouchEvent) => busy() && e.cancelable && e.preventDefault();
    el?.addEventListener("touchmove", move, { passive: false });
    return () => el?.removeEventListener("touchmove", move);
  }, []);
}
interface Stoppable {
  stopPropagation(): void;
  preventDefault(): void;
}
const stop = (e: Stoppable) => {
  e.stopPropagation();
  e.preventDefault();
};

export function useCarry(drop: (from: number, to: number) => void) {
  const box = useRef<HTMLDivElement>(null);
  const drag = useRef<Drag | null>(null);
  const wait = useRef<{ x: number; y: number; mouse: boolean; timer: number; lift(y: number): void } | null>(null);
  const dragged = useRef(false);
  useStill(box, () => !!drag.current);

  // The rows are only shifted until the end: moving the element under a finger would end its touch.
  const place = () => {
    const [d, list] = [drag.current, box.current];
    const mine = d?.rows[d.from];
    if (!d || !list || !mine) return;
    const by = d.now - d.y + list.scrollTop - d.scrolled;
    const at = mine.middle + by;
    d.to = d.rows.filter((r, i) => i !== d.from && r.middle < at).length;
    d.rows.forEach((r, i) => {
      const shift = i === d.from ? by : i > d.from && i <= d.to ? -mine.height : i < d.from && i >= d.to ? mine.height : 0;
      r.el.style.transform = shift ? `translateY(${shift}px)` : "";
    });
  };
  const tick = () => {
    const [d, list] = [drag.current, box.current];
    if (!d || !list) return;
    const r = list.getBoundingClientRect();
    const by = d.now < r.top + EDGE ? -7 : d.now > r.bottom - EDGE ? 7 : 0;
    if (by) {
      const before = list.scrollTop;
      // The carried row must not make the list longer and longer.
      if (by < 0 || before + list.clientHeight < d.rows.reduce((h, x) => h + x.height, 0) + 24) list.scrollTop += by;
      if (list.scrollTop !== before) place();
    }
    d.frame = requestAnimationFrame(tick);
  };
  const end = (keep: boolean) => {
    const d = drag.current;
    drag.current = null;
    if (!d) return;
    cancelAnimationFrame(d.frame);
    box.current?.classList.remove("carrying");
    for (const r of d.rows) {
      r.el.style.transform = "";
      r.el.classList.remove("carried");
    }
    // The click that follows is not meant for the row.
    dragged.current = true;
    setTimeout(() => (dragged.current = false), 60);
    if (keep && d.to !== d.from) drop(d.from, d.to);
  };
  const letGo = () => {
    clearTimeout(wait.current?.timer);
    wait.current = null;
  };
  useEffect(
    () => () => {
      letGo();
      end(false);
    },
    [],
  );
  const begin = (el: HTMLElement, pointer: number, y: number, from: number, count: number) => {
    const list = box.current;
    if (!list || drag.current) return;
    const rows = [...list.children].slice(0, count).map((el) => {
      const r = el.getBoundingClientRect();
      return { el: el as HTMLElement, middle: r.top + r.height / 2, height: r.height };
    });
    drag.current = { from, to: from, y, now: y, scrolled: list.scrollTop, rows, frame: requestAnimationFrame(tick) };
    el.setPointerCapture(pointer);
    list.classList.add("carrying");
    rows[from]?.el.classList.add("carried");
    navigator.vibrate?.(10);
  };
  /** The whole row: a finger holds it first, a mouse drags at once. */
  const row = (from: number, count: number) => ({
    onPointerDown: (e: PointerEvent<HTMLElement>) => {
      letGo();
      if (e.button !== 0 || drag.current || count < 2 || (e.target as Element).closest(".btn")) return;
      const [el, pointer, mouse] = [e.currentTarget, e.pointerId, e.pointerType !== "touch"];
      const lift = (y: number) => {
        letGo();
        begin(el, pointer, y, from, count);
      };
      const y = e.clientY;
      wait.current = { x: e.clientX, y, mouse, lift, timer: mouse ? 0 : window.setTimeout(() => lift(y), HOLD) };
    },
    onPointerMove: (e: PointerEvent<HTMLElement>) => {
      const w = wait.current;
      if (w && !e.buttons) letGo();
      else if (w && Math.hypot(e.clientX - w.x, e.clientY - w.y) > SLOP) w.mouse ? w.lift(w.y) : letGo();
      if (!drag.current) return;
      drag.current.now = e.clientY;
      place();
    },
    onPointerUp: () => {
      letGo();
      end(true);
    },
    onPointerCancel: () => {
      letGo();
      end(false);
    },
    onContextMenuCapture: (e: Stoppable) => drag.current && stop(e),
    onClickCapture: (e: Stoppable) => dragged.current && stop(e),
  });

  const grip = (from: number, count: number) => ({
    onPointerDown: (e: PointerEvent<HTMLElement>) => {
      if (e.button === 0) begin(e.currentTarget, e.pointerId, e.clientY, from, count);
    },
    onPointerMove: (e: PointerEvent<HTMLElement>) => {
      if (!drag.current) return;
      drag.current.now = e.clientY;
      place();
    },
    onPointerUp: () => end(true),
    onPointerCancel: () => end(false),
    onKeyDown: (e: KeyboardEvent<HTMLElement>) => {
      const to = from + (e.key === "ArrowUp" ? -1 : e.key === "ArrowDown" ? 1 : 0);
      if (to === from) return;
      e.preventDefault();
      if (to >= 0 && to < count) drop(from, to);
    },
  });
  return { box, grip, row };
}

interface TabDrag {
  el: HTMLElement;
  strip: HTMLElement;
  x: number;
  now: number;
  scrolled: number;
  from: number;
  to: number;
  touch: boolean;
  timer: number;
  /** It was somewhere else, even if it came back. */
  went: boolean;
  /** Empty until the mouse has moved far enough or the finger has stayed: before that it is a click. */
  tabs: { el: HTMLElement; middle: number; width: number }[];
  frame: number;
}
/** Tabs that are dragged to another place in their `.tgroup`. A finger has to hold one first, else it scrolls. `held`: it was only held. */
export function useTabDrag(box: RefObject<HTMLElement | null>, drop: (window: string, beside: string, after: boolean) => void, held: (tab: HTMLElement) => void) {
  const drag = useRef<TabDrag | null>(null);
  const dragged = useRef(false);
  useStill(box, () => !!drag.current?.tabs.length);
  const place = (d: TabDrag) => {
    const mine = d.tabs[d.from];
    if (!mine) return;
    const by = d.now - d.x + d.strip.scrollLeft - d.scrolled;
    d.to = d.tabs.filter((t, i) => i !== d.from && t.middle < mine.middle + by).length;
    d.tabs.forEach((t, i) => {
      const shift = i === d.from ? by : i > d.from && i <= d.to ? -mine.width : i < d.from && i >= d.to ? mine.width : 0;
      t.el.style.transform = shift ? `translateX(${shift}px)` : "";
    });
  };
  const tick = () => {
    const d = drag.current;
    if (!d) return;
    const r = d.strip.getBoundingClientRect();
    const before = d.strip.scrollLeft;
    if (d.now < r.left + SIDE) d.strip.scrollLeft -= 7;
    else if (d.now > r.right - SIDE) d.strip.scrollLeft += 7;
    if (d.strip.scrollLeft !== before) place(d);
    d.frame = requestAnimationFrame(tick);
  };
  const end = (keep: boolean) => {
    const d = drag.current;
    drag.current = null;
    clearTimeout(d?.timer);
    if (!d?.tabs.length) return;
    cancelAnimationFrame(d.frame);
    for (const t of d.tabs) {
      t.el.style.transform = "";
      t.el.classList.remove("carried");
    }
    d.strip.classList.remove("carrying");
    // The click that follows is not meant for the tab.
    dragged.current = true;
    setTimeout(() => (dragged.current = false), 60);
    if (keep && d.touch && !d.went) return held(d.el);
    const [mine, there] = [d.el.dataset.tab, d.tabs[d.to]?.el.dataset.tab];
    if (keep && d.to !== d.from && mine && there) drop(mine, there, d.to > d.from);
  };
  useEffect(() => () => end(false), []);
  const lift = (d: TabDrag, pointer: number) => {
    d.tabs = [...(d.el.closest(".tgroup")?.querySelectorAll<HTMLElement>(".ptab") ?? [])].map((el) => {
      const r = el.getBoundingClientRect();
      return { el, middle: r.left + r.width / 2, width: r.width + 2 };
    });
    d.from = d.to = d.tabs.findIndex((t) => t.el === d.el);
    d.el.setPointerCapture(pointer);
    d.el.classList.add("carried");
    d.strip.classList.add("carrying");
    d.frame = requestAnimationFrame(tick);
    if (d.touch) navigator.vibrate?.(10);
  };
  return {
    onPointerDown: (e: PointerEvent<HTMLElement>) => {
      const strip = box.current;
      end(false);
      if (e.button !== 0 || !strip || (e.target as Element).closest(".tx")) return;
      const d: TabDrag = { el: e.currentTarget, strip, x: e.clientX, now: e.clientX, scrolled: strip.scrollLeft, from: 0, to: 0, touch: e.pointerType === "touch", went: false, timer: 0, tabs: [], frame: 0 };
      const pointer = e.pointerId;
      if (d.touch) d.timer = window.setTimeout(() => lift(d, pointer), HOLD);
      drag.current = d;
    },
    onPointerMove: (e: PointerEvent<HTMLElement>) => {
      const d = drag.current;
      if (!d) return;
      // The button was let go outside of the window.
      if (!e.buttons) return end(false);
      d.now = e.clientX;
      if (!d.tabs.length) {
        if (Math.abs(d.now - d.x) < SLOP) return;
        if (d.touch) return end(false);
        lift(d, e.pointerId);
      }
      if (Math.abs(d.now - d.x) >= SLOP) d.went = true;
      place(d);
    },
    onPointerUp: () => end(true),
    onPointerCancel: () => end(false),
    // Holding a tab also asks for its menu, which comes when it was not dragged.
    onContextMenuCapture: (e: Stoppable) => drag.current?.touch && stop(e),
    onClickCapture: (e: Stoppable) => dragged.current && stop(e),
  };
}
