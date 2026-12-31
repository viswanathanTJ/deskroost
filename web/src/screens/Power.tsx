import "./power.css";
import { type ReactNode, useEffect, useRef, useState } from "react";
import type { Action, AwakeOption, Display, Keep, Rule, Schedule, State, When } from "../power";
import { ask, chatsNow, Countdown, send, useNow } from "../powerParts";
import {
  ACTIONS,
  awakeText,
  blind,
  type ChatsNow,
  DAYS,
  moment,
  outcomeText,
  refused,
  scheduleName,
  tags,
  wall,
} from "../powerText";
import { useApp, useCurrentPc, usePcData, windowsOf } from "../state";
import { Dialog, DialogHead, Icon, Switch, toast, focusFirst } from "../ui";

type Open =
  | { kind: "now"; action: Action }
  | { kind: "run"; schedule: Schedule }
  | { kind: "edit"; schedule: Schedule }
  | { kind: "menu"; schedule: Schedule; at: HTMLElement }
  | { kind: "delete"; schedule: Schedule }
  | null;

export function Power() {
  const pc = useCurrentPc();
  const { power, chats } = usePcData();
  const [open, setOpen] = useState<Open>(null);
  const online = !!pc?.online;
  useEffect(() => {
    if (!online) return;
    const refresh = () => void ask({ do: "refresh" });
    refresh();
    const timer = setInterval(refresh, 20_000);
    return () => clearInterval(timer);
  }, [online, pc?.id]);
  const close = () => setOpen(null);
  const ready = online && power;
  const now = chatsNow(chats);
  return (
    <div className="scr">
      <div className="shead">
        <h1 className="only-d">Power</h1>
        {pc && <span className="fg2 ell">{pc.name}</span>}
        <span className="grow" />
      </div>
      <div className="sbody">
        {!ready ? (
          <div className="empty">{online || !pc ? "Loading…" : `${pc.name} is offline. Its schedules keep running if it is on.`}</div>
        ) : (
          <div className="maxw2">
            {power.pending.map((p) => (
              <Countdown key={p.id} p={p} />
            ))}
            <KeepAwake key={pc.id} state={power} chats={now} pc={pc.name} />
            <h2>Now</h2>
            {power.runs_hub && <HubNote pc={pc.name} />}
            <Refused state={power} pc={pc.name} />
            <Tiles state={power} onPick={(action) => setOpen({ kind: "now", action })} />
            {power.display && <Screen display={power.display} pc={pc.name} />}
            <div className="row pw-head">
              <h2 className="grow">Schedules</h2>
              <button className="btn pri" onClick={() => setOpen({ kind: "edit", schedule: FRESH })}>
                <Icon name="plus" />
                Add schedule
              </button>
            </div>
            <Schedules state={power} chats={now} pc={pc.name} onOpen={setOpen} />
            <h2>Turning on again</h2>
            <div className="srows">
              <Row title="Wake at a set time" help="Not built. It needs a small helper that runs as administrator, because only that may set the wake clock." />
              <Row
                title="Wake from another device"
                help="Not built. It needs a network cable on this PC and a second PC that is on in the same home network. Tailscale alone cannot wake a PC."
              />
            </div>
            <h2>History</h2>
            <History state={power} />
          </div>
        )}
      </div>
      {ready && open?.kind === "menu" && <Menu {...open} onOpen={setOpen} onClose={close} />}
      {ready && open?.kind === "edit" && <Editor start={open.schedule} state={power} chats={now} onClose={close} />}
      {ready && open?.kind === "delete" && <Delete schedule={open.schedule} onClose={close} />}
      {ready && (open?.kind === "now" || open?.kind === "run") && (
        <Confirm
          action={open.kind === "now" ? open.action : open.schedule.action}
          schedule={open.kind === "run" ? open.schedule : null}
          state={power}
          chats={now}
          pc={pc.name}
          onClose={close}
        />
      )}
    </div>
  );
}

function Row(p: { title: ReactNode; help?: ReactNode; on?: boolean; className?: string; children?: ReactNode; full?: ReactNode }) {
  return (
    <div className={`srow ${p.on ? "on" : ""} ${p.className ?? ""}`}>
      <span className="sl">
        <span className="st1">{p.title}</span>
        {p.help && <small>{p.help}</small>}
      </span>
      <span className="sc">{p.children}</span>
      {p.full && <div className="sfull">{p.full}</div>}
    </div>
  );
}

// ------------------------------------------------------------ keep awake

const CHOICES: [string, Keep][] = [
  ["30 min", { mode: "minutes", minutes: 30 }],
  ["1 h", { mode: "minutes", minutes: 60 }],
  ["2 h", { mode: "minutes", minutes: 120 }],
];

function KeepAwake({ state, chats, pc }: { state: State; chats: ChatsNow; pc: string }) {
  const now = useNow(5000);
  const { awake: a, others, zone } = state;
  const [time, setTime] = useState(a.keep?.mode === "time" ? a.keep.time : "18:00");
  const keep = (keep: Keep | null) => void send({ do: "awake", keep });
  const chosen = (k: Keep) =>
    !!a.keep && a.keep.mode === k.mode && (k.mode !== "minutes" || (a.keep.mode === "minutes" && a.keep.minutes === k.minutes));
  const chip = (label: string, k: Keep) => (
    <button key={label} className="chip" aria-pressed={chosen(k)} onClick={() => keep(k)}>
      {label}
    </button>
  );
  const option = (name: AwakeOption, on: boolean, title: string, help: ReactNode) => (
    <Row title={title} help={help}>
      <Switch on={on} label={title} onChange={(on) => void send({ do: "set", option: name, on })} />
    </Row>
  );
  const setUntil = () => {
    if (time && a.keep?.mode === "time" && a.keep.time !== time) keep({ mode: "time", time });
  };
  const why = blind(chats);
  const broken = !a.held && a.problem && (a.keep || a.auto);
  return (
    <>
      <h2>Keep awake</h2>
      <div className="srows">
        <Row
          title={`Keep ${pc} awake`}
          on={!!a.keep || a.held}
          help={broken ? "Switched on, but not in force. The reason is below." : awakeText(a, chats, pc, zone, now)}
          full={
            <div className="row" role="group" aria-label="How long">
              {CHOICES.map(([label, k]) => chip(label, k))}
              {chip("Until a time", { mode: "time", time })}
              {a.keep?.mode === "time" && (
                <input
                  className="inp pw-time"
                  type="time"
                  aria-label="Keep awake until"
                  value={time}
                  onChange={(e) => setTime(e.target.value)}
                  onBlur={setUntil}
                  onKeyDown={(e) => e.key === "Enter" && setUntil()}
                />
              )}
              {(!why || a.keep?.mode === "chats") && chip("Until all Claude chats finish", { mode: "chats" })}
              {chip("Until I turn it off", { mode: "forever" })}
            </div>
          }
        >
          <Switch on={!!a.keep} label={`Keep ${pc} awake`} onChange={(on) => keep(on ? { mode: "minutes", minutes: 60 } : null)} />
        </Row>
        {why && !chats.hooks && !a.auto ? (
          <Row title="Keep awake while a Claude chat is running" help={`Not possible yet, and neither is "until all chats finish". ${why}`} />
        ) : (
          option(
            "auto",
            a.auto,
            "Keep awake while a Claude chat is running",
            why ? `${chats.hooks ? "Starts and stops by itself, for chats that report their state." : "Does not work now."} ${why}` : "Starts and stops by itself. A chat that waits for your answer counts as running.",
          )
        )}
        {a.screen_unsupported ? (
          <Row title="Also keep the screen on" help="Not possible on GNOME, which ignores the system lock that DeskRoost holds. The screen may dim and lock; the PC stays awake." />
        ) : (
          option("screen", a.screen, "Also keep the screen on", "Off: the screen may still dim and lock.")
        )}
        {a.battery && (
          <>
            {option("lid", a.lid, "Keep awake with the lid closed", "The PC gets hot in a bag and the battery drains faster.")}
            {option(
              "low_battery",
              a.low_battery,
              "On battery, stop below 20%",
              `Battery ${a.battery.percent}%, ${a.battery.in_use ? "in use now" : "on the charger"}.`,
            )}
          </>
        )}
        {others.length > 0 && (
          <Row
            title={`Something else keeps ${pc} awake`}
            help={`${others.map((o) => (o.why ? `${o.name} (${o.why})` : o.name)).join(", ")}. It is not stopped from here.`}
          >
            <span className="tag">{others.length === 1 ? "1 program" : `${others.length} programs`}</span>
          </Row>
        )}
      </div>
      {a.problem && (
        <div className="note warn" role="status">
          <Icon name="warn" />
          <span className="pw-note">
            <span>
              {broken && <b>{pc} may fall asleep. </b>}
              {a.problem}
            </span>
          </span>
        </div>
      )}
      <p className="hint">Keep awake blocks sleep only. A scheduled power off still runs, unless its own rule for running chats holds it.</p>
    </>
  );
}

// ------------------------------------------------------------ now

const HubNote = ({ pc }: { pc: string }) => (
  <div className="note warn">
    <Icon name="warn" />
    <span>
      <b>{pc} runs the DeskRoost hub.</b> While it is off or asleep, DeskRoost is offline for every PC and cannot turn it back on.
    </span>
  </div>
);

/** What the system will not let DeskRoost do, and the command that allows it. */
function Refused({ state, pc }: { state: State; pc: string }) {
  const { can } = state;
  const shown = can.fix !== null;
  // The command runs in a terminal, so nothing tells this page when it is done.
  useEffect(() => {
    if (!shown) return;
    const again = window.setInterval(() => document.visibilityState === "visible" && void send({ do: "refresh" }), 5000);
    return () => clearInterval(again);
  }, [shown]);
  if (!can.fix) return null;
  const { fix } = can;
  const names = [refused(can.power_off) && "power off", refused(can.restart) && "restart", refused(can.suspend) && "suspend"].filter(Boolean);
  const copy = () =>
    navigator.clipboard.writeText(fix).then(
      () => toast("Command copied.", "ok"),
      () => toast("Copying was blocked. Select the text instead.", "err"),
    );
  return (
    <div className="note warn">
      <Icon name="lock" />
      <div className="pw-note">
        <span>
          <b>{names.length ? `The system will refuse: ${names.join(", ")}.` : "The system refused to keep this PC awake."}</b> DeskRoost runs in the
          background and cannot enter an administrator password. To allow it, run this once in a terminal on {pc}. This box goes away by itself within half a minute:
        </span>
        <pre className="code" tabIndex={0} aria-label="Command">
          {fix}
        </pre>
        <span>
          <button className="btn" onClick={() => void copy()}>
            <Icon name="copy" />
            Copy command
          </button>{" "}
          <button className="btn" onClick={() => void send({ do: "refresh" })}>
            <Icon name="refresh" />
            Check again
          </button>
        </span>
      </div>
    </div>
  );
}

function Tiles({ state, onPick }: { state: State; onPick(a: Action): void }) {
  const { can } = state;
  const missing = (a: Action) => a !== "lock" && can[a] === "missing";
  const all = (Object.keys(ACTIONS) as Action[]).filter((a) => !missing(a));
  return (
    <>
      <div className={`pbigs ${all.length === 3 ? "three" : ""}`}>
        {all.map((a) => (
          <button key={a} className="pbig" onClick={() => onPick(a)}>
            <Icon name={ACTIONS[a].icon} />
            <b>{ACTIONS[a].name}</b>
          </button>
        ))}
      </div>
      {missing("suspend") && <p className="hint">This PC cannot suspend.</p>}
    </>
  );
}

/** The times that GNOME itself offers, in seconds. */
const BLANK = [60, 120, 180, 240, 300, 480, 600, 720, 900, 0];
const blankText = (s: number) => (s === 0 ? "Never" : s % 60 ? `${s} seconds` : s === 60 ? "1 minute" : `${s / 60} minutes`);

function Screen({ display: d, pc }: { display: Display; pc: string }) {
  const [busy, setBusy] = useState(false);
  const turn = async () => {
    setBusy(true);
    await send({ do: "screen", on: d.off }, d.off ? "The screen is on." : d.locks ? "The screen is off and locked." : "The screen is off.");
    setBusy(false);
  };
  const times = BLANK.includes(d.blank_after) ? BLANK : [d.blank_after, ...BLANK];
  const off = d.locks
    ? "Also locks it, as this PC is set. Then it can only be unlocked there, with the password."
    : "Programs go on. It is not locked: a key or the mouse there turns it on again, and so do you from here.";
  return (
    <>
      <h2>Screen</h2>
      <div className="srows">
        <Row title={d.locked ? "The screen is locked" : d.off ? "The screen is off" : "The screen is on"} help={d.locked ? `Unlock it at ${pc}, with the password.` : d.off ? `People near ${pc} see the desktop when you turn it on.` : off}>
          {!d.locked && (
            <button className="btn" disabled={busy} onClick={() => void turn()}>
              <Icon name="monitor" /> {d.off ? "Turn on" : "Turn off"}
            </button>
          )}
        </Row>
        <Row title="Turn off by itself" help="After this time without use. The same setting as Screen Blank in the settings of the PC.">
          <select className="inp" aria-label="Turn the screen off after" value={d.blank_after} onChange={(e) => void send({ do: "blank_after", seconds: Number(e.target.value) })}>
            {times.map((s) => (
              <option key={s} value={s}>
                {blankText(s)}
              </option>
            ))}
          </select>
        </Row>
      </div>
    </>
  );
}

function Confirm(p: { action: Action; schedule: Schedule | null; state: State; chats: ChatsNow; pc: string; onClose(): void }) {
  const { action, schedule, chats, pc } = p;
  const phone = useApp((s) => s.phone);
  const tabs = windowsOf(usePcData().tmux).length;
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const { name } = ACTIONS[action];
  const run = async () => {
    if (busy) return;
    setBusy(true);
    const failed = await ask(schedule ? { do: "run", id: schedule.id, phone } : { do: "now", action, phone });
    setBusy(false);
    if (failed) return setProblem(failed);
    toast(schedule?.warn_minutes ? `${name} in ${schedule.warn_minutes} min.` : action === "lock" ? `${pc} is locked.` : `${name} started.`, "ok");
    p.onClose();
  };
  const ends = action === "power_off" || action === "restart";
  return (
    <Dialog label={`${name} ${pc}`} onClose={p.onClose}>
      <DialogHead title={`${name} ${pc}?`} onClose={p.onClose} />
      <div className="db">
        {schedule && (
          <p>
            {schedule.warn_minutes ? `It runs after a warning of ${schedule.warn_minutes} min` : "It runs at once"} and does not wait for chats or people.
          </p>
        )}
        {action === "lock" ? (
          <p className="fg2">The screen locks. Chats and terminals keep running.</p>
        ) : (
          <>
            {chats.running.length > 0 && (
              <div>
                <p>{ends ? "These Claude chats are in progress and will be stopped:" : "These Claude chats are in progress and pause until the PC wakes:"}</p>
                <ul className="pw-list">
                  {chats.running.map((c, i) => (
                    <li key={i}>{c}</li>
                  ))}
                </ul>
              </div>
            )}
            {chats.silent.length > 0 && (
              <div>
                <p>These Claude chats are open. DeskRoost cannot tell whether they are working:</p>
                <ul className="pw-list">
                  {chats.silent.map((c, i) => (
                    <li key={i}>{c}</li>
                  ))}
                </ul>
              </div>
            )}
            {!chats.running.length && !chats.silent.length && <p className="fg2">No Claude chat is running.</p>}
            {ends && tabs > 0 && <p className="fg2">{tabs === 1 ? "The open terminal tab closes" : `All ${tabs} open terminal tabs close`}, with every program in {tabs === 1 ? "it" : "them"}.</p>}
            {action === "suspend" && p.state.awake.keep && <p className="fg2">Keep awake pauses for this and goes on after waking.</p>}
            {action !== "restart" && !p.state.runs_hub && <p className="fg2">DeskRoost cannot turn {pc} back on.</p>}
            {p.state.runs_hub && <HubNote pc={pc} />}
          </>
        )}
        {problem && (
          <div className="note err" role="alert">
            <Icon name="warn" />
            <span>{problem}</span>
          </div>
        )}
      </div>
      <div className="df">
        <button className="btn" ref={focusFirst} onClick={p.onClose}>
          Cancel
        </button>
        {phone ? (
          <Hold label={name} onDone={() => void run()} />
        ) : (
          <button className="btn dan fill" disabled={busy} onClick={() => void run()}>
            {name}
          </button>
        )}
      </div>
    </Dialog>
  );
}

/** The dialog closes under the finger, so letting go would press what lies below it. */
function swallowTap() {
  const swallow = (e: Event) => {
    e.preventDefault();
    e.stopPropagation();
  };
  const over = () => {
    removeEventListener("click", swallow, true);
    for (const e of ENDS) removeEventListener(e, later, true);
  };
  // The tap comes right after the finger leaves.
  const later = (e: Event) => (e.type === "pointerdown" ? over() : setTimeout(over, 100));
  addEventListener("click", swallow, true);
  for (const e of ENDS) addEventListener(e, later, true);
}
const ENDS = ["pointerup", "pointercancel", "pointerdown"];

function Hold({ label, onDone }: { label: string; onDone(): void }) {
  const [on, setOn] = useState(false);
  const timer = useRef(0);
  const stop = () => {
    clearTimeout(timer.current);
    setOn(false);
  };
  useEffect(() => () => clearTimeout(timer.current), []);
  return (
    <button
      className={`btn dan fill hold ${on ? "on" : ""}`}
      aria-label={`${label}. Press and hold for one second.`}
      onPointerDown={() => {
        stop();
        setOn(true);
        timer.current = window.setTimeout(() => {
          stop();
          swallowTap();
          onDone();
        }, 1000);
      }}
      onPointerUp={stop}
      onPointerLeave={stop}
      onPointerCancel={stop}
      onContextMenu={(e) => e.preventDefault()}
      // A keyboard or a screen reader cannot hold; it presses on purpose.
      onClick={(e) => e.detail === 0 && onDone()}
    >
      <i aria-hidden="true" />
      <span>Hold to {label.toLowerCase()}</span>
    </button>
  );
}

// ------------------------------------------------------------ schedules

const FRESH: Schedule = {
  id: 0,
  on: true,
  action: "power_off",
  when: { at: "daily", time: "23:30" },
  chat: "wait",
  user: "wait",
  cpu: "ignore",
  wait_minutes: 120,
  warn_minutes: 10,
};

function nextText({ schedule: s, next }: State["schedules"][number], state: State, chats: ChatsNow): string {
  if (!s.on) return "Off";
  if (state.pending.some((p) => p.schedule === s.id)) return "About to run";
  if (s.when.at === "chats") {
    const why = blind(chats);
    if (why) return `Cannot start. ${why}`;
    return chats.running.length ? "Next: after the last chat ends, once" : "Next: after a chat has run and ended, once";
  }
  return next ? `Next: ${moment(next, state.zone)}` : "Never";
}

function Schedules({ state, chats, pc, onOpen }: { state: State; chats: ChatsNow; pc: string; onOpen(o: Open): void }) {
  // Compared by the clock, because one zone can have two names.
  const now = Date.now();
  const elsewhere = wall(now, state.zone).time !== wall(now, null).time;
  if (!state.schedules.length) return <div className="empty">No schedules for {pc}. One can power it off at a time, or when all Claude chats have finished.</div>;
  return (
    <>
      <div className="srows">
        {state.schedules.map((planned) => {
          const s = planned.schedule;
          const name = scheduleName(s);
          const action = ACTIONS[s.action].name;
          return (
            <div className="srow sched" key={s.id}>
              <button className="sl" aria-label={`Edit schedule: ${name}`} onClick={() => onOpen({ kind: "edit", schedule: s })}>
                <span className={`st1 ${s.on ? "" : "mut"}`}>
                  <b>{action}</b> {name.slice(action.length + 1)}
                </span>
                <small>{nextText(planned, state, chats)}</small>
              </button>
              <span className="sc">
                <button
                  className="btn ghost icon"
                  aria-haspopup="dialog"
                  aria-label={`Run now or delete: ${name}`}
                  title="Run now, delete"
                  onClick={(e) => onOpen({ kind: "menu", schedule: s, at: e.currentTarget })}
                >
                  <Icon name="more" />
                </button>
                <Switch on={s.on} label={`${name}: on or off`} onChange={(on) => void send({ do: "turn", id: s.id, on })} />
              </span>
              <div className="sfull tags">
                {tags(s).map((t) => (
                  <span className="tag" key={t}>
                    {t}
                  </span>
                ))}
              </div>
            </div>
          );
        })}
      </div>
      {elsewhere && (
        <p className="hint">
          Times are on the clock of {pc} ({state.zone}).
        </p>
      )}
    </>
  );
}

function Menu({ schedule, at, onOpen, onClose }: { schedule: Schedule; at: HTMLElement; onOpen(o: Open): void; onClose(): void }) {
  return (
    <Dialog kind="pop" label="Schedule" anchor={at} onClose={onClose}>
      <DialogHead title={scheduleName(schedule)} onClose={onClose} />
      <div className="list" data-menu>
        <button className="li" onClick={() => onOpen({ kind: "edit", schedule })}>
          <Icon name="edit" />
          Edit
        </button>
        <button className="li" onClick={() => onOpen({ kind: "run", schedule })}>
          <Icon name={ACTIONS[schedule.action].icon} />
          Run now…
        </button>
        <button className="li c-red" onClick={() => onOpen({ kind: "delete", schedule })}>
          <Icon name="trash" />
          Delete…
        </button>
      </div>
    </Dialog>
  );
}

function Delete({ schedule, onClose }: { schedule: Schedule; onClose(): void }) {
  const run = async () => {
    if (await send({ do: "delete", id: schedule.id }, "Schedule deleted.")) onClose();
  };
  return (
    <Dialog label="Delete this schedule" onClose={onClose}>
      <DialogHead title="Delete this schedule?" onClose={onClose} />
      <div className="db">
        <p>{scheduleName(schedule)}.</p>
      </div>
      <div className="df">
        <button className="btn" ref={focusFirst} onClick={onClose}>
          Cancel
        </button>
        <button className="btn dan fill" onClick={() => void run()}>
          Delete
        </button>
      </div>
    </Dialog>
  );
}

const RULES: [Rule, string][] = [
  ["wait", "Wait"],
  ["skip", "Skip this run"],
  ["ignore", "Run anyway"],
];
const WHENS: [When["at"], string][] = [
  ["once", "Once, at a date and time"],
  ["daily", "Every day"],
  ["days", "On chosen weekdays"],
  ["after", "After a number of minutes"],
  ["chats", "When all Claude chats have finished"],
];

function Editor({ start, state, chats, onClose }: { start: Schedule; state: State; chats: ChatsNow; onClose(): void }) {
  const [s, setS] = useState(start);
  const w = start.when;
  // Kept while another kind is chosen, so that nothing typed is lost.
  const [time, setTime] = useState("time" in w ? w.time : "23:30");
  const [date, setDate] = useState(w.at === "once" ? w.date : wall(Date.now(), state.zone).date);
  const [days, setDays] = useState(w.at === "days" ? w.days : [0, 1, 2, 3, 4]);
  const [minutes, setMinutes] = useState(String(w.at === "after" ? w.minutes : 60));
  const [wait, setWait] = useState(String(start.wait_minutes));
  const [warn, setWarn] = useState(String(start.warn_minutes));
  const [problem, setProblem] = useState<string | null>(null);
  const kind = s.when.at;
  const set = (change: Partial<Schedule>) => setS({ ...s, ...change });

  const when = (at: When["at"]): When => {
    switch (at) {
      case "once":
        return { at, date, time };
      case "daily":
        return { at, time };
      case "days":
        return { at, days, time };
      case "after":
        return { at, minutes: whole(minutes) };
      case "chats":
        return { at };
    }
  };
  const save = async (e: React.FormEvent) => {
    e.preventDefault();
    const schedule = { ...s, when: when(kind), wait_minutes: whole(wait), warn_minutes: whole(warn) };
    // An edited one that ran is wanted again.
    if (!s.on && kind === "once") schedule.on = true;
    const failed = await ask({ do: "save", schedule });
    if (failed) return setProblem(failed);
    toast(`Saved: ${scheduleName(schedule)}.`, "ok");
    onClose();
  };
  const pick = <T extends string>(label: string, value: T, options: [T, string][], onPick: (v: T) => void) => (
    <label className="frm">
      <span>{label}</span>
      <select className="inp" value={value} onChange={(e) => onPick(e.target.value as T)}>
        {options.map(([v, text]) => (
          <option key={v} value={v}>
            {text}
          </option>
        ))}
      </select>
    </label>
  );
  const number = (label: string, value: string, min: number, max: number, onValue: (v: string) => void, unit: string) => (
    <label className="frm">
      <span>{label}</span>
      <span className="row">
        <input className="inp pw-num" type="number" inputMode="numeric" required min={min} max={max} step={1} value={value} onChange={(e) => onValue(e.target.value)} />
        <span className="fg2">{unit}</span>
      </span>
    </label>
  );
  const why = blind(chats);
  return (
    <Dialog label="Schedule" onClose={onClose}>
      <DialogHead title={s.id ? "Edit schedule" : "Add schedule"} onClose={onClose} />
      <form className="pw-form" onSubmit={(e) => void save(e)}>
        <div className="db">
          {pick<Action>(
            "What",
            s.action,
            [
              ["power_off", "Power off"],
              ["restart", "Restart"],
              ["suspend", "Suspend"],
            ],
            (action) => set({ action }),
          )}
          {pick("When", kind, WHENS, (at) => set({ when: when(at) }))}
          {kind === "once" && (
            <label className="frm">
              <span>Date</span>
              <input className="inp" type="date" required value={date} onChange={(e) => setDate(e.target.value)} />
            </label>
          )}
          {kind === "days" && (
            <div className="frm" role="group" aria-label="Days">
              <span>Days</span>
              <div className="row wrap">
                {DAYS.map((name, d) => (
                  <button
                    key={name}
                    type="button"
                    className="chip"
                    aria-pressed={days.includes(d)}
                    onClick={() => setDays(days.includes(d) ? days.filter((x) => x !== d) : [...days, d].sort())}
                  >
                    {name}
                  </button>
                ))}
              </div>
            </div>
          )}
          {(kind === "once" || kind === "daily" || kind === "days") && (
            <label className="frm">
              <span>Time{state.zone ? ` (${state.zone})` : ""}</span>
              <input className="inp" type="time" required value={time} onChange={(e) => setTime(e.target.value)} />
            </label>
          )}
          {kind === "after" && number("Minutes", minutes, 1, 1440, setMinutes, "min from saving, once")}
          {kind === "chats" && (
            <p className={why ? "note warn" : "hint"}>
              {why && <Icon name="warn" />}
              {why ? `This cannot start now. ${why}` : "Runs once, after a chat has run and the last one has finished. Then it switches itself off."}
            </p>
          )}
          <h3>If the PC is in use</h3>
          {kind !== "chats" && pick("A Claude chat is running", s.chat, RULES, (chat) => set({ chat }))}
          {kind !== "chats" && why && s.chat !== "ignore" && (
            <p className="note warn">
              <Icon name="warn" />
              <span>{why} It counts as running for this rule.</span>
            </p>
          )}
          {pick("Someone is using the PC", s.user, RULES, (user) => set({ user }))}
          {pick("The processor is busy (50% or more)", s.cpu, RULES, (cpu) => set({ cpu }))}
          {number("Wait at most", wait, 5, 720, setWait, "min, then skip")}
          <h3>Warning</h3>
          {number("Warn before it runs", warn, 0, 120, setWarn, "min, with Postpone and Cancel")}
        </div>
        {problem && (
          <div className="note err pw-problem" role="alert">
            <Icon name="warn" />
            <span>{problem}</span>
          </div>
        )}
        <div className="df">
          <button type="button" className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn pri">Save schedule</button>
        </div>
      </form>
    </Dialog>
  );
}
const whole = (text: string) => Math.max(0, Math.round(Number(text) || 0));

// ------------------------------------------------------------ history

function History({ state }: { state: State }) {
  if (!state.history.length) return <div className="empty">Nothing yet.</div>;
  return (
    <div className="srows">
      {state.history.map((e, i) => (
        <Row
          key={`${e.at} ${i}`}
          className="hrow"
          title={
            <>
              <b>{ACTIONS[e.action].name}</b> <span className="fg2">· {e.by}</span>
            </>
          }
          help={<span className={e.outcome === "failed" ? "c-red" : ""}>{outcomeText(e)}</span>}
        >
          <span className="fg2 num hwhen">{moment(e.at, state.zone)}</span>
        </Row>
      ))}
    </div>
  );
}
