// Small parts every screen uses.

import { type ReactNode, useEffect, useRef, useSyncExternalStore } from "react";
import { ICONS } from "./icons";
import { type Chat, type ChatState, type PcInfo } from "./proto";
import { getState } from "./state";

export function Icon({ name, className = "" }: { name: string; className?: string }) {
  return (
    <svg
      className={`ic ${className}`}
      viewBox="0 0 24 24"
      aria-hidden="true"
      // Fixed text from icons.ts.
      dangerouslySetInnerHTML={{ __html: ICONS[name] ?? "" }}
    />
  );
}

export type Mark = "background" | "asleep" | "waking" | ChatState | "ok" | "off";
export const MARK_TEXT: Record<Mark, string> = {
  running: "running",
  waiting: "waiting for you",
  idle: "idle",
  background: "finished, background commands still run",
  asleep: "asleep",
  waking: "waking up",
  unknown: "status unknown",
  ok: "online",
  off: "offline",
};
/** What is drawn for a chat. */
export const markOf = (c: Pick<Chat, "state" | "background" | "sleep">): Mark =>
  c.sleep && c.sleep.state !== "awake" ? c.sleep.state : c.state === "idle" && c.background ? "background" : c.state;
/** State as shape and colour, with hidden text. */
export function StateMark({ state, label = true }: { state: Mark; label?: boolean }) {
  return (
    <span className={`st ${state === "unknown" ? "idle" : state}`}>
      <svg viewBox="0 0 16 16" aria-hidden="true">
        {state === "running" && (
          <>
            <circle cx="8" cy="8" r="5.5" className="trk" />
            <path d="M8 2.5a5.5 5.5 0 015.5 5.5" className="arc" />
          </>
        )}
        {state === "waiting" && <path d="M8 1l7 7-7 7-7-7z" />}
        {state === "background" && (
          <>
            <circle cx="8" cy="8" r="5.5" className="trk" />
            <circle cx="8" cy="8" r="2.5" className="dot" />
          </>
        )}
        {state === "asleep" && <path d="M13.4 9.8A5.8 5.8 0 016.2 2.6a5.8 5.8 0 107.2 7.2z" />}
        {state === "waking" && (
          <>
            <circle cx="8" cy="8" r="2.6" />
            <path d="M8 1.6v1.7M8 12.7v1.7M1.6 8h1.7M12.7 8h1.7M3.5 3.5l1.2 1.2M11.3 11.3l1.2 1.2M12.5 3.5l-1.2 1.2M4.7 11.3l-1.2 1.2" />
          </>
        )}
        {state === "idle" && <circle cx="8" cy="8" r="5" />}
        {state === "unknown" && <circle cx="8" cy="8" r="5" strokeDasharray="2.5 2.7" />}
        {state === "ok" && <circle cx="8" cy="8" r="4.5" />}
        {state === "off" && <path d="M4 4l8 8M12 4l-8 8" />}
      </svg>
      {label && <span className="sr">{MARK_TEXT[state]}</span>}
    </span>
  );
}

export function Avatar({ pc }: { pc: PcInfo }) {
  return (
    <span className={`pav ${pc.online ? "" : "off"}`} aria-hidden="true">
      {(pc.name[0] ?? "?").toUpperCase()}
      <i />
    </span>
  );
}

export function Switch(p: { on: boolean; label: string; onChange(on: boolean): void }) {
  return (
    <button
      className="sw"
      role="switch"
      aria-checked={p.on}
      aria-label={p.label}
      onClick={() => p.onChange(!p.on)}
    />
  );
}

export function Segments<T extends string>(p: {
  label: string;
  value: T;
  options: [T, ReactNode][];
  onChange(value: T): void;
}) {
  return (
    <div className="seg" role="group" aria-label={p.label}>
      {p.options.map(([value, text]) => (
        <button key={value} aria-pressed={value === p.value} onClick={() => p.onChange(value)}>
          {text}
        </button>
      ))}
    </div>
  );
}

/**
 * A dialog; next to `anchor` when given and not on a phone, where it is a bottom sheet.
 * `kind` picks the width: pop, dlg or pal (command palette).
 */
export function Dialog(p: {
  label: string;
  kind?: "pop" | "dlg" | "pal";
  className?: string;
  anchor?: HTMLElement | null;
  onClose(): void;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const close = useRef(p.onClose);
  close.current = p.onClose;
  const { anchor } = p;
  useEffect(() => {
    const d = ref.current;
    if (!d) return;
    const before = document.activeElement;
    d.showModal();
    if (anchor && !getState().phone) {
      const r = anchor.getBoundingClientRect();
      d.style.left = `${Math.max(8, Math.min(r.left, innerWidth - d.offsetWidth - 8))}px`;
      d.style.top = `${r.bottom + 6}px`;
    }
    return () => {
      d.close();
      if (before instanceof HTMLElement && before.isConnected) before.focus({ preventScroll: true });
    };
  }, [anchor]);
  return (
    <dialog
      ref={ref}
      id="dlg"
      className={`${p.kind ?? "dlg"} ${p.className ?? ""}`}
      aria-label={p.label}
      onCancel={(e) => {
        e.preventDefault();
        close.current();
      }}
      onPointerDown={(e) => {
        if (e.target === ref.current) close.current();
      }}
      onKeyDown={menuKeys}
    >
      {p.children}
    </dialog>
  );
}
/** As `ref`: the dialog gives this the focus when it opens. React's own `autoFocus` comes too early for that. */
export const focusFirst = (el: HTMLElement | null) => el?.setAttribute("autofocus", "");
export function DialogHead({ title, onClose }: { title: string; onClose(): void }) {
  return (
    <div className="dh">
      <h2 className="grow">{title}</h2>
      <button className="btn ghost icon" aria-label="Close" onClick={onClose}>
        <Icon name="x" />
      </button>
    </div>
  );
}

/** Up, Down, Home and End inside an element marked `data-menu`. */
function menuKeys(e: React.KeyboardEvent) {
  if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) return;
  if ((e.target as Element).matches("input,select,textarea")) return;
  const menu = e.currentTarget.querySelector("[data-menu]");
  if (!menu) return;
  const all = [...menu.querySelectorAll<HTMLElement>("button:not([disabled])")];
  const at = all.indexOf(document.activeElement as HTMLElement);
  const to =
    e.key === "Home"
      ? 0
      : e.key === "End"
        ? all.length - 1
        : at < 0
          ? 0
          : (at + (e.key === "ArrowDown" ? 1 : -1) + all.length) % all.length;
  e.preventDefault();
  all[to]?.focus();
}

// ------------------------------------------------------------ toasts

interface Toast {
  id: number;
  text: string;
  kind: "" | "ok" | "err";
}
let toasts: Toast[] = [];
let toastId = 0;
const toastListeners = new Set<() => void>();
const setToasts = (t: Toast[]) => {
  toasts = t;
  for (const l of toastListeners) l();
};
export function toast(text: string, kind: Toast["kind"] = "") {
  const id = ++toastId;
  setToasts([...toasts.slice(-2), { id, text, kind }]);
  setTimeout(() => setToasts(toasts.filter((t) => t.id !== id)), kind === "err" ? 6000 : 3000);
}
export function Toasts({ children }: { children?: React.ReactNode }) {
  const all = useSyncExternalStore(
    (l) => {
      toastListeners.add(l);
      return () => toastListeners.delete(l);
    },
    () => toasts,
  );
  return (
    <div id="toasts" role="status" aria-live="polite">
      {children}
      {all.map((t) => (
        <div key={t.id} className={`toast ${t.kind}`}>
          {t.text}
        </div>
      ))}
    </div>
  );
}

// ------------------------------------------------------------ text

/** 1024-based, like the kernel: `3.4 GB`, `812 MB`. */
export function bytes(n: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let u = 0;
  while (n >= 1024 && u < units.length - 1) {
    n /= 1024;
    u++;
  }
  return `${u < 2 || n >= 100 ? Math.round(n) : n.toFixed(1)} ${units[u]}`;
}
/** Network speed from bytes per second. */
export function mbits(bytesPerSecond: number): string {
  const v = (bytesPerSecond * 8) / 1e6;
  return v >= 100 ? String(Math.round(v)) : v.toFixed(1);
}
export const percent = (v: number | null | undefined) => (v == null ? "–" : `${Math.round(v)}%`);
/** `42 s`, `5 min`, `2 h 13 min`, `3 d 4 h`. */
export function duration(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  if (h < 24) return m % 60 ? `${h} h ${m % 60} min` : `${h} h`;
  const d = Math.floor(h / 24);
  return h % 24 ? `${d} d ${h % 24} h` : `${d} d`;
}
/** Large counts: `1.2M`, `34k`. */
export function count(n: number): string {
  if (n >= 1e9) return `${(n / 1e9).toFixed(1)}B`;
  if (n >= 1e6) return `${(n / 1e6).toFixed(1)}M`;
  if (n >= 1e4) return `${Math.round(n / 1e3)}k`;
  if (n >= 1e3) return `${(n / 1e3).toFixed(1)}k`;
  return String(Math.round(n));
}
/** `/home/someone/src/app` as `~/src/app`. */
export const shortPath = (path: string) => path.replace(/^\/(home\/[^/]+|root)(?=\/|$)/, "~");
export const folderName = (path: string) => shortPath(path).split("/").filter(Boolean).at(-1) ?? "/";
/** `claude-opus-5-6` as `Opus 5.6`. */
export function modelName(model: string | null): string {
  const m = /claude-([a-z]+)-(\d+)(?:-(\d{1,2}))?(?!\d)/.exec(model ?? "");
  if (!m?.[1]) return model ?? "–";
  return `${m[1][0]?.toUpperCase()}${m[1].slice(1)} ${m[2]}${m[3] ? `.${m[3]}` : ""}`;
}
export const chatName = (c: Chat) => c.name ?? folderName(c.cwd);
/** `warn` from `a`, `crit` from `b`. Colour is never the only sign, so show a `!` as well. */
export const level = (v: number | null | undefined, a = 75, b = 90): "" | "warn" | "crit" =>
  v == null ? "" : v >= b ? "crit" : v >= a ? "warn" : "";
