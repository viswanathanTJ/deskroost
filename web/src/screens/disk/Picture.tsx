// A picture that can be looked at closely: wheel, two fingers, a double click, the buttons or + - 0.

import { type KeyboardEvent, type PointerEvent, useEffect, useRef, useState } from "react";
import { Icon } from "../../ui";
import { zoomed } from "./preview";

type Point = { x: number; y: number };
const TWICE = 300;

export function Picture({ src, name, failed }: { src: string; name: string; failed(): void }) {
  const box = useRef<HTMLDivElement>(null);
  const img = useRef<HTMLImageElement>(null);
  /** Of its real size, in percent. `null`: it fits the space. */
  const [percent, setPercent] = useState<number | null>(null);
  const fingers = useRef(new Map<number, Point>());
  const tap = useRef({ time: 0, x: 0, y: 0, moved: false });

  /** What is under `at` stays there. Without it, that is the middle. */
  const zoom = (by: number | "fit" | "real", at?: Point) => {
    const [b, i] = [box.current, img.current];
    if (!b || !i?.naturalWidth) return;
    const space = b.getBoundingClientRect();
    const { x, y } = at ?? { x: space.x + b.clientWidth / 2, y: space.y + b.clientHeight / 2 };
    const old = i.getBoundingClientRect();
    if (!old.width || !old.height) return;
    const part = (n: number) => Math.min(1, Math.max(0, n));
    const [across, down] = [part((x - old.x) / old.width), part((y - old.y) / old.height)];
    const fit = Math.min(i.naturalWidth, b.clientWidth, (b.clientHeight * old.width) / old.height);
    const width = zoomed(old.width, by, fit, i.naturalWidth);
    i.style.cssText = width ? `width:${width}px;max-width:none;max-height:none` : "";
    const now = i.getBoundingClientRect();
    b.scrollLeft += now.x + across * now.width - x;
    b.scrollTop += now.y + down * now.height - y;
    setPercent(width && Math.round((width / i.naturalWidth) * 100));
  };
  const act = useRef(zoom);
  act.current = zoom;

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    // React's own listener cannot keep the browser from zooming the whole page.
    const wheel = (e: WheelEvent) => {
      if (e.shiftKey || !e.deltaY) return;
      e.preventDefault();
      const pixels = e.deltaY * (e.deltaMode ? 33 : 1);
      // Two fingers on a touchpad come as Ctrl and small steps.
      act.current(Math.exp(-Math.max(-200, Math.min(200, pixels)) * (e.ctrlKey ? 0.01 : 0.002)), { x: e.clientX, y: e.clientY });
    };
    el.addEventListener("wheel", wheel, { passive: false });
    return () => el.removeEventListener("wheel", wheel);
  }, []);

  const down = (e: PointerEvent<HTMLDivElement>) => {
    const b = e.currentTarget;
    const edge = b.getBoundingClientRect();
    // Not on a scroll bar.
    if (e.button || e.clientX - edge.x > b.clientWidth || e.clientY - edge.y > b.clientHeight) return;
    b.setPointerCapture(e.pointerId);
    fingers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (fingers.current.size > 1) tap.current.time = 0;
    tap.current.moved = fingers.current.size > 1;
  };
  const move = (e: PointerEvent<HTMLDivElement>) => {
    const b = e.currentTarget;
    const all = fingers.current;
    const was = all.get(e.pointerId);
    if (!was) return;
    const now = { x: e.clientX, y: e.clientY };
    const other = [...all].find(([id]) => id !== e.pointerId)?.[1];
    // A finger is never quite still.
    if (!other && !tap.current.moved && Math.hypot(now.x - was.x, now.y - was.y) < 5) return;
    tap.current.moved = true;
    all.set(e.pointerId, now);
    const share = other ? 0.5 : 1;
    b.scrollLeft -= (now.x - was.x) * share;
    b.scrollTop -= (now.y - was.y) * share;
    if (!other) return;
    const apart = (p: Point) => Math.max(20, Math.hypot(p.x - other.x, p.y - other.y));
    zoom(apart(now) / apart(was), { x: (now.x + other.x) / 2, y: (now.y + other.y) / 2 });
  };
  const up = (e: PointerEvent<HTMLDivElement>) => {
    if (!fingers.current.delete(e.pointerId) || tap.current.moved || e.type !== "pointerup") return;
    const last = tap.current;
    const again = e.timeStamp - last.time < TWICE && Math.hypot(e.clientX - last.x, e.clientY - last.y) < 30;
    tap.current = { time: again ? 0 : e.timeStamp, x: e.clientX, y: e.clientY, moved: false };
    if (again) zoom(percent === null ? "real" : "fit", { x: e.clientX, y: e.clientY });
  };
  const key = (e: KeyboardEvent) => {
    const by = ({ "+": 1.25, "=": 1.25, "-": 0.8, "0": "fit" } as const)[e.key];
    if (!by || e.ctrlKey || e.altKey || e.metaKey) return;
    e.preventDefault();
    e.stopPropagation();
    zoom(by);
  };

  return (
    <div className="pic" onKeyDown={key}>
      <div
        className="picbox"
        role="group"
        aria-label="Picture"
        tabIndex={0}
        ref={box}
        data-zoomed={percent === null ? undefined : ""}
        onPointerDown={down}
        onPointerMove={move}
        onPointerUp={up}
        onPointerCancel={up}
      >
        <img ref={img} src={src} alt={name} draggable={false} onError={failed} />
      </div>
      <div className="picbar" role="group" aria-label="Size of the picture">
        <button className="btn ghost icon" aria-label="Smaller" title="Smaller (-)" disabled={percent === null} onClick={() => zoom(0.8)}>
          <Icon name="zout" />
        </button>
        <button className="btn ghost num" aria-label={percent === null ? "Real size" : `${percent} %, fit again`} title={percent === null ? "Real size (double click)" : "Fit again (0, or double click)"} onClick={() => zoom(percent === null ? "real" : "fit")}>
          {percent === null ? "Fit" : `${percent}%`}
        </button>
        <button className="btn ghost icon" aria-label="Larger" title="Larger (+, or the mouse wheel)" onClick={() => zoom(1.25)}>
          <Icon name="zin" />
        </button>
      </div>
    </div>
  );
}
