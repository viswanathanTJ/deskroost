// Swiping sideways over a chat opens the one beside it.

import { type RefObject, useEffect, useRef, useState } from "react";

/** 1: the finger goes left, to the next one. */
export type Way = 1 | -1;
/** `far`: letting go now moves on. */
export type Pull = { way: Way; far: boolean } | null;

const START = 8;
const calm = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
/** The next chat comes in from the side it was on. */
let came: Way | null = null;

/** Something under the finger that needs sideways moves itself: wide code, a table, a text that is written. */
function needsIt(from: EventTarget | null, root: HTMLElement): boolean {
  if (!(from instanceof Element)) return true;
  const field = from.closest<HTMLInputElement>("input,textarea,select");
  if (field?.value || from.closest("[role=dialog],[data-zoomed]")) return true;
  for (let el: Element | null = from; el && el !== root; el = el.parentElement)
    if (el.scrollWidth > el.clientWidth + 1 && /auto|scroll/.test(getComputedStyle(el).overflowX)) return true;
  return false;
}

export function useSwipe(ref: RefObject<HTMLElement | null>, on: boolean, step: (way: Way) => void): Pull {
  const [pull, setPull] = useState<Pull>(null);
  const go = useRef(step);
  go.current = step;
  useEffect(() => {
    const el = ref.current;
    const way = came;
    came = null;
    if (el && way && !calm()) el.animate([{ transform: `translateX(${way * 60}%)`, opacity: 0.4 }, {}], { duration: 180, easing: "ease-out" });
  }, []);
  useEffect(() => {
    const el = ref.current;
    if (!el || !on) return;
    let at: { x: number; y: number; time: number; sideways: boolean } | null = null;
    let last: Pull = null;
    const show = (p: Pull) => {
      if (p?.way !== last?.way || p?.far !== last?.far) setPull(p);
      last = p;
    };
    const drop = (by = 0) => {
      at = null;
      show(null);
      el.style.transform = "";
      if (by && !calm()) el.animate([{ transform: `translateX(${by}px)` }, {}], { duration: 150, easing: "ease-out" });
    };
    const start = (e: TouchEvent) => {
      const t = e.touches[0];
      if (at?.sideways) drop();
      at = t && e.touches.length === 1 && !needsIt(e.target, el) ? { x: t.clientX, y: t.clientY, time: e.timeStamp, sideways: false } : null;
    };
    const move = (e: TouchEvent) => {
      const t = e.touches[0];
      if (!at || !t) return;
      const [dx, dy] = [t.clientX - at.x, t.clientY - at.y];
      if (!at.sideways) {
        if (Math.hypot(dx, dy) < START) return;
        // It scrolls, or a text is being selected.
        if (Math.abs(dx) < Math.abs(dy) * 1.5 || getSelection()?.isCollapsed === false) {
          at = null;
          return;
        }
        at.sideways = true;
      }
      if (e.cancelable) e.preventDefault();
      el.style.transform = `translateX(${dx}px)`;
      show({ way: dx < 0 ? 1 : -1, far: Math.abs(dx) > el.clientWidth / 4 });
    };
    const end = (e: TouchEvent) => {
      const t = e.changedTouches[0];
      if (!at?.sideways || !t) {
        at = null;
        return;
      }
      const dx = t.clientX - at.x;
      const quick = Math.abs(dx) > 40 && Math.abs(dx) / (e.timeStamp - at.time) > 0.5;
      if (e.type === "touchend" && (quick || Math.abs(dx) > el.clientWidth / 4)) {
        drop();
        came = dx < 0 ? 1 : -1;
        go.current(came);
      } else drop(dx);
    };
    el.addEventListener("touchstart", start, { passive: true });
    el.addEventListener("touchmove", move, { passive: false });
    el.addEventListener("touchend", end);
    el.addEventListener("touchcancel", end);
    return () => {
      drop();
      el.removeEventListener("touchstart", start);
      el.removeEventListener("touchmove", move);
      el.removeEventListener("touchend", end);
      el.removeEventListener("touchcancel", end);
    };
  }, [on]);
  return pull;
}
