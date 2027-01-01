// What Claude Code shows around its input line, as parts of the page.

import { useEffect, useRef, useState } from "react";
import { below, type Mode, notices, onwards, question, type TaskView, working } from "../claude-view";
import type { Key, Screen, Status } from "../talk";
import { useApp } from "../state";
import type { By } from "../twice";
import { count, Icon } from "../ui";

export function Working({ lines, idle }: { lines: string[]; idle: boolean }) {
  const w = working(lines);
  // The screen may be a moment behind the end of a turn.
  if (!w || (idle && w.state === "works")) return null;
  return (
    <div className={`twork ${w.state}`} role="status">
      <span className={`tbullet ${w.state === "works" ? "spin" : w.state === "waits" ? "live" : ""}`} aria-hidden />
      <div>
        <span className="twhat">{w.what}</span>
        {w.facts.length > 0 && <small className="mut"> {w.facts.join(" · ")}</small>}
        {w.tasks.length > 0 && (
          <ul className="ttasks">
            {w.tasks.map((t, i) => (
              <li key={i} className={t.state}>
                <span aria-label={t.state === "done" ? "done" : t.state === "now" ? "in progress" : "to do"}>{t.state === "done" ? "✓" : ""}</span>
                {t.text}
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}

/** What Claude says at the right above its input line. */
export function Notices({ lines }: { lines: string[] }) {
  const all = notices(lines);
  return all.length ? (
    <div className="tnotices" role="status">
      {all.map((l) => (
        <span key={l} className={/^[✔✓]/.test(l) ? "c-green" : /^[✘✗✖×]/.test(l) ? "c-red" : "mut"}>
          {l}
        </span>
      ))}
    </div>
  ) : null;
}

const MODE: Record<Mode, [string, string]> = {
  ask: ["Ask first", "Claude asks before it changes or runs something"],
  edits: ["Accept edits", "Files are changed without asking"],
  plan: ["Plan", "Claude plans and changes nothing"],
  auto: ["Auto", "Claude works on, and risky steps are checked"],
  all: ["No questions", "Everything runs without asking"],
};
/** Over a button that does something only the second time. */
export function Again({ by, name, does }: { by: By | null; name: string; does: string }) {
  const phone = useApp((s) => s.phone);
  return (
    <span className="tagain" role="status">
      {by && (
        <span>
          <b>{by === "key" ? name : phone ? "Tap" : "Click"} again</b> {does}
        </span>
      )}
    </span>
  );
}
/** `next` gets `true` when it was no slip: a key after `Ctrl+;` presses the button by script. */
export function ModeButton({ screen, next, asks, disabled }: { screen: Screen | null; next(sure: boolean): void; asks: By | null; disabled: boolean }) {
  const mode = screen && below(screen.foot).mode;
  const [name, what] = mode ? MODE[mode] : ["Mode", screen ? "Claude's terminal does not show it now" : ""];
  return (
    <span className="ttwice">
      <button data-does="mode" className={`btn ghost tmode ${mode ?? ""} ${asks ? "asks" : ""}`} title={`${what ? `${what}. ` : ""}Next mode: click twice, or Shift+Tab twice`} aria-label={`Mode: ${name}. Change it`} disabled={disabled} onClick={(e) => next(!e.isTrusted)}>
        <i aria-hidden />
        {name}
      </button>
      <Again by={asks} name="Shift+Tab" does="for the next mode" />
    </span>
  );
}

/** How full the context is. The number shows when it is pointed at, tapped or reached by keyboard. */
export function Context({ status }: { status: Status | undefined }) {
  const used = status?.context_used;
  if (used == null) return null;
  const p = Math.min(100, Math.round(used));
  return (
    <button className={`tctx ${p >= 85 ? "crit" : p >= 60 ? "warn" : ""}`} aria-label={`Context ${p} % used`}>
      <span className="bar">
        <i style={{ width: `${Math.max(p, 3)}%` }} />
      </span>
      <span className="tip" aria-hidden>
        Context <b>{p} %</b>
        {status?.context_tokens != null && ` · ${count(status.context_tokens)} tokens`}
      </span>
    </button>
  );
}

const KEYS: [Key, string, string][] = [
  ["up", "↑", "Up"],
  ["down", "↓", "Down"],
  ["left", "←", "Left"],
  ["right", "→", "Right"],
  ["space", "Space", "Space"],
  ["tab", "Tab", "Tab"],
  ["enter", "Enter", "Enter"],
];
/** Claude's list of background commands, or one of them. */
export function TaskCard({ view, ask, press, stop }: { view: TaskView; ask: Screen["ask"]; press(key: Key): void; stop(name: string, newer: number, of: number): Promise<void> }) {
  const [busy, setBusy] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const phone = useApp((s) => s.phone);
  useEffect(() => {
    const on = document.activeElement;
    if (!phone && !(on instanceof HTMLTextAreaElement && on.value)) box.current?.focus();
  }, [phone, view.list]);
  const { rows, list, at } = view;
  const end = (i: number) => {
    const name = rows[i]?.name;
    if (!name || busy) return;
    const same = rows.flatMap((r, n) => (r.name === name ? [n] : []));
    setBusy(true);
    void stop(name, same.indexOf(i), same.length).finally(() => setBusy(false));
  };
  const look = (i: number) => {
    const now = rows.findIndex((r) => r.at);
    // Below the last row there is a line for those that have ended.
    for (let n = now < 0 ? rows.length : now; n !== i; n += i > n ? 1 : -1) press(i > n ? "down" : "up");
    press("enter");
  };
  const typed = (e: React.KeyboardEvent) => {
    if (e.ctrlKey || e.altKey || e.metaKey || (e.target !== box.current && e.key === "Enter")) return;
    const key = ({ ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", Escape: "escape", Enter: "enter" } as Record<string, Key>)[e.key];
    if (e.key === "x" && at !== null) end(at);
    else if (key) press(key);
    else return;
    e.preventDefault();
  };
  const name = rows[0]?.name ?? "";
  const about = list ? [] : question(ask).about;
  return (
    <div className="task" role="group" aria-label="Background tasks" ref={box} tabIndex={-1} onKeyDown={typed}>
      <h2>{list ? "Runs in the background" : name}</h2>
      {about.length > 0 && <pre>{about.join("\n")}</pre>}
      {list && (
        <ul className="tasklist">
          {rows.map((r, i) => (
            <li key={i} className={r.at ? "at" : ""}>
              <button className="grow ell" title="Show its command and output" onClick={() => look(i)}>
                {r.name}
              </button>
              <button className="btn dan" disabled={busy} aria-label={`Stop ${r.name}`} title={r.at ? "Stop it (x)" : "Stop it"} onClick={() => end(i)}>
                Stop
              </button>
            </li>
          ))}
          {!rows.length && <li className="mut">Nothing runs any more.</li>}
        </ul>
      )}
      <div className="taskend">
        <button className="btn ghost" onClick={() => press("escape")}>
          Close
        </button>
        {!list && (
          <button className="btn ghost" onClick={() => press("left")}>
            All tasks
          </button>
        )}
        <span className="grow" />
        {!list &&
          (at === null ? (
            <span className="mut">It has ended</span>
          ) : (
            <button className="btn dan fill" disabled={busy} title="Stop it (x)" onClick={() => end(0)}>
              <Icon name="stop" />
              {busy ? "Stopping…" : "Stop"}
            </button>
          ))}
      </div>
    </div>
  );
}
export function Ask({ screen, press, write, terminal }: { screen: Screen; press(key: Key): Promise<boolean>; write(): void; terminal(): void }) {
  const q = question(screen.ask);
  const [keys, setKeys] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const phone = useApp((s) => s.phone);
  useEffect(() => {
    // Someone in the middle of a sentence would answer with their next number.
    const on = document.activeElement;
    if (!phone && !(on instanceof HTMLTextAreaElement && on.value)) box.current?.focus();
  }, [phone]);
  /** The same keys as in the terminal. */
  const typed = (e: React.KeyboardEvent) => {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const onButton = e.target !== box.current;
    const key = ({ ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", ArrowRight: "right", Escape: "escape", ...(onButton ? {} : { Enter: "enter", " ": "space", Tab: e.shiftKey ? "shift_tab" : "tab" }) } as Record<string, Key>)[e.key] ?? (/^[1-9]$/.test(e.key) ? Number(e.key) : null);
    if (key === null) return;
    e.preventDefault();
    press(key);
  };
  // Without numbers only arrows move the mark, so a click marks and the button chooses.
  const marked = q.choices.findIndex((c) => c.at);
  const lists = q.choices.some((c) => c.key === null);
  const choose = (n: number) => {
    const key = q.choices[n]?.key;
    if (key) press(key);
    else for (let i = marked; i !== n; i += n > marked ? 1 : -1) press(n > marked ? "down" : "up");
  };
  const ticks = q.choices.some((c) => c.checked !== null);
  const going = useRef(false);
  const goOn = async () => {
    // With a double tap the second Enter would answer whatever Claude asks next.
    if (going.current) return;
    going.current = true;
    for (const key of onwards(q)) if (!(await press(key))) break;
    setTimeout(() => (going.current = false), 700);
  };
  return (
    <div className="task" role="group" aria-label="Claude asks" ref={box} tabIndex={-1} onKeyDown={typed}>
      {q.steps.length > 0 && (
        <ol className="tasksteps">
          {q.steps.map((s) => (
            <li key={s.name} className={s.done ? "done" : ""}>
              {s.done && "✓ "}
              {s.name}
            </li>
          ))}
        </ol>
      )}
      {q.title && <h2>{q.title}</h2>}
      {q.about.length > 0 && <pre>{q.about.join("\n")}</pre>}
      <div className="tchoices">
        {q.choices
          .filter((c) => !c.own)
          .map((c, i) => (
            <button key={c.key ?? c.text} role={c.checked === null ? undefined : "checkbox"} aria-checked={c.checked ?? undefined} className={c.at ? "at" : ""} onClick={() => choose(c.key ? c.key - 1 : i)}>
              {c.key === null ? null : c.checked === null ? <kbd>{c.key}</kbd> : <span className={`tick ${c.checked ? "on" : ""}`}>{c.checked && "✓"}</span>}
              <span>
                {c.text}
                {c.about && <small>{c.about}</small>}
              </span>
            </button>
          ))}
      </div>
      {q.more && (
        <p className="taskmore">
          {q.more} do not fit into its terminal.{" "}
          <button className="link" onClick={terminal}>
            Open the terminal
          </button>
        </p>
      )}
      {(keys || !q.choices.length) && (
        <div className="tkeys">
          {KEYS.map(([key, text, label]) => (
            <button key={label} className="btn" aria-label={label} onClick={() => press(key)}>
              {text}
            </button>
          ))}
        </div>
      )}
      <div className="taskend">
        <button className="btn ghost" onClick={() => press("escape")}>
          Cancel
        </button>
        {q.choices.some((c) => c.own) && (
          <button className="btn ghost" title="Closes the question, and your next message is the answer" onClick={write}>
            Answer in my own words
          </button>
        )}
        {q.choices.length > 0 && (
          <button className="btn ghost" aria-expanded={keys} onClick={() => setKeys(!keys)}>
            Keys
          </button>
        )}
        {!q.choices.length && (
          <button className="btn ghost" onClick={terminal}>
            Open the terminal
          </button>
        )}
        <span className="grow" />
        {lists && (
          <button className="btn pri" onClick={() => press("enter")}>
            Choose “{q.choices[marked]?.text}”
          </button>
        )}
        {q.steps.length > 0 && (
          <button className="btn" onClick={() => press("left")}>
            Back
          </button>
        )}
        {ticks && (
          <button className="btn pri" onClick={() => void goOn()}>
            {q.end?.submits ? "Submit" : "Next"}
          </button>
        )}
      </div>
    </div>
  );
}

/** Claude waits, but its screen shows no question that is understood here. */
export function Waits({ terminal }: { terminal(): void }) {
  return (
    <div className="twaits" role="status">
      <span className="grow">Claude waits for you. Its question can only be seen in the terminal.</span>
      <button className="btn pri" onClick={terminal}>
        Open the terminal
      </button>
    </div>
  );
}

const MODELS: [string, string][] = [
  ["opus", "Opus"],
  ["sonnet", "Sonnet"],
  ["haiku", "Haiku"],
];
const EFFORTS = ["low", "medium", "high", "xhigh", "max"];
export function ModelButton({ name, effort, say, disabled }: { name: string; effort: string | null; say(text: string): void; disabled: boolean }) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: Event) => {
      if (e instanceof KeyboardEvent ? e.key === "Escape" : !box.current?.contains(e.target as Node)) {
        setOpen(false);
        if (e instanceof KeyboardEvent) e.stopPropagation();
      }
    };
    addEventListener("pointerdown", away, true);
    addEventListener("keydown", away, true);
    return () => {
      removeEventListener("pointerdown", away, true);
      removeEventListener("keydown", away, true);
    };
  }, [open]);
  const pick = (text: string) => {
    setOpen(false);
    say(text);
  };
  return (
    <div className="tpop" ref={box}>
      <button className="btn ghost" data-does="model" data-model aria-haspopup="dialog" aria-expanded={open} disabled={disabled} title="Model and effort" onClick={() => setOpen(!open)}>
        {name}
        {effort && <span className="mut teffort">{effort}</span>}
      </button>
      {open && (
        <div role="dialog" aria-label="Model and effort">
          <h3>Model</h3>
          {MODELS.map(([id, label]) => (
            <button key={id} aria-pressed={name.startsWith(label)} onClick={() => pick(`/model ${id}`)}>
              {label}
              {name.startsWith(label) && <Icon name="check" />}
            </button>
          ))}
          <button onClick={() => pick("/model")}>All models…</button>
          <h3>Effort, for new chats too</h3>
          <div className="tefforts">
            {EFFORTS.map((e) => (
              <button key={e} aria-pressed={e === effort} onClick={() => pick(`/effort ${e}`)}>
                {e}
              </button>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
