// What runs beside a chat, in a bar at its left: agents and background commands. A small window shows the bar over the
// messages, a phone as a sheet from below.

import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { toBox } from "../focus";
import { otherSide } from "../keys";
import type { Running } from "../claude-view";
import { useNow } from "../powerParts";
import type { AgentAct } from "../talk";
import { getState, type Left, setLeft, setState, useApp } from "../state";
import { duration, Icon, toast } from "../ui";

const KEPT = "deskroost-side";
interface Look {
  agents: boolean;
  tasks: boolean;
  width: number;
  /** Of the sheet on a phone, in percent of the chat. */
  height: number;
}
const USUAL: Look = { agents: true, tasks: true, width: 300, height: 55 };
const LEAST = 200;
const MOST = 560;
function readLook(): Look {
  try {
    return { ...USUAL, ...(JSON.parse(localStorage.getItem(KEPT) ?? "{}") as Partial<Look>) };
  } catch {
    return USUAL;
  }
}
/** A chat narrower than this has no room for a bar beside the messages. */
const ROOM = 840;

/** Whether the bar shows and how. `box` is the chat with the bar. */
export function useSide(count: number) {
  const phone = useApp((s) => s.phone);
  const box = useRef<HTMLDivElement>(null);
  const [look, setLook] = useState(readLook);
  const [room, setRoom] = useState(true);
  /** Before that nobody knows, and the bar must not close by a guess. */
  const [measured, setMeasured] = useState(false);
  const [over, setOver] = useState(false);
  // It stays until the chat is left, so that the messages do not jump whenever something ends.
  const [was, setWas] = useState(count > 0);
  if (count > 0 && !was) setWas(true);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const measure = () => {
      if (!el.clientWidth) return;
      setRoom(el.clientWidth >= ROOM);
      setMeasured(true);
    };
    measure();
    const size = new ResizeObserver(measure);
    size.observe(el);
    return () => size.disconnect();
  }, []);
  const beside = room && !phone;
  const left = useApp((s) => s.left);
  // Over the messages it is open only when asked for.
  useEffect(() => {
    if (measured && !beside && !phone && getState().left) setLeft(null);
  }, [measured, beside, phone]);
  useEffect(() => {
    setState({ running: count });
    return () => setState({ running: 0 });
  }, [count]);
  const change = (c: Partial<Look>) => {
    const next = { ...look, ...c };
    setLook(next);
    try {
      localStorage.setItem(KEPT, JSON.stringify(next));
    } catch {
      // Private mode. The choice lasts until the chat closes.
    }
  };
  const open = phone ? over && was : left !== null;
  const show = (on: boolean) => (phone ? setOver(on) : setLeft(on ? "agents" : null));
  const opens = useRef(() => {});
  opens.current = () => {
    if (phone && !was) return toast("Nothing runs beside this chat");
    show(true);
    requestAnimationFrame(() => requestAnimationFrame(intoSide));
  };
  useEffect(() => {
    const asked = () => opens.current();
    addEventListener("deskroost-running", asked);
    return () => removeEventListener("deskroost-running", asked);
  }, []);
  return { box, look, change, beside, open, show, shows: was };
}
/** For the list of chats, so that nothing jumps between the parts. */
export const sideWidth = () => readLook().width;
/** The icons at the edge, as in VS Code: always there. The one that is shown closes the side bar. */
export function Strip() {
  const left = useApp((s) => s.left);
  const running = useApp((s) => s.running);
  const changed = useApp((s) => s.changed);
  const side = useApp((s) => s.look.side);
  const part = (id: Left, does: string, icon: string, name: string, key: string, count = 0) => (
    <button data-does={does} aria-label={count ? `${name}, ${count}` : name} aria-pressed={left === id} title={`${name} (Ctrl+; then ${key})`} onClick={() => setLeft(left === id ? null : id)}>
      <Icon name={icon} />
      {count > 0 && <span className="tpn num">{count > 99 ? "99+" : count}</span>}
    </button>
  );
  const other = side === "right" ? "left" : "right";
  return (
    <nav className="tstrip" aria-label="Side bar">
      {part("files", "files", "files", "Files", "F")}
      {part("changes", "changes", "branch", "Changes", "G", changed)}
      {part("agents", "running", "agents", "Running agents", "E", running)}
      {part("chats", "chats", "chats", "List of chats", "L")}
      <span className="grow" />
      <button data-does="other_side" aria-label={`Side bar to the ${other}`} title={`Side bar to the ${other} (Ctrl+; then ⇧B)`} onClick={otherSide}>
        <Icon name={`at${other}`} />
      </button>
    </nav>
  );
}
/** The first row of the side bar. */
export function Title({ name, children }: { name: string; children?: React.ReactNode }) {
  return (
    <header className="ttitle">
      <h2 className="grow">{name}</h2>
      {children}
      <button className="btn ghost icon" aria-label="Close the side bar" title="Close the side bar (Ctrl+; then B)" onClick={() => setLeft(null)}>
        <Icon name="x" />
      </button>
    </header>
  );
}
/** Files or changes in the same bar. */
export function Part({ side, name, children }: { side: SideState; name: string; children: React.ReactNode }) {
  const close = () => side.show(false);
  return (
    <>
      {!side.beside && <div className="tsidescrim" onClick={close} />}
      <aside className="tside" aria-label={name} style={{ width: side.look.width }}
        onKeyDownCapture={(e) => {
          // A search field with text in it is emptied first.
          if (e.key !== "Escape" || (e.target as HTMLElement).dataset.clears) return;
          e.preventDefault();
          e.stopPropagation();
          if (!side.beside) close();
          toBox();
        }}
      >
        <Edge side={side} phone={false} close={close} />
        {children}
      </aside>
    </>
  );
}
export type SideState = ReturnType<typeof useSide>;

/** From the keyboard: the row of what is shown now. */
export const intoSide = () => (document.querySelector<HTMLElement>(".tside .here [data-row]") ?? document.querySelector<HTMLElement>(".tside [data-row]"))?.focus();

export function RunningButton({ side, count }: { side: SideState; count: number }) {
  const phone = useApp((s) => s.phone);
  // Elsewhere the side bar says it.
  if (!side.shows || !phone) return null;
  return (
    <button className="btn ghost tchip" aria-expanded={side.open} aria-label={`${count} running. ${side.open ? "Hide" : "Show"} them`} title="Agents and background tasks (↓ in an empty message box)" onClick={() => side.show(!side.open)}>
      <span className={`tbullet ${count ? "live" : ""}`} aria-hidden />
      {count}
    </button>
  );
}

export function Side({ side, running, asks, manage, agent, stopTask }: { side: SideState; running: Running; /** A question has the keys. */ asks: boolean; manage(): void; agent(act: AgentAct, row: number, label: string, total: number): void; /** `null`: the PC cannot do that. */ stopTask: ((name: string, newer: number, of: number) => Promise<void>) | null }) {
  const phone = useApp((s) => s.phone);
  useNow(10_000);
  const { agents: list, above, more, elsewhere } = running.below;
  const total = list.length + above + more;
  const place = (i: number) => (i ? i + above : 0);
  const act = (what: AgentAct, i: number) => {
    agent(what, place(i), list[i]?.label ?? "", total);
    if (what === "view" && !side.beside) side.show(false);
  };
  /** Claude's own list was scrolled from here, and has the keys in the terminal until it is left. */
  const scrolled = useRef(false);
  const scroll = (to: number) => {
    scrolled.current = true;
    agent("mark", Math.max(1, Math.min(total - 1, to)), "", total);
  };
  const leave = useRef(() => {});
  leave.current = () => {
    if (scrolled.current) agent("leave", 0, "", total);
    scrolled.current = false;
  };
  useEffect(() => () => leave.current(), []);
  const close = () => {
    side.show(false);
    if (!phone) toBox();
  };
  const keys = (e: React.KeyboardEvent<HTMLElement>) => {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const all = [...e.currentTarget.querySelectorAll<HTMLElement>("[data-row],.tsec")];
    const on = document.activeElement as HTMLElement;
    const at = all.indexOf(on);
    const row = Number(on.dataset.row ?? -1);
    if (e.key === "Escape") {
      if (side.beside) toBox();
      else close();
    } else if (at < 0) return;
    else if (e.key === "ArrowDown" && row > 0 && row === list.length - 1 && more) scroll(place(row) + 1);
    else if (e.key === "ArrowUp" && row === 1 && above) scroll(place(1) - 1);
    else if (e.key === "ArrowDown") all[Math.min(all.length - 1, at + 1)]?.focus();
    else if (e.key === "ArrowUp" && at) all[at - 1]?.focus();
    else if (e.key === "x" && row > 0 && !asks) act("stop", row);
    else return;
    e.preventDefault();
  };
  const tasks = running.tasks.length + running.unnamed;
  const [stopping, setStopping] = useState<string | null>(null);
  const end = (i: number) => {
    const t = running.tasks[i];
    if (!t || !stopTask) return;
    const command = t.command || t.name;
    const same = (all: typeof running.tasks) => all.filter((x) => (x.command || x.name) === command).length;
    setStopping(t.id);
    void stopTask(command, same(running.tasks.slice(i + 1)), same(running.tasks)).finally(() => setStopping(null));
  };
  return (
    <>
      {!side.beside && <div className="tsidescrim" onClick={close} />}
      <aside
        className="tside"
        aria-label="Running"
        style={phone ? { height: `${side.look.height}%` } : { width: side.look.width }}
        onKeyDown={keys}
        onBlur={(e) => {
          if (!e.currentTarget.contains(e.relatedTarget)) leave.current();
        }}
      >
        <Edge side={side} phone={phone} close={close} />
        {!phone && <Title name="Running agents" />}
        <div className="tsidein">
          {!running.count && <p className="tnote">Nothing is running.</p>}
          {list.length > 0 && (
            <Section name="Agents" count={total - 1} open={side.look.agents} toggle={() => side.change({ agents: !side.look.agents })}>
              {above > 0 && (
                <li>
                  <button className="tmoreag" tabIndex={-1} disabled={asks} onClick={() => scroll(place(1) - 4)}>
                    ↑ {above} more
                  </button>
                </li>
              )}
              {list.map((a, i) => (
                <li key={i} className={a.here ? "here" : ""}>
                  <button className="trow" data-row={i} disabled={asks} aria-current={a.here || undefined} title={a.here ? "Shown now" : i ? `${a.what || a.name} (${a.name}). Show its messages and write to it` : "Back to the chat"} onClick={() => act("view", i)}>
                    <span className="tring" aria-hidden />
                    <span className="two">
                      <span className="ell">{i ? a.what || a.name : "Main chat"}</span>
                      {a.facts && <small className="ell">{a.facts}</small>}
                    </span>
                  </button>
                  {i > 0 && (
                    <button className="btn ghost icon" disabled={asks} aria-label={`Stop ${a.name}: ${a.what}`} title="Stop this agent (x)" onClick={() => act("stop", i)}>
                      <Icon name="stop" />
                    </button>
                  )}
                </li>
              ))}
              {more > 0 && (
                <li>
                  <button className="tmoreag" tabIndex={-1} disabled={asks} onClick={() => scroll(place(list.length - 1) + 4)}>
                    ↓ {more} more
                  </button>
                </li>
              )}
            </Section>
          )}
          {tasks > 0 && (
            <Section name="Background tasks" count={tasks} open={side.look.tasks} toggle={() => side.change({ tasks: !side.look.tasks })}>
              {running.tasks.map((t, i) => (
                <li key={t.id}>
                  <button className="trow" data-row="-1" disabled={asks} title={`${t.name}. Show and stop it in Claude's list`} onClick={manage}>
                    <span className="tbullet live" aria-hidden />
                    <span className="two">
                      <span className="ell">{t.name}</span>
                      <small>{duration(Date.now() - t.since)}</small>
                    </span>
                  </button>
                  {stopTask && (
                    <button className="btn ghost icon" disabled={asks || stopping !== null} aria-label={`Stop ${t.name}`} title="Stop this task" onClick={() => end(i)}>
                      <Icon name="stop" />
                    </button>
                  )}
                </li>
              ))}
              {running.unnamed > 0 && (
                <li>
                  <button className="trow" data-row="-1" disabled={asks} title="Show and stop them in Claude's list" onClick={manage}>
                    <span className="tbullet live" aria-hidden />
                    <span className="ell">{running.tasks.length ? `${running.unnamed} more` : running.below.background.join(" · ")}</span>
                  </button>
                </li>
              )}
            </Section>
          )}
          {elsewhere && <p className="tnote">{elsewhere} in other chats</p>}
        </div>
      </aside>
    </>
  );
}

function Section({ name, count, open, toggle, children }: { name: string; count: number; open: boolean; toggle(): void; children: React.ReactNode }) {
  return (
    <section>
      <button className="tsec" aria-expanded={open} onClick={toggle}>
        <Icon name="chevr" />
        <span className="grow">{name}</span>
        <span>{count}</span>
      </button>
      {open && <ul aria-label={name}>{children}</ul>}
    </section>
  );
}

/** The edge that changes the size: with the mouse or a finger, or with arrow keys. A double click brings back the usual size. */
function Edge({ side, phone, close }: { side: SideState; phone: boolean; close(): void }) {
  const from = useRef<{ at: number; size: number; whole: number } | null>(null);
  const value = phone ? side.look.height : side.look.width;
  const most = phone ? 90 : MOST;
  const least = phone ? 20 : LEAST;
  const fit = (n: number) => Math.round(Math.max(least, Math.min(most, n)));
  const keep = (n: number) => side.change(phone ? { height: fit(n) } : { width: fit(n) });
  const right = useApp((s) => s.look.side === "right") && !phone;
  // Pulled up on a phone, away from the edge of the window elsewhere.
  const at = (e: React.PointerEvent) => (phone ? e.clientY : right ? e.clientX : -e.clientX);
  const size = (e: React.PointerEvent) => {
    const f = from.current;
    return f ? f.size + ((f.at - at(e)) * (phone ? 100 : 1)) / (phone ? f.whole : 1) : value;
  };
  return (
    <div
      className="tedge"
      role="separator"
      tabIndex={0}
      aria-label="Size of this bar"
      aria-orientation={phone ? "horizontal" : "vertical"}
      aria-valuenow={value}
      aria-valuemin={least}
      aria-valuemax={most}
      title="Drag to resize. Double click for the usual size"
      onPointerDown={(e) => {
        const box = e.currentTarget.parentElement;
        if (e.button || !box) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        const whole = box.parentElement?.clientHeight ?? innerHeight;
        from.current = { at: at(e), size: phone ? (box.offsetHeight / whole) * 100 : box.offsetWidth, whole };
      }}
      // Only the style changes while it moves: drawing the page again for every step would stutter.
      onPointerMove={(e) => {
        const box = e.currentTarget.parentElement;
        if (!from.current || !box) return;
        if (phone) box.style.height = `${Math.max(5, Math.min(most, size(e)))}%`;
        else box.style.width = `${fit(size(e))}px`;
      }}
      onPointerUp={(e) => {
        if (!from.current) return;
        const n = size(e);
        const moved = Math.abs(from.current.at - at(e)) > 3;
        from.current = null;
        // Pulled down like any sheet.
        if (phone && n < least) close();
        else if (moved) keep(n);
      }}
      onPointerCancel={(e) => {
        const box = e.currentTarget.parentElement;
        from.current = null;
        if (box) box.style[phone ? "height" : "width"] = phone ? `${value}%` : `${value}px`;
      }}
      onDoubleClick={() => side.change(phone ? { height: USUAL.height } : { width: USUAL.width })}
      onKeyDown={(e) => {
        const by = { [phone ? "ArrowUp" : "ArrowRight"]: 1, [phone ? "ArrowDown" : "ArrowLeft"]: -1 }[e.key];
        if (!by || e.ctrlKey || e.altKey || e.metaKey) return;
        e.preventDefault();
        e.stopPropagation();
        keep(value + by * (phone ? 5 : right ? -24 : 24));
      }}
    />
  );
}
