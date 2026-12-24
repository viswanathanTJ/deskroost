import { type KeyboardEvent, type MouseEvent, type PointerEvent, useLayoutEffect, useRef, useState } from "react";
import { type Entry, isHidden, nameOf, parentOf, shown, type Sort, type SortKey, when } from "../../files";
import { bytes, Icon } from "../../ui";

export interface Point {
  x: number;
  y: number;
}
export interface ListProps {
  label: string;
  entries: Entry[];
  selected: ReadonlySet<string>;
  /** The row that keys act on. */
  at: number;
  sort: Sort;
  setSort(sort: Sort): void;
  /** Moves to a row and says which rows are selected then. */
  choose(at: number, selected: string[] | null): void;
  open(e: Entry, at: Point): void;
  menu(e: Entry, at: Point): void;
  up(): void;
  rename(): void;
  remove(): void;
  /** In place of the rows. */
  instead: React.ReactNode;
  after: React.ReactNode;
}

const MORE = 10;
const LONG_PRESS = 480;

/** Draws only the rows in view, so that a folder may hold 100,000. */
export function FileList(p: ListProps) {
  const box = useRef<HTMLDivElement>(null);
  const [view, setView] = useState({ top: 0, height: 800, row: 44 });
  const anchor = useRef<number | null>(null);
  const press = useRef<{ timer: number; fired: boolean; x: number; y: number } | null>(null);
  const { entries, selected, at } = p;

  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const look = () => {
      const row = el.querySelector<HTMLElement>(".frow")?.offsetHeight;
      setView((v) => {
        const now = { top: el.scrollTop, height: el.clientHeight, row: row || v.row };
        return now.top === v.top && now.height === v.height && now.row === v.row ? v : now;
      });
    };
    look();
    const size = new ResizeObserver(look);
    size.observe(el);
    el.addEventListener("scroll", look, { passive: true });
    return () => {
      size.disconnect();
      el.removeEventListener("scroll", look);
    };
  }, [entries.length === 0]);

  // Keeps the current row in view, also when it was reached by key.
  const { row, height } = view;
  useLayoutEffect(() => {
    const el = box.current;
    if (!el || at < 0) return;
    const top = at * row;
    if (top < el.scrollTop) el.scrollTop = top;
    else if (top + row + 8 > el.scrollTop + el.clientHeight) el.scrollTop = top + row + 8 - el.clientHeight;
  }, [at, row, height, entries]);

  const first = Math.max(0, Math.floor(view.top / row) - MORE);
  const last = Math.min(entries.length, Math.ceil((view.top + view.height) / row) + MORE);
  const range = (a: number, b: number) => entries.slice(Math.min(a, b), Math.max(a, b) + 1).map((e) => e.name);
  const toggled = (name: string) => (selected.has(name) ? [...selected].filter((n) => n !== name) : [...selected, name]);
  const under = (i: number): Point => {
    const r = box.current?.querySelector(`[data-i="${i}"]`)?.getBoundingClientRect();
    return r ? { x: r.left + 40, y: r.bottom } : { x: 100, y: 100 };
  };
  const focus = () => box.current?.focus({ preventScroll: true });

  const moveTo = (to: number, e: KeyboardEvent) => {
    const i = Math.max(0, Math.min(entries.length - 1, to));
    if (e.shiftKey) {
      anchor.current ??= Math.max(at, 0);
      p.choose(i, range(anchor.current, i));
    } else {
      anchor.current = null;
      p.choose(i, null);
    }
  };
  const key = (e: KeyboardEvent) => {
    if (e.altKey || e.metaKey) return;
    const now = entries[at];
    const page = Math.max(1, Math.floor(view.height / row) - 1);
    const steps: Record<string, number> = { ArrowDown: at + 1, ArrowUp: at - 1, PageDown: at + page, PageUp: at - page, Home: 0, End: entries.length - 1 };
    const to = steps[e.key];
    // At the ends the arrows leave the list.
    if (!e.shiftKey && !e.ctrlKey && ((e.key === "ArrowUp" && at === 0) || (e.key === "ArrowDown" && at === entries.length - 1))) return;
    if (to !== undefined && entries.length) moveTo(to, e);
    else if (e.ctrlKey && e.key.toLowerCase() === "a" && !e.shiftKey) p.choose(at, entries.map((x) => x.name));
    else if (e.key === " " && now) p.choose(at, toggled(now.name));
    else if (e.key === "Escape" && selected.size) p.choose(at, []);
    else if (e.ctrlKey || e.shiftKey) return;
    else if (e.key === "Enter" && now) p.open(now, under(at));
    else if (e.key === "Backspace") p.up();
    else if (e.key === "Delete") p.remove();
    else if (e.key === "F2") p.rename();
    else return;
    e.preventDefault();
  };

  const rowOf = (e: MouseEvent | PointerEvent) => {
    const el = (e.target as Element).closest<HTMLElement>("[data-i]");
    const i = Number(el?.dataset.i);
    const entry = el ? entries[i] : undefined;
    return entry ? { i, entry } : null;
  };
  const click = (e: MouseEvent) => {
    const hit = rowOf(e);
    if (press.current?.fired) {
      press.current = null;
      return;
    }
    if (!hit) return;
    const { i, entry } = hit;
    const touch = (e.nativeEvent as globalThis.PointerEvent).pointerType === "touch";
    if ((e.target as Element).closest(".btn")) {
      p.menu(entry, { x: e.clientX, y: e.clientY });
    } else if ((e.target as Element).closest(".chk") || (touch && selected.size) || e.ctrlKey || e.metaKey) {
      anchor.current = i;
      p.choose(i, toggled(entry.name));
    } else if (e.shiftKey) {
      anchor.current ??= Math.max(at, 0);
      p.choose(i, range(anchor.current, i));
    } else if (touch) {
      p.open(entry, { x: e.clientX, y: e.clientY });
    } else {
      anchor.current = i;
      p.choose(i, [entry.name]);
    }
    if (!touch) focus();
  };
  const endPress = () => clearTimeout(press.current?.timer);
  const down = (e: PointerEvent) => {
    press.current = null;
    const hit = rowOf(e);
    if (!hit || e.pointerType === "mouse") return;
    const timer = window.setTimeout(() => {
      if (press.current) press.current.fired = true;
      navigator.vibrate?.(8);
      p.choose(hit.i, selected.has(hit.entry.name) ? null : [...selected, hit.entry.name]);
    }, LONG_PRESS);
    press.current = { timer, fired: false, x: e.clientX, y: e.clientY };
  };
  const drag = (e: PointerEvent) => {
    const s = press.current;
    if (s && Math.hypot(e.clientX - s.x, e.clientY - s.y) > 8) clearTimeout(s.timer);
  };
  const context = (e: MouseEvent) => {
    e.preventDefault();
    if (press.current) return;
    const hit = rowOf(e);
    // The menu key has no row under it.
    const entry = hit?.entry ?? (e.clientX === 0 || e.button !== 2 ? entries[at] : undefined);
    if (entry) p.menu(entry, hit ? { x: e.clientX, y: e.clientY } : under(at));
  };

  const head = (k: SortKey, text: string, cls = "") => {
    const on = p.sort.key === k;
    return (
      <span role="columnheader" className={cls} aria-sort={on ? (p.sort.down ? "descending" : "ascending") : undefined}>
        <button className={on ? "on" : ""} onClick={() => p.setSort({ key: k, down: on ? !p.sort.down : k !== "name" })}>
          {text}
          {on && (p.sort.down ? " ▼" : " ▲")}
        </button>
      </span>
    );
  };
  const every = entries.length > 0 && selected.size === entries.length;
  return (
    <div className="flistw">
      <div className="fhead">
        <input type="checkbox" className="chk" aria-label="Select all" checked={every} disabled={!entries.length} onChange={() => p.choose(at, every ? [] : entries.map((e) => e.name))} />
        {head("name", "Name")}
        {head("size", "Size", "r")}
        {head("modified", "Modified", "r fdate")}
        <span />
      </div>
      <div
        id="flist"
        ref={box}
        tabIndex={0}
        role="grid"
        aria-label={`${p.label}. Arrow keys move, Space selects, Enter opens.`}
        aria-multiselectable
        aria-rowcount={entries.length}
        aria-activedescendant={entries[at] ? `file-${at}` : undefined}
        onKeyDown={key}
        onClick={click}
        onDoubleClick={(e) => {
          const hit = rowOf(e);
          if (hit && !(e.target as Element).closest(".btn,.chk")) p.open(hit.entry, { x: e.clientX, y: e.clientY });
        }}
        onPointerDown={down}
        onPointerMove={drag}
        onPointerUp={endPress}
        onPointerCancel={endPress}
        onContextMenu={context}
      >
        {p.instead ?? (
          <div role="rowgroup" style={{ paddingTop: first * row, paddingBottom: (entries.length - last) * row }}>
            {entries.slice(first, last).map((e, n) => (
              <Row key={e.name} e={e} i={first + n} on={selected.has(e.name)} at={first + n === at} />
            ))}
          </div>
        )}
        {p.after}
      </div>
    </div>
  );
}

function Row({ e, i, on, at }: { e: Entry; i: number; on: boolean; at: boolean }) {
  const name = shown(nameOf(e.name));
  const below = e.name.includes("/") ? shown(parentOf(e.name)) : null;
  const kind = { folder: "Folder", file: "File", broken: "Broken link", other: "Device or pipe" }[e.kind];
  return (
    <div id={`file-${i}`} className={`frow ${on ? "sel" : ""} ${at ? "fcur" : ""}`} data-i={i} role="row" aria-rowindex={i + 1} aria-selected={on}>
      <input type="checkbox" className="chk" checked={on} readOnly tabIndex={-1} aria-label={`Select ${name}`} />
      <span className="nm" role="gridcell" title={shown(e.name)}>
        <Icon name={e.kind === "folder" ? "folder" : e.kind === "broken" ? "warn" : "file"} className={e.kind === "folder" ? "c-blue" : e.kind === "broken" ? "c-amber" : "mut"} />
        <span className="sr">{kind}</span>
        <span className="brname">
          <bdi className={`ell ${isHidden(e.name) ? "fg2" : ""}`}>{name}</bdi>
          {(below || e.link !== undefined) && (
            <small className="ell mut">
              {below && `in ${below}`}
              {e.link !== undefined && `${below ? " · " : ""}${e.kind === "broken" ? "broken link to" : "link to"} ${shown(e.link)}`}
            </small>
          )}
        </span>
        {!e.writable && e.kind !== "broken" && (
          <span className="brlock" title="You may not change this">
            <Icon name="lock" className="mut" />
            <span className="sr">read only</span>
          </span>
        )}
      </span>
      <span className="r" role="gridcell">
        {e.kind === "file" ? bytes(e.size) : "–"}
      </span>
      <span className="r fdate" role="gridcell">
        {when(e.modified)}
      </span>
      <button className="btn" aria-label={`Actions for ${name}`} tabIndex={-1}>
        <Icon name="more" />
      </button>
    </div>
  );
}
