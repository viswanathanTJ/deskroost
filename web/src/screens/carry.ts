// Rows of a list that are dragged to another place by a handle.

import { type KeyboardEvent, type PointerEvent, useEffect, useRef } from "react";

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

export function useCarry(drop: (from: number, to: number) => void) {
  const box = useRef<HTMLDivElement>(null);
  const drag = useRef<Drag | null>(null);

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
    if (keep && d.to !== d.from) drop(d.from, d.to);
  };
  useEffect(() => () => end(false), []);

  const grip = (from: number, count: number) => ({
    onPointerDown: (e: PointerEvent<HTMLElement>) => {
      const list = box.current;
      if (e.button !== 0 || !list || drag.current) return;
      const rows = [...list.children].slice(0, count).map((el) => {
        const r = el.getBoundingClientRect();
        return { el: el as HTMLElement, middle: r.top + r.height / 2, height: r.height };
      });
      drag.current = { from, to: from, y: e.clientY, now: e.clientY, scrolled: list.scrollTop, rows, frame: requestAnimationFrame(tick) };
      e.currentTarget.setPointerCapture(e.pointerId);
      list.classList.add("carrying");
      rows[from]?.el.classList.add("carried");
      navigator.vibrate?.(10);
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
  return { box, grip };
}

interface TabDrag {
  el: HTMLElement;
  strip: HTMLElement;
  x: number;
  now: number;
  scrolled: number;
  from: number;
  to: number;
  /** Empty until the mouse has moved far enough: before that it is a click. */
  tabs: { el: HTMLElement; middle: number; width: number }[];
  frame: number;
}
/** Tabs that the mouse drags to another place in their `.tgroup`. A finger scrolls the strip instead. */
export function useTabDrag(drop: (window: string, beside: string, after: boolean) => void) {
  const drag = useRef<TabDrag | null>(null);
  const dragged = useRef(false);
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
    if (d.now < r.left + EDGE) d.strip.scrollLeft -= 7;
    else if (d.now > r.right - EDGE) d.strip.scrollLeft += 7;
    if (d.strip.scrollLeft !== before) place(d);
    d.frame = requestAnimationFrame(tick);
  };
  const end = (keep: boolean) => {
    const d = drag.current;
    drag.current = null;
    if (!d?.tabs.length) return;
    cancelAnimationFrame(d.frame);
    for (const t of d.tabs) {
      t.el.style.transform = "";
      t.el.classList.remove("carried");
    }
    d.strip.classList.remove("carrying");
    // The click that follows is not meant for the tab.
    dragged.current = true;
    setTimeout(() => (dragged.current = false));
    const [mine, there] = [d.el.dataset.tab, d.tabs[d.to]?.el.dataset.tab];
    if (keep && d.to !== d.from && mine && there) drop(mine, there, d.to > d.from);
  };
  useEffect(() => () => end(false), []);
  return {
    onPointerDown: (e: PointerEvent<HTMLElement>) => {
      const strip = e.currentTarget.closest<HTMLElement>(".ptabs");
      if (e.button !== 0 || e.pointerType === "touch" || !strip || (e.target as Element).closest(".tx")) return;
      drag.current = { el: e.currentTarget, strip, x: e.clientX, now: e.clientX, scrolled: strip.scrollLeft, from: 0, to: 0, tabs: [], frame: 0 };
    },
    onPointerMove: (e: PointerEvent<HTMLElement>) => {
      const d = drag.current;
      if (!d) return;
      // The button was let go outside of the window.
      if (!e.buttons) return end(false);
      d.now = e.clientX;
      if (!d.tabs.length) {
        if (Math.abs(d.now - d.x) < 6) return;
        d.tabs = [...(d.el.closest(".tgroup")?.querySelectorAll<HTMLElement>(".ptab") ?? [])].map((el) => {
          const r = el.getBoundingClientRect();
          return { el, middle: r.left + r.width / 2, width: r.width + 2 };
        });
        d.from = d.to = d.tabs.findIndex((t) => t.el === d.el);
        d.el.setPointerCapture(e.pointerId);
        d.el.classList.add("carried");
        d.strip.classList.add("carrying");
        d.frame = requestAnimationFrame(tick);
      }
      place(d);
    },
    onPointerUp: () => end(true),
    onPointerCancel: () => end(false),
    onClickCapture: (e: { stopPropagation(): void; preventDefault(): void }) => {
      if (!dragged.current) return;
      e.stopPropagation();
      e.preventDefault();
    },
  };
}
