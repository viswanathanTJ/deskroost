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
