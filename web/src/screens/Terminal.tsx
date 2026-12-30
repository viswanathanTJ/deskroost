import type { Terminal as Xterm } from "@xterm/xterm";
import { type CSSProperties, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import type { PaneLink } from "../hub";
import { split, zoom } from "../keys";
import { StartTerminal } from "../NewTerminal";
import type { Chat, PaneId, Size, TmuxPane, TmuxTree, TmuxWindow } from "../proto";
import {
  chatHere,
  currentPane,
  currentWindow,
  getState,
  hub,
  isNormal,
  selectPane,
  selectWindow,
  showChat,
  showPane,
  stepPane,
  currentText,
  setText,
  stepWindow,
  TERM_MAX,
  TERM_MIN,
  useApp,
  useCurrentPc,
  usePcData,
  windowsOf,
} from "../state";
import { ChatPicker } from "../ChatPicker";
import { copied } from "../CopyBox";
import { NapStrip } from "../naps";
import { markOf, duration, Icon, shortPath, StateMark, toast } from "../ui";
import { Tabs } from "../Tabs";
import { inEmptyLine } from "./claude-line";
import { closeSplit, Ending } from "./ending";
import { find } from "./find";
import { picking } from "./pick";
import { neighbour } from "./programs";
import { cellSize, createTerm, fitText, keyBytes, type Mod, type PaneTerm, themeFromPage, trustKeys, waitForPause } from "./term";

const HEAD = 32;
const HEAD_PHONE = 40;
/** Space around the text, both sides together. */
const PAD_X = 20;
const PAD_X_PHONE = 10;
const PAD_Y = 8;
/** How long a new layout may take before the text shrinks to the size the window has. */
const SETTLE = 900;
/** Text does not shrink below this by itself on a phone, the pane scrolls sideways instead. */
const MIN_PHONE = 9;
const MIN_DESK = 6;
/** A finger that rests this long selects the word under it. */
const HOLD = 420;

/**
 * The tab in view, kept in view. tmux moves its own active window and pane whenever another terminal
 * does something, and the page would follow while somebody types. When the tab or split in view goes
 * away by itself its neighbour is shown, and keys wait until the typing has paused.
 */
function useSteadyWindow(pc: string | undefined, tree: TmuxTree | null): TmuxWindow | null {
  const chosen = useApp(currentWindow);
  const focus = useApp(currentPane);
  const pinned = useApp((s) => (pc && chosen ? s.window[pc] === chosen.id && s.pane[`${pc} ${chosen.id}`] === focus : true));
  const seen = useRef<{ pc: string; tabs: string[]; window: string; panes: PaneId[]; pane: PaneId } | null>(null);
  const all = windowsOf(tree);
  const was = seen.current?.pc === pc ? seen.current : null;
  let w = chosen;
  let pane = focus;
  let lost = false;
  if (was && tree && !all.some((x) => x.id === was.window)) {
    lost = true;
    const next = neighbour(was.tabs, was.window, (id) => all.some((x) => x.id === id));
    w = all.find((x) => x.id === next) ?? chosen;
    if (w !== chosen) pane = null;
  } else if (was && w && w.id === was.window && !w.panes.some((p) => p.id === was.pane)) {
    lost = true;
    pane = neighbour(was.panes, was.pane, (id) => !!w?.panes.some((p) => p.id === id)) ?? focus;
  }
  useLayoutEffect(() => {
    if (!pc || !w) return;
    if (lost) waitForPause(() => toast("The terminal you typed in has closed. Pause for a moment, then go on here."));
    if (lost || !pinned) {
      const show = pane ?? currentPaneOf(w);
      if (w.id !== chosen?.id || !pinned) selectWindowOnce(pc, w.id);
      if (show) selectPane(show);
    }
    const now = pane ?? currentPaneOf(w);
    if (now) seen.current = { pc, tabs: all.map((x) => x.id), window: w.id, panes: w.panes.map((p) => p.id), pane: now };
  });
  return w;
}
const currentPaneOf = (w: TmuxWindow): PaneId | null => (w.panes.find((p) => p.active) ?? w.panes[0])?.id ?? null;
/** Choosing the same tab again would end the zoom. */
function selectWindowOnce(pc: string, id: string) {
  if (getState().window[pc] !== id) selectWindow(id);
}

export function Terminal() {
  const pc = useCurrentPc();
  const link = useApp((s) => s.link);
  const { tmux, chats } = usePcData();
  const w = useSteadyWindow(pc?.id, tmux);
  const here = useApp((s) => chatHere(s));
  const phone = useApp((s) => s.phone);
  return (
    <>
      <Find />
      <Tabs view="terminal" w={w} hasChat={!!w && !!here}>
        {!phone && !isNormal(w?.id) && (
          <>
            <button className="btn" aria-label="Split side by side" title="Split side by side (Ctrl+Shift+Enter)" disabled={!w} onClick={() => void split(false)}>
              <Icon name="splitr" />
            </button>
            <button className="btn" aria-label="Split below" title="Split below (Ctrl+Shift+\\)" disabled={!w} onClick={() => void split(true)}>
              <Icon name="splitd" />
            </button>
          </>
        )}
      </Tabs>
      {w && pc ? (
        <Panes key={`${pc.id} ${w.id}`} pc={pc.id} w={w} chats={chats} />
      ) : (
        pc?.online && tmux ? <StartTerminal /> : <div className="empty grow">{!pc && link === "online" ? "No PC yet. Add one in Settings." : "Loading…"}</div>
      )}
      {pc && !pc.online && link === "online" && (
        <div className="offline" role="alert">
          <div className="card">
            <div className="row c-red">
              <Icon name="warn" />
              <b>{pc.name} is not reachable</b>
            </div>
            <p className="fg2">
              {pc.last_seen ? `Last seen ${duration(Date.now() - pc.last_seen)} ago. ` : ""}
              tmux tabs keep running on that PC. DeskRoost connects again by itself.
            </p>
          </div>
        </div>
      )}
      <Ending />
    </>
  );
}

interface Place {
  pane: TmuxPane;
  style: CSSProperties;
  /** Size left for text. */
  w: number;
  h: number;
}
/** Shares the space like tmux does, so that splits have the same proportions. */
function arrange(panes: TmuxPane[], win: TmuxWindow, box: { w: number; h: number }, head: number, padX: number, alone: boolean): Place[] {
  return panes.map((pane) => {
    const [x, y, cols, rows] = alone ? [0, 0, 1, 1] : [pane.left / win.cols, pane.top / win.rows, pane.cols / win.cols, pane.rows / win.rows];
    const at = { left: Math.round(x * box.w), top: Math.round(y * box.h) };
    // tmux keeps one cell for the line between two splits; the box goes up to it.
    const width = Math.round(Math.min(1, x + cols) * box.w) - at.left;
    const height = Math.round(Math.min(1, y + rows) * box.h) - at.top;
    return { pane, style: { ...at, width, height }, w: width - padX, h: height - head - PAD_Y };
  });
}

/** The window size with which every split shown holds text of this size. */
function sizeFor(places: Place[], win: TmuxWindow, cell: { w: number; h: number }): Size | null {
  if (!places.length) return null;
  // One cell less with several splits: tmux rounds their shares.
  const spare = places.length > 1 ? 1 : 0;
  const most = (room: (p: Place) => number) => Math.floor(Math.min(...places.map(room))) - spare;
  return {
    cols: Math.min(500, Math.max(20, most((p) => (Math.floor(p.w / cell.w) * win.cols) / p.pane.cols))),
    rows: Math.min(300, Math.max(5, most((p) => (Math.floor(p.h / cell.h) * win.rows) / p.pane.rows))),
  };
}

const seesPage = () => document.visibilityState === "visible";
function usePageVisible(): boolean {
  return useSyncExternalStore((l) => {
    document.addEventListener("visibilitychange", l);
    return () => document.removeEventListener("visibilitychange", l);
  }, seesPage);
}

function Panes({ pc, w, chats }: { pc: string; w: TmuxWindow; chats: Chat[] | null }) {
  const phone = useApp((s) => s.phone);
  const max = useApp((s) => currentText(s).term);
  const font = useApp((s) => currentText(s).font);
  const fit = useApp((s) => s.look.fit);
  const visible = usePageVisible();
  const zoomed = useApp((s) => s.zoomed);
  const focus = useApp(currentPane);
  const ref = useRef<HTMLDivElement>(null);
  const [box, setBox] = useState<{ w: number; h: number } | null>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const measure = () => setBox({ w: el.clientWidth, h: el.clientHeight });
    measure();
    let timer = 0;
    const watch = new ResizeObserver(() => {
      clearTimeout(timer);
      timer = window.setTimeout(measure, 60);
    });
    watch.observe(el);
    return () => {
      clearTimeout(timer);
      watch.disconnect();
    };
  }, []);

  const active = w.panes.find((p) => p.active);
  // Zoomed in tmux: the active pane covers the others.
  const covered = w.panes.length > 1 && active?.cols === w.cols && active.rows === w.rows;
  const alone = w.panes.length === 1 || covered || zoomed || phone;
  const chosen = covered ? active : w.panes.find((p) => p.id === focus);
  const shown = alone && chosen ? [chosen] : w.panes;
  const head = w.panes.length > 1 ? (phone ? HEAD_PHONE : HEAD) : 0;
  const padX = phone ? PAD_X_PHONE : PAD_X;
  const places = box ? arrange(shown, w, box, head, padX, alone) : [];

  // The keyboard of a phone covers part of the screen for a moment. Programs would redraw everything
  // each time, so the window keeps its rows and the view moves to the cursor.
  const tall = useRef({ w: 0, h: 0 });
  if (box && (box.w !== tall.current.w || box.h > tall.current.h)) tall.current = box;
  const room = phone ? tall.current : box;
  // Not when only the size of the window changed, or its own rounding would keep it moving.
  const layout = shown.map((p) => p.id).join();
  const size = useMemo(
    () => (fit && room ? sizeFor(arrange(shown, w, room, head, padX, alone), w, cellSize(themeFromPage(font).font, max)) : null),
    [fit, room?.w, room?.h, max, font, alone, layout, head],
  );
  const wanted = visible ? size : null;
  const fits = !size || (w.cols === size.cols && w.rows === size.rows);
  const [late, setLate] = useState(false);
  useEffect(() => {
    setLate(false);
    if (fits) return;
    const timer = window.setTimeout(() => setLate(true), SETTLE);
    return () => clearTimeout(timer);
  }, [fits, size]);
  const px = useMemo(() => {
    // Do not shrink the text for the moment until tmux has followed.
    if (size && !late) return max;
    const stack = themeFromPage(font).font;
    const boxes = places.map((p) => ({ w: p.w, h: p.h, cols: p.pane.cols, rows: p.pane.rows }));
    return phone
      ? fitText(boxes, max, Math.min(max, MIN_PHONE), (n) => cellSize(stack, n))
      : fitText(boxes, max, MIN_DESK, (n) => cellSize(stack, n));
    // `places` is new every time; these are what it is made of.
  }, [box, font, w, phone, max, alone, chosen?.id, size, late]);

  return (
    <>
      <div className="panes free" ref={ref}>
        {places.map((p) => (
          <Pane
            key={p.pane.id}
            pc={pc}
            place={p}
            px={px}
            size={wanted}
            fits={fits}
            chat={chats?.find((c) => c.pane === p.pane.id) ?? null}
            focused={p.pane.id === focus || places.length === 1}
            at={w.panes.indexOf(p.pane) + 1}
            of={w.panes.length}
            zoomed={zoomed}
          />
        ))}
      </div>
      {phone && <KeyRow />}
    </>
  );
}

/** One split below a chat. Only a tab of its own (`own`) is laid out for this panel; elsewhere the text shrinks to its width. */
export function DockedPane({ pc, w, pane, own }: { pc: string; w: TmuxWindow; pane: TmuxPane; own: boolean }) {
  const phone = useApp((s) => s.phone);
  const max = useApp((s) => currentText(s).term);
  const font = useApp((s) => currentText(s).font);
  const fit = useApp((s) => s.look.fit);
  const visible = usePageVisible();
  const ref = useRef<HTMLDivElement>(null);
  const [box, setBox] = useState<{ w: number; h: number } | null>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    let timer = 0;
    const watch = new ResizeObserver(() => {
      clearTimeout(timer);
      timer = window.setTimeout(() => setBox({ w: el.clientWidth, h: el.clientHeight }), 60);
    });
    watch.observe(el);
    return () => {
      clearTimeout(timer);
      watch.disconnect();
    };
  }, []);
  const place = box && arrange([pane], w, box, 0, PAD_X, true)[0];
  const cell = (n: number) => cellSize(themeFromPage(font).font, n);
  // As above: the keyboard of a phone must not change the size.
  const tall = useRef({ w: 0, h: 0 });
  if (box && (box.w !== tall.current.w || box.h > tall.current.h)) tall.current = box;
  const room = phone ? tall.current : box;
  const size = useMemo(() => (own && fit && room ? sizeFor(arrange([pane], w, room, 0, PAD_X, true), w, cell(max)) : null), [own, fit, room?.w, room?.h, font, max]);
  const fits = !size || (w.cols === size.cols && w.rows === size.rows);
  // As above: smaller text when tmux does not follow, but not for the moment until it does.
  const [late, setLate] = useState(false);
  useEffect(() => {
    setLate(false);
    if (fits) return;
    const timer = window.setTimeout(() => setLate(true), SETTLE);
    return () => clearTimeout(timer);
  }, [fits, size]);
  // Its rows may be more than fit: the panel scrolls to the cursor.
  const px = (size && !late) || !place ? max : fitText([{ w: place.w, h: Infinity, cols: pane.cols, rows: pane.rows }], max, MIN_DESK, cell);
  return (
    <>
    <div className="panes free" ref={ref}>
      {place && (
        <Pane pc={pc} place={place} px={px} size={visible ? size : null} fits={fits} chat={null} focused={phone} at={1} of={1} zoomed={false} docked />
      )}
    </div>
    {phone && <KeyRow />}
    </>
  );
}

// The key row acts on the terminal that has focus.
let active: { term: Xterm; type(s: string): void; select(): void } | null = null;
let mods = new Map<Mod, 1 | 2>();
let modsChanged: () => void = () => {};
function useMods(): Set<Mod> {
  const used = new Set(mods.keys());
  if ([...mods.values()].includes(1)) {
    mods = new Map([...mods].filter(([, n]) => n === 2));
    modsChanged();
  }
  return used;
}

const LEFT = ["\x1b[D", "\x1bOD"];

function Pane(p: { pc: string; place: Place; px: number; size: Size | null; fits: boolean; chat: Chat | null; focused: boolean; at: number; of: number; zoomed: boolean; /** Below a chat: keeps the line with the cursor in view. */ docked?: boolean }) {
  const { pc, place, px, chat, focused } = p;
  const id: PaneId = place.pane.id;
  const phone = useApp((s) => s.phone);
  const look = useApp((s) => s.look);
  const font = useApp((s) => currentText(s).font);
  const host = useRef<HTMLDivElement>(null);
  const made = useRef<PaneTerm | null>(null);
  const linked = useRef<PaneLink | null>(null);
  const [live, setLive] = useState(false);
  const [gone, setGone] = useState(false);
  /** Choosing another chat. */
  const [choosing, setChoosing] = useState(false);
  const claude = useRef(chat);
  claude.current = chat;

  useEffect(() => {
    const el = host.current;
    if (!el) return;
    let link: PaneLink | null = null;
    const runs = () => windowsOf(getState().data[pc]?.tmux).flatMap((x) => x.panes).find((x) => x.id === id)?.command;
    const press = (data: string) => {
      // As in the user's tmux settings: Ctrl+B is Ctrl+A for a tmux at the other end of ssh.
      if (data === "\x02" && runs() === "ssh") return "\x01";
      // Claude Code lists the chats of all folders there, and moves this one to the background for it.
      if (LEFT.includes(data) && claude.current && inEmptyLine(t.term)) {
        setChoosing(true);
        return "";
      }
      return mods.size && data.length === 1 ? keyBytes(data, useMods(), false) : data;
    };
    const t = createTerm(el, px, font, () => link, press, (trouble) => (trouble ? toast(trouble, "err") : toast("Copied")), isNormal(id));
    made.current = t;
    link = hub.openPane(pc, id, {
      snapshot(cols, rows, data) {
        t.fresh();
        t.term.reset();
        t.term.resize(cols, rows);
        t.replay(data);
      },
      output: (data) => t.write(data),
      live: setLive,
      closed: () => setGone(true),
    });
    linked.current = link;
    return () => {
      link?.close();
      linked.current = null;
      t.fresh();
      t.dispose();
      if (active?.term === t.term) active = null;
      made.current = null;
    };
    // The text size is changed in place below.
  }, [pc, id]);

  useEffect(() => {
    if (!made.current) return;
    made.current.term.options.fontSize = px;
    made.current.term.options.fontFamily = themeFromPage(font).font;
  }, [px, font]);
  const { size } = p;
  // tmux sends its picture again when the size changes. A normal terminal only prints on, so its text
  // is laid out anew here, first by who changed the size.
  const { cols, rows } = place.pane;
  useEffect(() => {
    if (isNormal(id)) made.current?.term.resize(cols, rows);
  }, [cols, rows, id, pc]);
  useEffect(() => {
    linked.current?.size(size);
    if (size && isNormal(id)) made.current?.term.resize(size.cols, size.rows);
    if (!size) return;
    // Back from another terminal, which may have taken the size.
    const back = () => linked.current?.size(size);
    addEventListener("focus", back);
    return () => removeEventListener("focus", back);
  }, [size?.cols, size?.rows, pc, id]);
  useEffect(() => {
    const t = made.current?.term;
    if (!t) return;
    // The page gets its new colours in a layout effect further up, which has run by now.
    const { theme, light } = themeFromPage(font);
    t.options.theme = theme;
    t.options.minimumContrastRatio = light ? 4.5 : 1;
  }, [look.theme, look.light, look.dark]);
  useEffect(() => {
    const t = made.current?.term;
    if (!focused || !t) return;
    active = { term: t, type: (s) => t.input(s), select: () => made.current?.pick?.all() };
    // On a phone focus would open the keyboard.
    if (!phone && !document.querySelector("dialog[open]")) t.focus();
  }, [focused, phone, id, pc]);
  const { docked = false } = p;
  useEffect(() => {
    const t = made.current?.term;
    const el = host.current;
    // A phone has its own way below.
    if (!t || !el || !docked || phone) return;
    // Whoever scrolls away reads something and must not be pulled back, until the cursor is in view again or they type.
    let follow = true;
    /** Where it was left. The browser reports a scroll only with the next frame, and output may come before. */
    let at = el.scrollTop;
    const show = () => {
      const h = (t.element?.querySelector(".xterm-screen")?.clientHeight ?? 0) / t.rows;
      const y = t.buffer.active.cursorY * h;
      const seen = y >= el.scrollTop && y + h <= el.scrollTop + el.clientHeight;
      if (follow && !(seen && y + 2 * h <= el.scrollTop + el.clientHeight)) el.scrollTop = y + 2 * h - el.clientHeight;
      at = el.scrollTop;
      return seen;
    };
    const scrolled = () => {
      const was = follow;
      follow = false;
      follow = show() || (was && el.scrollHeight <= el.clientHeight);
    };
    const written = t.onWriteParsed(() => void (el.scrollTop === at ? show() : scrolled()));
    const typed = t.onData(() => {
      follow = true;
      show();
    });
    el.addEventListener("scroll", scrolled);
    return () => {
      written.dispose();
      typed.dispose();
      el.removeEventListener("scroll", scrolled);
    };
  }, [docked, phone, id, pc]);
  useTouch(host, made, phone, `${pc} ${id}`, !docked);
  usePinch(host, made, phone, `${pc} ${id}`);

  const cwd = shortPath(place.pane.cwd);
  return (
    <section
      className={`pane ${focused && p.of > 1 ? "foc" : ""} ${chat?.state ?? ""}`}
      style={place.style}
      aria-label={`Split ${p.at} of ${p.of}: ${place.pane.command} in ${cwd}`}
      onPointerDown={() => {
        trustKeys();
        // The one of the terminal screen stays as it is.
        if (!docked) selectPane(id);
      }}
      // Another terminal has the size. Whoever touches this one wants to see all of it here.
      onPointerUp={() => !p.fits && size && linked.current?.size(size)}
    >
      {p.of > 1 && (
        <div className="phead">
          {chat && <StateMark state={markOf(chat)} />}
          <span className="ell grow">
            <span className={focused ? "c-blue" : ""}>{place.pane.command}</span> {cwd}
            {chat?.state === "waiting" && <span className="c-amber"> · waiting for you</span>}
          </span>
          {p.zoomed && !phone && <span className="c-purple">ZOOM</span>}
          {phone && (
            <button className="btn" aria-label={`Split ${p.at} of ${p.of}, show the next one`} onClick={() => stepPane(1)}>
              {p.at}/{p.of} <Icon name="chevr" />
            </button>
          )}
          {!phone && (
            <button className="btn" aria-label="Zoom this split" title="Zoom this split (Ctrl+Shift+Z)" onClick={zoom}>
              <Icon name="zoom" />
            </button>
          )}
          {!phone && (
            <button
              className="btn close"
              aria-label="Close this split"
              title={`Close this split${focused ? " (Ctrl+Shift+W)" : ""}`}
              onPointerDown={(e) => e.stopPropagation()}
              onClick={() => void closeSplit(id)}
            >
              <Icon name="x" />
            </button>
          )}
        </div>
      )}
      {chat && !docked && (
        <NapStrip pc={pc} chat={chat}>
          Only its shell is here.
        </NapStrip>
      )}
      <div className="xt" ref={host} />
      {choosing && chat && (
        <ChatPicker
          here={chat.id}
          cwd={chat.cwd}
          show={(c) => (c.pane ? showPane(c.pane) : showChat(c))}
          own={() => linked.current?.type(new TextEncoder().encode(LEFT[0]))}
          onClose={() => setChoosing(false)}
        />
      )}
      {gone ? <div className="stale">This split was closed.</div> : !live && <div className="stale">Connecting…</div>}
    </section>
  );
}

/** Two fingers change the size of the text. The tab gets its new columns when they leave. */
function usePinch(host: React.RefObject<HTMLDivElement | null>, made: React.RefObject<PaneTerm | null>, on: boolean, id: string) {
  useEffect(() => {
    const el = host.current;
    const term = made.current?.term;
    if (!el || !term || !on) return;
    let from: { apart: number; px: number } | null = null;
    let px = 0;
    const note = document.createElement("div");
    note.className = "stale pinch";
    const apart = ([a, b]: TouchList) => (a && b ? Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY) : 0);
    const start = (e: TouchEvent) => {
      if (e.touches.length !== 2) return;
      px = term.options.fontSize ?? 11;
      from = { apart: Math.max(1, apart(e.touches)), px };
    };
    const move = (e: TouchEvent) => {
      if (!from) return;
      e.preventDefault();
      e.stopPropagation();
      if (e.touches.length !== 2) return;
      const next = Math.min(TERM_MAX, Math.max(TERM_MIN, Math.round(((from.px * apart(e.touches)) / from.apart) * 2) / 2));
      if (next === px) return;
      px = next;
      term.options.fontSize = px;
      const columns = Math.floor((el.clientWidth - PAD_X_PHONE) / cellSize(themeFromPage(currentText().font).font, px).w);
      note.textContent = getState().look.fit ? `${px} px · ${columns} columns` : `${px} px`;
      el.parentElement?.append(note);
    };
    const end = () => {
      if (!from) return;
      const changed = px !== from.px;
      from = null;
      note.remove();
      if (changed) setText({ term: px });
    };
    el.addEventListener("touchstart", start, { capture: true, passive: true });
    el.addEventListener("touchmove", move, { capture: true, passive: false });
    el.addEventListener("touchend", end, true);
    el.addEventListener("touchcancel", end, true);
    return () => {
      note.remove();
      el.removeEventListener("touchstart", start, true);
      el.removeEventListener("touchmove", move, true);
      el.removeEventListener("touchend", end, true);
      el.removeEventListener("touchcancel", end, true);
    };
  }, [host, made, on, id]);
}

/**
 * Phone: the pane keeps its own size, which is larger than the screen. The view follows the cursor.
 * A drag moves the view, then the scrollback; a drag sideways from the edge goes to the next tab. A finger that rests selects.
 */
function useTouch(host: React.RefObject<HTMLDivElement | null>, made: React.RefObject<PaneTerm | null>, on: boolean, id: string, /** A drag to the side goes to the next tab. */ steps: boolean) {
  useEffect(() => {
    const el = host.current;
    const pane = made.current;
    if (!el || !pane || !on) return;
    const { term } = pane;
    const pick = picking(el, term, pane.still, (text) => void copied(text));
    pane.pick = pick;
    let rests = 0;
    /** Speed of the finger in px per ms, and the glide after it. */
    let speed = 0;
    let last = 0;
    let glide = 0;
    let follow = true;
    let from: { x: number; y: number; left: number; way: "" | "x" | "y" | "pick"; rest: number } | null = null;
    const cell = () => {
      const s = term.element?.querySelector(".xterm-screen")?.getBoundingClientRect();
      return { w: (s?.width ?? 0) / term.cols || 8, h: (s?.height ?? 0) / term.rows || 16 };
    };
    const show = () => {
      if (!follow || from) return;
      const { w, h } = cell();
      const b = term.buffer.active;
      // Claude Code has its hints below the line with the cursor.
      const bottom = (Math.min(term.rows, b.cursorY + 4) + 1) * h;
      if (bottom > el.scrollTop + el.clientHeight) el.scrollTop = bottom - el.clientHeight;
      else if (b.cursorY * h < el.scrollTop) el.scrollTop = b.cursorY * h;
      const x = b.cursorX * w;
      if (x < el.clientWidth * 0.8) el.scrollLeft = 0;
      else if (x + 4 * w > el.scrollLeft + el.clientWidth) el.scrollLeft = x + 4 * w - el.clientWidth;
    };
    const written = term.onWriteParsed(show);
    const typed = term.onData(() => {
      follow = true;
      show();
    });
    // The keyboard opens.
    const size = new ResizeObserver(show);
    size.observe(el);

    const start = (e: TouchEvent) => {
      const t = e.touches[0];
      cancelAnimationFrame(glide);
      clearTimeout(rests);
      speed = 0;
      last = e.timeStamp;
      from = null;
      // Two fingers change the size of the text, and what is selected would be elsewhere.
      if (e.touches.length > 1) return pick.stop();
      if (!t || (e.target as Element).closest(".pickend")) return;
      const now = { x: t.clientX, y: t.clientY, left: el.scrollLeft, way: "" as const, rest: 0 };
      from = now;
      rests = window.setTimeout(() => {
        if (from !== now || !pick.start(now.x, now.y)) return;
        from.way = "pick";
        navigator.vibrate?.(12);
      }, HOLD);
    };
    const lines = (n: number, t: Touch) => {
      if (term.buffer.active.type === "normal" && term.modes.mouseTrackingMode === "none") {
        term.scrollLines(n);
        return;
      }
      // A full-screen program scrolls by itself: hand it a turn of the wheel. Nothing is drawn while text is selected.
      pick.stop();
      term.element?.querySelector(".xterm-screen")?.dispatchEvent(
        new WheelEvent("wheel", { deltaY: n, deltaMode: 1, clientX: t.clientX, clientY: t.clientY, bubbles: true, cancelable: true }),
      );
    };
    const move = (e: TouchEvent) => {
      const t = e.touches[0];
      if (!from || !t) return;
      const dx = t.clientX - from.x;
      if (!from.way && Math.hypot(dx, t.clientY - from.y) > 8) {
        from.way = Math.abs(dx) > Math.abs(t.clientY - from.y) ? "x" : "y";
        from.y = t.clientY;
        clearTimeout(rests);
      }
      if (!from.way) return;
      e.preventDefault();
      e.stopPropagation();
      if (from.way === "pick") return pick.extend(t.clientX, t.clientY);
      if (from.way === "x") {
        el.scrollLeft = from.left - dx;
        return;
      }
      follow = false;
      const moved = from.y - t.clientY;
      const took = Math.max(1, e.timeStamp - last);
      last = e.timeStamp;
      speed = 0.7 * (moved / took) + 0.3 * speed;
      from.y = t.clientY;
      from.rest = scroll(moved + from.rest, t);
    };
    /** Returns what is left because it is less than a line. */
    const scroll = (by: number, t: Touch): number => {
      let rest = 0;
      const b = term.buffer.active;
      // Up: the view first, then older lines. Down: back to the newest lines, then the view.
      if (by < 0 || b.viewportY >= b.baseY) {
        const before = el.scrollTop;
        el.scrollTop += by;
        if (Math.abs(by) < 1) rest = by;
        by -= el.scrollTop - before;
      }
      const { h } = cell();
      const n = Math.trunc(by / h);
      if (n) lines(n, t);
      if (Math.abs(by) >= 1) rest = by - n * h;
      return rest;
    };
    const glideOn = (t: Touch) => {
      let at = performance.now();
      let rest = 0;
      const step = (now: number) => {
        const ms = Math.min(50, now - at);
        at = now;
        rest = scroll(speed * ms + rest, t);
        speed *= 0.996 ** ms;
        if (Math.abs(speed) > 0.03) glide = requestAnimationFrame(step);
      };
      glide = requestAnimationFrame(step);
    };
    const end = (e: TouchEvent) => {
      const t = e.changedTouches[0];
      clearTimeout(rests);
      // Else it counts as a click, which opens the keyboard and presses what is there.
      if (from && (from.way === "pick" || (!from.way && pick.on))) e.preventDefault();
      if (from?.way === "pick") pick.rest();
      else if (from && !from.way) pick.stop();
      if (from?.way === "x" && t && steps) {
        const dx = t.clientX - from.x;
        const most = el.scrollWidth - el.clientWidth;
        // Only a drag that began at the edge leaves the tab.
        if (dx > 70 && from.left <= 1) stepWindow(-1);
        else if (dx < -70 && from.left >= most - 1) stepWindow(1);
      }
      // A finger that rested before it left means: stay here.
      if (from?.way === "y" && t && e.timeStamp - last < 60 && Math.abs(speed) > 0.2) glideOn(t);
      from = null;
    };
    el.addEventListener("touchstart", start, { capture: true, passive: true });
    el.addEventListener("touchmove", move, { capture: true, passive: false });
    el.addEventListener("touchend", end, { capture: true, passive: false });
    const cancelled = () => {
      clearTimeout(rests);
      if (from?.way === "pick") pick.rest();
      from = null;
    };
    el.addEventListener("touchcancel", cancelled, true);
    // The phone's own menu for a held finger.
    const menu = (e: Event) => (e.preventDefault(), e.stopPropagation());
    el.addEventListener("contextmenu", menu, true);
    return () => {
      cancelAnimationFrame(glide);
      clearTimeout(rests);
      pick.dispose();
      pane.pick = null;
      el.removeEventListener("touchcancel", cancelled, true);
      el.removeEventListener("contextmenu", menu, true);
      written.dispose();
      typed.dispose();
      size.disconnect();
      el.removeEventListener("touchstart", start, true);
      el.removeEventListener("touchmove", move, true);
      el.removeEventListener("touchend", end, true);
    };
  }, [host, made, on, id]);
}

const ROW: [string, string][] = [
  ["Esc", "Escape"],
  ["Tab", "Tab"],
  ["Ctrl", "ctrl"],
  ["Alt", "alt"],
  ["Shift", "shift"],
  ["↑", "ArrowUp"],
  ["↓", "ArrowDown"],
  ["←", "ArrowLeft"],
  ["→", "ArrowRight"],
  ["Enter", "Enter"],
  ["/", "/"],
  ["-", "-"],
  ["|", "|"],
  ["~", "~"],
  ["Home", "Home"],
  ["End", "End"],
  ["PgUp", "PageUp"],
  ["PgDn", "PageDown"],
];
const isMod = (k: string): k is Mod => k === "ctrl" || k === "alt" || k === "shift";

function KeyRow() {
  const [, draw] = useState(0);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    modsChanged = () => draw((n) => n + 1);
    const focus = () => {
      const typing = !!document.activeElement?.matches(".xterm-helper-textarea");
      document.documentElement.classList.toggle("kb", typing);
      setOpen(typing);
    };
    document.addEventListener("focusin", focus);
    document.addEventListener("focusout", focus);
    return () => {
      modsChanged = () => {};
      mods = new Map();
      document.documentElement.classList.remove("kb");
      document.removeEventListener("focusin", focus);
      document.removeEventListener("focusout", focus);
    };
  }, []);
  const tap = (key: string) => {
    if (isMod(key)) {
      const next = ((mods.get(key) ?? 0) + 1) % 3;
      mods = new Map(mods);
      if (next === 1 || next === 2) mods.set(key, next);
      else mods.delete(key);
      draw((n) => n + 1);
    } else if (active) {
      active.type(keyBytes(key, useMods(), active.term.modes.applicationCursorKeysMode));
    }
  };
  return (
    // A tap must not take the focus from the terminal, or the keyboard closes.
    <div className="keyrow" role="toolbar" aria-label="Extra keys" onPointerDown={(e) => e.preventDefault()}>
      <button
        className={`key ${open ? "on" : ""}`}
        aria-label="Show or hide the keyboard"
        onClick={() => (open ? active?.term.blur() : active?.term.focus())}
      >
        <Icon name="kbd" />
      </button>
      <button className="key" aria-label="Select text to copy" title="Select text. You can also hold a word" onClick={() => active?.select()}>
        <Icon name="copy" />
      </button>
      {ROW.map(([label, key]) => (
        <button
          key={key}
          className={`key ${isMod(key) && mods.get(key) === 2 ? "lock" : ""}`}
          aria-pressed={isMod(key) ? mods.has(key) : undefined}
          title={isMod(key) ? "Tap: next key only. Tap twice: stay on." : undefined}
          onClick={() => tap(key)}
        >
          {label}
        </button>
      ))}
    </div>
  );
}

/** Opened with Ctrl+F. Enter goes up, to what is older. */
function Find() {
  // Counts up, so that the key works again while it is open.
  const [open, setOpen] = useState(0);
  const [text, setText] = useState("");
  const [at, setAt] = useState<{ n: number; of: number }>({ n: 0, of: 0 });
  const field = useRef<HTMLInputElement>(null);
  const place = useRef(0);
  useEffect(() => {
    const show = () => setOpen((n) => n + 1);
    addEventListener("deskroost-find", show);
    return () => removeEventListener("deskroost-find", show);
  }, []);
  useEffect(() => {
    field.current?.focus();
    field.current?.select();
  }, [open]);
  // Counted from the newest, so that new output does not move the place.
  const go = (wanted: string, n: number) => {
    const term = active?.term;
    if (!term) return;
    const hits = find(term.buffer.active, wanted, term.cols);
    const next = hits.length ? (n + hits.length) % hits.length : 0;
    const hit = hits[hits.length - 1 - next];
    place.current = next;
    setAt({ n: hits.length ? hits.length - next : 0, of: hits.length });
    if (!hit) return term.clearSelection();
    term.select(hit.col, hit.row, hit.length);
    term.scrollToLine(Math.max(0, hit.row - Math.floor(term.rows / 2)));
  };
  const close = () => {
    setOpen(0);
    active?.term.clearSelection();
    active?.term.focus();
  };
  if (!open) return null;
  return (
    <div className="find" role="search">
      <input
        ref={field}
        value={text}
        placeholder="Find in this terminal"
        aria-label="Find in this terminal"
        onChange={(e) => {
          setText(e.target.value);
          go(e.target.value, 0);
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter" || e.key === "ArrowUp" || e.key === "ArrowDown") {
            e.preventDefault();
            go(text, place.current + (e.key === "ArrowDown" || (e.key === "Enter" && e.shiftKey) ? -1 : 1));
          } else if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            close();
          }
        }}
      />
      <span className="mut num" role="status">
        {text ? `${at.n}/${at.of}` : ""}
      </span>
      <button className="btn ghost icon" aria-label="Older" title="Older (Enter)" onClick={() => go(text, place.current + 1)}>
        <Icon name="up" />
      </button>
      <button className="btn ghost icon" aria-label="Newer" title="Newer (Shift+Enter)" onClick={() => go(text, place.current - 1)}>
        <Icon name="down" />
      </button>
      <button className="btn ghost icon" aria-label="Close" title="Close (Esc)" onClick={close}>
        <Icon name="x" />
      </button>
    </div>
  );
}
