// The desktop of the current PC, seen and controlled.

import { useEffect, useRef, useState } from "react";
import type { PaneLink } from "../hub";
import { type About, code, Player, type Quality, type Say, typed } from "../remote";
import { follow, gain, hold, inView } from "../pad";
import { send } from "../powerParts";
import { hub, useApp, useCurrentPc } from "../state";
import { Dialog, DialogHead, Icon, Segments, Switch, toast } from "../ui";

const QUALITY: [Quality, string][] = [
  ["sharp", "Sharp"],
  ["normal", "Normal"],
  ["light", "Light"],
];
const kept = (): Quality => {
  const q = localStorage.getItem("deskroost.remote");
  return QUALITY.find(([x]) => x === q)?.[0] ?? "normal";
};
/** What a finger on a phone does: push the pointer, or click where it touches. */
type Finger = "pad" | "touch";
const FINGER: [Finger, string][] = [
  ["pad", "Touchpad"],
  ["touch", "Touch"],
];
const keptFinger = (): Finger => (localStorage.getItem("deskroost.finger") === "touch" ? "touch" : "pad");
/** Connected until the user ends it, also while another screen of DeskRoost is open. */
const wanted = new Map<string, string>();

export function Remote() {
  const pc = useCurrentPc();
  const [, again] = useState(0);
  if (!pc) return null;
  const screen = wanted.get(pc.id);
  const set = (to: string | null) => {
    if (to === null) wanted.delete(pc.id);
    else wanted.set(pc.id, to);
    again((n) => n + 1);
  };
  if (screen === undefined || !pc.online) return <Start name={pc.name} online={pc.online} go={() => set("")} />;
  return <Live key={`${pc.id} ${screen}`} pc={pc.id} name={pc.name} screen={screen} pick={set} />;
}

function Start({ name, online, go }: { name: string; online: boolean; go(): void }) {
  const [quality, setQuality] = useState(kept);
  const able = "VideoDecoder" in window;
  return (
    <div className="scr">
      <div className="shead only-d">
        <h1>Remote desktop</h1>
      </div>
      <div className="rdstart">
        <div className="panel">
          <h2>See and control the screen of {name}</h2>
          <p className="mut">Mouse, keyboard and copied text work as if you sat there. Sound is not sent.</p>
          <div className="row">
            <Segments
              label="Quality"
              value={quality}
              options={QUALITY}
              onChange={(q) => {
                localStorage.setItem("deskroost.remote", q);
                setQuality(q);
              }}
            />
          </div>
          <p className="hint">
            {quality === "sharp" ? "Full size, 60 pictures a second. For Wi-Fi or cable at home." : quality === "normal" ? "30 pictures a second. Good for most connections." : "Smaller picture, little data. For mobile internet."}
          </p>
          {!able && <p className="note warn">This browser cannot show the video. Use Chrome or Brave with the https address.</p>}
          {!online && <p className="note warn">{name} is offline.</p>}
          <div>
            <button className="btn pri" disabled={!able || !online} onClick={go}>
              <Icon name="monitor" /> Connect
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

/** As crates/screen says it. */
const BLANK = "the screen of this PC is blank";
const LEAVE = "Ctrl+Shift+Esc";
/** A phone keyboard only reports what changed in a field, so there is always something to erase. */
const FILL = "    ";
const HIDDEN_FOR = 5_000;
const LONG_PRESS = 450;
const MOVED = 8;
const COMBOS: [string, string[]][] = [
  ["Super", ["MetaLeft"]],
  ["Alt+Tab", ["AltLeft", "Tab"]],
  ["Alt+F4", ["AltLeft", "F4"]],
  ["Ctrl+Alt+T", ["ControlLeft", "AltLeft", "KeyT"]],
  ["Ctrl+Alt+Del", ["ControlLeft", "AltLeft", "Delete"]],
  ["Super+L", ["MetaLeft", "KeyL"]],
  ["Print", ["PrintScreen"]],
];
const PHONE_KEYS: [string, string][] = [
  ["Esc", "Escape"],
  ["Tab", "Tab"],
  ["Ctrl", "ControlLeft"],
  ["Alt", "AltLeft"],
  ["Super", "MetaLeft"],
  ["←", "ArrowLeft"],
  ["↓", "ArrowDown"],
  ["↑", "ArrowUp"],
  ["→", "ArrowRight"],
  ["Enter", "Enter"],
];
const STICKY = new Set(["ControlLeft", "AltLeft", "MetaLeft"]);

function Live(p: { pc: string; name: string; screen: string; pick(screen: string | null): void }) {
  const phone = useApp((s) => s.phone);
  const [about, setAbout] = useState<About | null>(null);
  const [live, setLive] = useState(false);
  const [trouble, setTrouble] = useState<string | null>(null);
  const blank = !live && trouble === BLANK;
  const [turning, setTurning] = useState(false);
  /** The picture comes by itself: opening it is tried every second. */
  const turnOn = async () => {
    setTurning(true);
    if (await send({ do: "screen", on: true })) setTrouble(null);
    setTurning(false);
  };
  const [quality, setQuality] = useState(kept);
  const [only, setOnly] = useState(false);
  const [how, setHow] = useState(keptFinger);
  const pad = phone && !only && how === "pad";
  const [fit, setFit] = useState(true);
  const [focus, setFocus] = useState(false);
  const [more, setMore] = useState<HTMLElement | null>(null);
  const [held, setHeld] = useState<string[]>([]);
  const canvas = useRef<HTMLCanvasElement>(null);
  const view = useRef<HTMLDivElement>(null);
  const keys = useRef<HTMLTextAreaElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const link = useRef<PaneLink | null>(null);
  const [zoom, setZoom] = useState({ by: 1, x: 0, y: 0 });
  const [room, setRoom] = useState({ w: 0, h: 0 });

  const say = (...all: Say[]) => link.current?.type(new TextEncoder().encode(JSON.stringify(all)));
  const act = (...all: Say[]) => {
    if (!only) say(...all);
  };
  const press = (names: string[]) =>
    act(
      ...names.map((n): Say => ({ t: "key", code: code(n), down: true })),
      ...names.toReversed().map((n): Say => ({ t: "key", code: code(n), down: false })),
    );

  // ---- the picture
  useEffect(() => {
    if (!canvas.current) return;
    let broken = 0;
    const player = new Player(canvas.current, {
      about(a) {
        setAbout(a);
        setTrouble(null);
      },
      seen: (n) => say({ t: "seen", n }),
      copied: (text) => void navigator.clipboard?.writeText(text).catch(() => {}),
      broken(why) {
        if (++broken > 5) setTrouble(`This browser cannot show the video: ${why}`);
        else link.current?.resync();
      },
    });
    const open = () => {
      link.current = hub.openPane(p.pc, `screen:${p.screen}`, {
        snapshot: (_w, _h, data) => player.snapshot(data),
        output: (data) => player.output(data),
        live: setLive,
        trouble: setTrouble,
        closed: () => setTrouble(`DeskRoost on ${p.name} is too old for this. Update it there first.`),
      });
      say({ t: "quality", to: kept() });
    };
    open();
    // No picture is made for a page nobody sees.
    let timer = 0;
    const seen = () => {
      clearTimeout(timer);
      if (document.visibilityState === "visible") {
        if (!link.current) open();
      } else {
        timer = window.setTimeout(() => {
          link.current?.close();
          link.current = null;
        }, HIDDEN_FOR);
      }
    };
    document.addEventListener("visibilitychange", seen);
    return () => {
      document.removeEventListener("visibilitychange", seen);
      clearTimeout(timer);
      link.current?.close();
      link.current = null;
      player.close();
    };
  }, [p.pc, p.screen, p.name]);
  // The PC starts each picture with its own default.
  useEffect(() => {
    if (live) say({ t: "quality", to: quality });
  }, [live, quality]);

  useEffect(() => {
    if (!view.current) return;
    const o = new ResizeObserver(([e]) => {
      if (!e) return;
      const { width: w, height: h } = e.contentRect;
      setRoom((was) => {
        // A phone was turned. Its keyboard changes only the height.
        if (was.w !== w) setZoom({ by: 1, x: 0, y: 0 });
        return { w, h };
      });
    });
    o.observe(view.current);
    return () => o.disconnect();
  }, []);
  const now = about?.screens.find((s) => s.id === about.screen);
  const [w, h] = [now?.width ?? 16, now?.height ?? 9];
  const whole = Math.min(room.w / w, room.h / h) || 0;
  const scale = (fit || phone ? whole : 1 / devicePixelRatio) * zoom.by;
  const size = { width: w * scale, height: h * scale };

  // ---- keys
  const down = useRef(new Set<string>());
  const field = useRef(FILL);
  const release = () => {
    const all = [...down.current].map((n): Say => ({ t: "key", code: code(n), down: false }));
    down.current.clear();
    if (all.length) say(...all);
  };
  const key = (e: React.KeyboardEvent) => {
    const n = e.nativeEvent;
    const isDown = e.type === "keydown";
    e.stopPropagation();
    if (isDown && n.code === "Escape" && n.ctrlKey && n.shiftKey) {
      e.preventDefault();
      if (document.fullscreenElement) void document.exitFullscreen();
      keys.current?.blur();
      return;
    }
    // A phone keyboard: the field below tells what was typed.
    if (n.isComposing || !code(n.code)) return;
    if (!isDown) {
      e.preventDefault();
      if (down.current.delete(n.code)) act({ t: "key", code: code(n.code), down: false });
      return;
    }
    const paste = (n.code === "KeyV" && n.ctrlKey && !n.altKey) || (n.code === "Insert" && n.shiftKey);
    if (paste && !only) {
      // The browser hands over the copied text only through its own paste.
      if (!n.repeat) pasting.current = { name: n.code, timer: window.setTimeout(() => pasted(null), 80) };
      return;
    }
    e.preventDefault();
    if (n.repeat) return;
    down.current.add(n.code);
    act({ t: "key", code: code(n.code), down: true });
  };
  const pasting = useRef<{ name: string; timer: number } | null>(null);
  const pasted = (text: string | null) => {
    const was = pasting.current;
    pasting.current = null;
    clearTimeout(was?.timer);
    if (text) act({ t: "clip", text });
    press(was ? [was.name] : ["ControlLeft", "KeyV"]);
  };
  const input = (e: React.FormEvent<HTMLTextAreaElement>) => {
    const el = e.currentTarget;
    const { erase, text } = typed(field.current, el.value);
    field.current = el.value;
    const erased = Array.from({ length: erase }, (): Say[] => [
      { t: "key", code: code("Backspace"), down: true },
      { t: "key", code: code("Backspace"), down: false },
    ]).flat();
    act(...erased, ...(text ? [{ t: "text", text } as Say] : []));
    if (held.length && text) unstick();
    if (!(e.nativeEvent as InputEvent).isComposing && (el.value.length > 60 || el.value.length < FILL.length)) refill(el);
  };
  /** The caret stays behind the text, so that a phone keyboard has something to erase. */
  const refill = (el: HTMLTextAreaElement) => {
    el.value = field.current = FILL;
    el.setSelectionRange(FILL.length, FILL.length);
  };
  const unstick = () => {
    act(...held.map((n): Say => ({ t: "key", code: code(n), down: false })));
    setHeld([]);
  };
  const row = (n: string) => {
    if (!STICKY.has(n)) {
      press([n]);
      if (held.length) unstick();
    } else {
      const on = held.includes(n);
      act({ t: "key", code: code(n), down: !on });
      setHeld(on ? held.filter((x) => x !== n) : [...held, n]);
    }
  };

  // ---- pointer
  const place = useRef<Say | null>(null);
  const at = (e: { clientX: number; clientY: number }): Say => {
    const r = canvas.current?.getBoundingClientRect();
    return r ? { t: "move", x: (e.clientX - r.left) / r.width, y: (e.clientY - r.top) / r.height } : { t: "move", x: 0, y: 0 };
  };
  const soon = (to: Say) => {
    if (!place.current) {
      requestAnimationFrame(() => {
        if (place.current) act(place.current);
        place.current = null;
      });
    }
    place.current = to;
  };
  const move = (e: { clientX: number; clientY: number }) => soon(at(e));
  const button = (e: { clientX: number; clientY: number }, b: number, isDown: boolean) => {
    place.current = null;
    act(at(e), { t: "button", button: b, down: isDown });
  };
  const click = (e: { clientX: number; clientY: number }, b: number) => {
    button(e, b, true);
    button(e, b, false);
  };
  const fingers = useRef(new Map<number, { x: number; y: number }>());
  const touch = useRef({ x: 0, y: 0, moved: false, long: 0, held: false, drag: false, two: false });
  const zoomTo = (by: number, dx: number, dy: number, mid?: { x: number; y: number }) =>
    setZoom((z) => {
      const next = Math.min(6, Math.max(1, by * z.by));
      const v = view.current?.getBoundingClientRect();
      const [cx, cy] = mid && v ? [mid.x - v.left - v.width / 2, mid.y - v.top - v.height / 2] : [0, 0];
      const k = next / z.by;
      const s = whole * next;
      return { by: next, x: hold(cx - (cx - z.x) * k + dx, w * s, room.w), y: hold(cy - (cy - z.y) * k + dy, h * s, room.h) };
    });

  // ---- a phone as a touchpad
  const spot = useRef({ x: 0.5, y: 0.5 });
  const arrow = useRef<HTMLSpanElement>(null);
  const put = (x: number, y: number) => {
    spot.current = { x: Math.min(1, Math.max(0, x)), y: Math.min(1, Math.max(0, y)) };
    // Drawn here, so it does not wait for the picture of the PC.
    arrow.current?.style.setProperty("left", `${spot.current.x * 100}%`);
    arrow.current?.style.setProperty("top", `${spot.current.y * 100}%`);
  };
  const here = (): Say => ({ t: "move", ...spot.current });
  const hit = (b: number, isDown: boolean) => {
    place.current = null;
    act(here(), { t: "button", button: b, down: isDown });
  };
  const tap = (b: number) => {
    hit(b, true);
    hit(b, false);
  };
  const push = (dx: number, dy: number) => {
    put(spot.current.x + dx / size.width, spot.current.y + dy / size.height);
    soon(here());
    setZoom((z) => {
      const s = whole * z.by;
      const [x, y] = [follow(z.x, spot.current.x, w * s, room.w), follow(z.y, spot.current.y, h * s, room.h)];
      return x === z.x && y === z.y ? z : { by: z.by, x, y };
    });
  };
  const closer = () => {
    if (zoom.by > 1) return setZoom({ by: 1, x: 0, y: 0 });
    // As high as the space, and at least twice as large.
    const by = Math.min(6, Math.max(2, room.h / (h * whole)));
    const s = whole * by;
    setZoom({ by, x: hold((0.5 - spot.current.x) * w * s, w * s, room.w), y: hold((0.5 - spot.current.y) * h * s, h * s, room.h) });
  };
  const hand = useRef({ x: 0, y: 0, time: 0, moved: false, long: 0, held: false, drag: false, most: 0, does: null as "scroll" | "zoom" | null, far: 0, mid: { x: 0, y: 0 } });
  const onPad = (e: React.PointerEvent) => {
    const g = hand.current;
    const all = fingers.current;
    const now = { x: e.clientX, y: e.clientY };
    const before = all.get(e.pointerId);
    const other = () => [...all].find(([id]) => id !== e.pointerId)?.[1] ?? now;
    const far = (a: { x: number; y: number }, b: { x: number; y: number }) => Math.hypot(a.x - b.x, a.y - b.y) || 1;
    if (e.type === "pointerdown") {
      all.set(e.pointerId, now);
      clearTimeout(g.long);
      if (all.size === 1) {
        Object.assign(g, { ...now, time: e.timeStamp, moved: false, held: false, drag: false, most: 1, does: null });
        put(inView(spot.current.x, zoom.x, size.width, room.w), inView(spot.current.y, zoom.y, size.height, room.h));
        g.long = window.setTimeout(() => {
          g.held = true;
          navigator.vibrate?.(15);
        }, LONG_PRESS);
      } else {
        const o = other();
        Object.assign(g, { most: Math.max(g.most, all.size), does: null, far: far(now, o), mid: { x: (now.x + o.x) / 2, y: (now.y + o.y) / 2 } });
      }
      return;
    }
    if (!before) return;
    if (e.type === "pointermove") {
      if (all.size === 1 && !g.moved && far(now, g) < MOVED) return;
      all.set(e.pointerId, now);
      const [dx, dy] = [now.x - before.x, now.y - before.y];
      if (all.size > 1) {
        const o = other();
        const mid = { x: (now.x + o.x) / 2, y: (now.y + o.y) / 2 };
        // The first clear movement decides, so that scrolling does not zoom a little too.
        g.does ??= Math.abs(far(now, o) - g.far) > 24 ? "zoom" : far(mid, g.mid) > 10 ? "scroll" : null;
        if (!g.does) return;
        g.moved = true;
        if (g.does === "zoom") zoomTo(far(now, o) / far(before, o), dx / 2, dy / 2, mid);
        else act(here(), { t: "wheel", x: -dx / 6, y: -dy / 6 });
        return;
      }
      clearTimeout(g.long);
      // One of two fingers was lifted. The other one is not pointing.
      if (g.most > 1) return;
      if (g.held && !g.drag && !pressed.current) {
        g.drag = true;
        hit(0, true);
      }
      const by = gain(Math.hypot(dx, dy) / Math.max(1, e.timeStamp - (g.moved ? g.time : e.timeStamp - 16)));
      Object.assign(g, { moved: true, time: e.timeStamp });
      push(dx * by, dy * by);
      return;
    }
    clearTimeout(g.long);
    all.delete(e.pointerId);
    if (all.size) return;
    if (g.drag) hit(0, false);
    else if (e.type === "pointerup" && !g.moved && !pressed.current) tap(g.held || g.most > 1 ? 2 : 0);
    g.drag = false;
  };
  const strip = useRef<number | null>(null);
  /** A mouse button is kept pressed below, so a finger on the pad only moves. */
  const pressed = useRef(false);
  const mouse = (b: number, name: string) => (
    <button
      className="btn"
      onPointerDown={(e) => {
        e.preventDefault();
        e.currentTarget.setPointerCapture(e.pointerId);
        navigator.vibrate?.(8);
        pressed.current = true;
        hit(b, true);
      }}
      // Comes after the finger was lifted, and also when the phone took the touch away.
      onLostPointerCapture={() => {
        pressed.current = false;
        hit(b, false);
      }}
      onContextMenu={(e) => e.preventDefault()}
      // From a keyboard or a screen reader, without a pointer.
      onClick={(e) => e.detail === 0 && tap(b)}
    >
      {name}
    </button>
  );
  const finger = (e: React.PointerEvent) => {
    const t = touch.current;
    const all = fingers.current;
    const spot = { x: e.clientX, y: e.clientY };
    if (e.type === "pointerdown") {
      all.set(e.pointerId, spot);
      clearTimeout(t.long);
      if (all.size === 1) {
        Object.assign(t, { ...spot, moved: false, held: false, drag: false, two: false });
        t.long = window.setTimeout(() => {
          t.held = true;
          navigator.vibrate?.(15);
        }, LONG_PRESS);
      } else t.two = true;
      return;
    }
    const before = all.get(e.pointerId);
    if (!before) return;
    if (e.type === "pointermove") {
      const [dx, dy] = [spot.x - before.x, spot.y - before.y];
      if (all.size === 1 && !t.moved && Math.hypot(spot.x - t.x, spot.y - t.y) < MOVED) return;
      if (all.size >= 2) {
        const other = [...all].find(([id]) => id !== e.pointerId)?.[1] ?? spot;
        const far = (q: { x: number; y: number }) => Math.hypot(q.x - other.x, q.y - other.y) || 1;
        const by = far(spot) / far(before);
        all.set(e.pointerId, spot);
        if (Math.abs(by - 1) > 0.02 || Math.hypot(dx, dy) > 3) t.moved = true;
        zoomTo(by, dx / 2, dy / 2, { x: (spot.x + other.x) / 2, y: (spot.y + other.y) / 2 });
        return;
      }
      clearTimeout(t.long);
      all.set(e.pointerId, spot);
      if (t.two) return;
      if (t.held) {
        if (!t.drag) button({ clientX: t.x, clientY: t.y }, 0, true);
        t.drag = true;
        move(e);
      } else if (zoom.by > 1) zoomTo(1, dx, dy);
      else act(...(t.moved ? [] : [at({ clientX: t.x, clientY: t.y })]), { t: "wheel", x: -dx / 3, y: -dy / 3 });
      t.moved = true;
      return;
    }
    clearTimeout(t.long);
    all.delete(e.pointerId);
    if (t.drag) button(e, 0, false);
    else if (e.type === "pointerup" && !t.moved && all.size === 0) click(t.two ? { clientX: t.x, clientY: t.y } : e, t.two || t.held ? 2 : 0);
    if (all.size === 0) t.drag = false;
  };
  const pointer = (e: React.PointerEvent) => {
    // The whole space is the touchpad, also beside the picture.
    if ((e.target as Element).closest(".rdover")) return;
    if (pad && e.pointerType === "touch") {
      if (e.type === "pointerdown") e.currentTarget.setPointerCapture(e.pointerId);
      return onPad(e);
    }
    if (e.target !== canvas.current && !e.currentTarget.hasPointerCapture(e.pointerId)) return;
    if (e.pointerType === "touch") {
      if (e.type === "pointerdown") e.currentTarget.setPointerCapture(e.pointerId);
      return finger(e);
    }
    if (e.type === "pointermove") return move(e);
    if (e.type === "pointerdown") {
      e.preventDefault();
      keys.current?.focus({ preventScroll: true });
      e.currentTarget.setPointerCapture(e.pointerId);
    }
    button(e, e.button, e.type === "pointerdown");
  };
  // React listens for the wheel without the right to stop the page from scrolling.
  const wheel = useRef<(e: WheelEvent) => void>(() => {});
  wheel.current = (e) => {
    if (only) return;
    e.preventDefault();
    const unit = e.deltaMode === 1 ? 3.3 : e.deltaMode === 2 ? 40 : 1 / 12;
    act({ t: "wheel", x: e.deltaX * unit, y: e.deltaY * unit });
  };
  useEffect(() => {
    const el = canvas.current;
    const on = (e: WheelEvent) => wheel.current(e);
    el?.addEventListener("wheel", on, { passive: false });
    return () => el?.removeEventListener("wheel", on);
  }, []);

  const full = async () => {
    if (document.fullscreenElement) return document.exitFullscreen();
    await root.current?.requestFullscreen();
    // Keys that the browser or the desktop would take, such as Ctrl+W and Super.
    await (navigator as { keyboard?: { lock?(): Promise<void> } }).keyboard?.lock?.().catch(() => {});
    if (phone) return void (screen.orientation as { lock?(to: string): Promise<void> }).lock?.("landscape").catch(() => {});
    keys.current?.focus({ preventScroll: true });
  };
  const choose = (q: Quality) => {
    localStorage.setItem("deskroost.remote", q);
    setQuality(q);
  };
  const end = (
    <button className="btn dan" onClick={() => p.pick(null)}>
      <Icon name="x" /> {phone ? "End" : "Disconnect"}
    </button>
  );

  return (
    <div className="scr rd" ref={root}>
      <div className="rdbar">
        {!phone && <b>{p.name}</b>}
        {about && about.screens.length > 1 && (
          <Segments
            label="Screen"
            value={about.screen}
            options={about.screens.map((s, i) => [s.id, `Screen ${i + 1}`])}
            onChange={(id) => p.pick(id)}
          />
        )}
        {!phone && <Segments label="Quality" value={quality} options={QUALITY} onChange={choose} />}
        {!phone && (
          <Segments
            label="Size"
            value={fit ? "fit" : "real"}
            options={[
              ["fit", "Fit"],
              ["real", "100%"],
            ]}
            onChange={(v) => setFit(v === "fit")}
          />
        )}
        <button className="btn" aria-haspopup="dialog" onClick={(e) => setMore(e.currentTarget)}>
          <Icon name="kbd" /> {phone ? "Options" : "Keys"}
        </button>
        <span className="grow" />
        {phone && (
          <button className="btn icon" aria-label={zoom.by > 1 ? "Show the whole screen" : "Zoom in at the pointer"} aria-pressed={zoom.by > 1} onClick={closer}>
            <Icon name="zoom" />
          </button>
        )}
        {!phone && !only && <span className="mut rdhint">{focus ? <>Keys go to {p.name}. <kbd>{LEAVE}</kbd> gives them back</> : "Click the picture to type there"}</span>}
        <button className="btn icon" aria-label="Full screen" title="Full screen. Here Ctrl+W and Super reach the other PC too" onClick={() => void full()}>
          <Icon name="full" />
        </button>
        {end}
      </div>
      <div
        className={`rdview ${fit || phone ? "" : "real"}`}
        ref={view}
        onPointerDown={pointer}
        onPointerMove={pointer}
        onPointerUp={pointer}
        onPointerCancel={pointer}
        onContextMenu={(e) => e.preventDefault()}
      >
        <div className="rdpic" style={{ ...size, transform: phone ? `translate(calc(-50% + ${zoom.x}px),calc(-50% + ${zoom.y}px))` : undefined }}>
          <canvas ref={canvas} className={only ? "" : "act"} />
          {pad && (
            <span className="rdarrow" ref={arrow} style={{ left: `${spot.current.x * 100}%`, top: `${spot.current.y * 100}%` }} aria-hidden>
              <svg viewBox="0 0 16 22" width="16" height="22">
                <path d="M1 1v17l4.4-4 2.8 6.6 3-1.3-2.8-6.4H15z" />
              </svg>
            </span>
          )}
        </div>
        <textarea
          ref={keys}
          className="rdkeys"
          aria-label={`Keyboard of ${p.name}`}
          defaultValue={FILL}
          autoCapitalize="off"
          autoComplete="off"
          autoCorrect="off"
          spellCheck={false}
          onKeyDown={key}
          onKeyUp={key}
          onInput={input}
          onPaste={(e) => {
            e.preventDefault();
            pasted(e.clipboardData.getData("text/plain"));
          }}
          onFocus={(e) => {
            refill(e.currentTarget);
            setFocus(true);
          }}
          onBlur={() => {
            setFocus(false);
            release();
          }}
        />
        {(trouble || !live) && (
          <div className="rdover" role="status">
            <div className="card">
              {blank ? (
                <>
                  <b>The screen of {p.name} is blank</b>
                  <p className="mut">Turn it on to go on? People near it will see the desktop.</p>
                  <button className="btn pri" autoFocus disabled={turning} onClick={() => void turnOn()}>
                    <Icon name="monitor" /> {turning ? "Turning on…" : "Turn on and connect"}
                  </button>
                </>
              ) : (
                <>
                  <b>{trouble ? "No picture" : `Connecting to ${p.name}…`}</b>
                  {trouble && <p className="mut">{trouble}</p>}
                </>
              )}
              {end}
            </div>
          </div>
        )}
      </div>
      {pad && (
        <div className="rdmouse" role="group" aria-label="Mouse">
          {mouse(0, "Left")}
          <div
            className="rdscroll"
            aria-hidden
            onPointerDown={(e) => {
              e.currentTarget.setPointerCapture(e.pointerId);
              strip.current = e.clientY;
            }}
            onPointerMove={(e) => {
              if (strip.current === null) return;
              act(here(), { t: "wheel", x: 0, y: (strip.current - e.clientY) / 2 });
              strip.current = e.clientY;
            }}
            onLostPointerCapture={() => (strip.current = null)}
          >
            Scroll
          </div>
          {mouse(2, "Right")}
        </div>
      )}
      {phone && (
        <div className="rdkeyrow">
          <button className="btn" aria-label="Keyboard" onPointerDown={(e) => e.preventDefault()} onClick={() => (focus ? keys.current?.blur() : keys.current?.focus())}>
            <Icon name="kbd" />
          </button>
          {PHONE_KEYS.map(([label, n]) => (
            <button key={n} className={`btn ${held.includes(n) ? "on" : ""}`} aria-pressed={STICKY.has(n) ? held.includes(n) : undefined} onPointerDown={(e) => e.preventDefault()} onClick={() => row(n)}>
              {label}
            </button>
          ))}
        </div>
      )}
      {more && (
        <Dialog label="Keys and options" anchor={more} onClose={() => setMore(null)}>
          <DialogHead title="Keys and options" onClose={() => setMore(null)} />
          <div className="db rdmore">
            {phone && <Segments label="Quality" value={quality} options={QUALITY} onChange={choose} />}
            {phone && (
              <Segments
                label="What a finger does"
                value={how}
                options={FINGER}
                onChange={(to) => {
                  localStorage.setItem("deskroost.finger", to);
                  setHow(to);
                }}
              />
            )}
            <div className="combos">
              {COMBOS.map(([label, all]) => (
                <button key={label} className="btn" disabled={only} onClick={() => press(all)}>
                  {label}
                </button>
              ))}
            </div>
            <button
              className="btn"
              disabled={only}
              onClick={() =>
                navigator.clipboard.readText().then(
                  (text) => {
                    act({ t: "clip", text });
                    press(["ControlLeft", "KeyV"]);
                    setMore(null);
                  },
                  () => toast("The browser did not allow reading the clipboard"),
                )
              }
            >
              <Icon name="clip" /> Paste my copied text there
            </button>
            <div className="setrow">
              <span className="two">
                <span>View only</span>
                <small>Mouse and keys do nothing on {p.name}.</small>
              </span>
              <Switch label="View only" on={only} onChange={(on) => { release(); setOnly(on); }} />
            </div>
            {phone && (
              <p className="hint">
                {how === "pad"
                  ? "Slide to push the pointer, tap to click there. To drag, keep Left pressed and slide with another finger, or hold and then slide. Two fingers: tap for the right button, slide to scroll, pinch to zoom."
                  : "Tap clicks where you touch. Hold, then let go for the right button, or move to drag. Slide to scroll. Two fingers zoom."}
              </p>
            )}
          </div>
        </Dialog>
      )}
    </div>
  );
}
