import { useEffect, useId, useRef, useState } from "react";
import {
  ACCOUNT_RULES,
  act,
  type AlertEvent,
  type AlertsView,
  call,
  clock,
  type Kind,
  load,
  NAME,
  NEWS,
  OPENS,
  type Previews,
  type Quiet,
  readClock,
  type Rule,
  ruleFor,
  type RuleId,
  ruleText,
  UNIT,
  useAlerts,
} from "../alerts";
import { go, selectPc, useApp, useCurrentPc } from "../state";
import { Dialog, DialogHead, Icon, Segments, Switch } from "../ui";
import { Channels } from "./alertsChannels";
import { Setup } from "./alertsSetup";
import "./alerts.css";

type Tab = "rules" | "channels" | "history" | "bot";
export type StartSetup = (kind: Kind | null, edit?: boolean) => void;

const RULES: { id: RuleId; name: string; about: string; why: string }[] = [
  {
    id: "ram",
    name: "RAM is nearly full",
    about: "RAM in use on the PC",
    why: "90% for 5 min. Short peaks during builds are normal. Five minutes at 90% means swap is next.",
  },
  {
    id: "process",
    name: "One process uses a lot of RAM",
    about: "Any single process",
    why: "8 GB for 10 min. That is larger than any one Claude chat should be, so it points at a runaway test, a VM or a leak. Ten minutes skips short builds.",
  },
  {
    id: "cpu",
    name: "CPU is busy",
    about: "CPU use of the whole PC",
    why: "Off. All cores busy is normal during builds and training. If you want it: 90% for 10 min.",
  },
  {
    id: "drive",
    name: "A drive is nearly full",
    about: "Any drive",
    why: "90%. Below 10% free, builds and containers start to fail. A full drive stays full, so it repeats after 6 h.",
  },
  {
    id: "swap",
    name: "Swap is filling up",
    about: "Swap space in use",
    why: "50% for 5 min. By then the PC is already slow, and Linux may stop a process next.",
  },
  {
    id: "heat",
    name: "CPU is hot",
    about: "CPU temperature",
    why: "85 °C for 2 min. Most CPUs slow down only above this, but it is high enough to suggest a fan or dust problem.",
  },
  {
    id: "upload",
    name: "Upload is unusually high",
    about: "Upload over Wi-Fi and cable",
    why: "Off. Uploads vary a lot. Useful to catch a runaway sync or backup: 50 Mbit/s for 10 min.",
  },
  {
    id: "offline",
    name: "PC is offline",
    about: "The hub cannot reach the PC",
    why: "2 min. Longer than a Wi-Fi change, short enough to matter while chats run.",
  },
  {
    id: "waiting",
    name: "A Claude chat needs your input",
    about: "A question or a permission request, in any chat",
    why: "After 1 min. What you answer at once sends nothing. 0 tells you every time, within 15 seconds.",
  },
  {
    id: "done",
    name: "A Claude chat finished its task",
    about: "Sent once, when a chat stops working and is ready for the next task",
    why: "2 min of work or more. Shorter answers come while you still look at the chat. 0 tells you about every answer.",
  },
  {
    id: "five_hour",
    name: "5-hour limit is nearly used",
    about: "Each Claude account, all PCs together",
    why: "80%. Leaves about an hour to finish or switch account.",
  },
  {
    id: "weekly",
    name: "Weekly limit is nearly used",
    about: "Each Claude account, all PCs together",
    why: "80%, and again at 95%. The first helps to plan. The second means: do not start big tasks.",
  },
  {
    id: "forecast",
    name: "Forecast: limit runs out before reset",
    about: "Weekly limit, at the average pace since the week began",
    why: "6 h early. Smaller gaps usually close with a break.",
  },
  {
    id: "reset",
    name: "Limit was reset, you can continue",
    about: "Sent once, only after a limit was used up",
    why: "On. It never comes unless you had used up a limit.",
  },
];
const ruleName = (id: RuleId) => RULES.find((r) => r.id === id)?.name ?? id;

export function Alerts() {
  const { view, failed } = useAlerts();
  const [tab, setTab] = useState<Tab>("rules");
  const [setup, setSetup] = useState<{ kind: Kind | null; edit: boolean } | null>(null);
  const [channel, setChannel] = useState<Kind>("telegram");
  useEffect(() => {
    void load();
    const timer = setInterval(() => {
      if (document.visibilityState === "visible") void load();
    }, 10_000);
    return () => clearInterval(timer);
  }, []);
  const head = useRef<HTMLDivElement>(null);
  useEffect(() => {
    // On a phone the tabs are wider than the screen.
    head.current?.querySelector(".seg [aria-pressed=true]")?.scrollIntoView({ inline: "center", block: "nearest" });
  }, [tab]);
  const start: StartSetup = (kind, edit = false) => setSetup({ kind, edit });
  return (
    <div className="scr">
      <div className="shead" ref={head}>
        <h1 className="only-d">Alerts</h1>
        <Segments<Tab>
          label="Section"
          value={tab}
          options={[
            ["rules", "Rules"],
            ["channels", "Channels"],
            ["history", view?.active ? `History · ${view.active} active` : "History"],
            ["bot", "Bot and privacy"],
          ]}
          onChange={setTab}
        />
        <span className="grow" />
        {tab === "channels" && view && (
          <button className="btn pri" aria-label="Add channel" onClick={() => start(null)}>
            <Icon name="plus" />
            Add channel
          </button>
        )}
      </div>
      {failed && (
        <p className="note warn alerts-note" role="alert">
          <Icon name="warn" />
          {failed}
        </p>
      )}
      {view?.other && (
        <p className="note alerts-note">
          <Icon name="help" />
          <span>
            {view.other.sends ? "Alerts now come from " : "Alerts come from here now, because this hub cannot be reached: "}
            <b>{view.other.address.replace("https://", "")}</b>
            {view.other.sends && ". This hub takes over when that one is away, so set up your channels and phone here too."}
          </span>
        </p>
      )}
      {!view ? (
        !failed && <div className="empty">Loading…</div>
      ) : tab === "rules" ? (
        <Rules view={view} start={start} />
      ) : tab === "channels" ? (
        <Channels view={view} chosen={channel} choose={setChannel} start={start} />
      ) : tab === "history" ? (
        <History active={view.active} />
      ) : (
        <Bot view={view} start={start} />
      )}
      {setup && view && (
        <Setup
          {...setup}
          view={view}
          onClose={() => setSetup(null)}
          onSaved={(kind) => {
            setSetup(null);
            setChannel(kind);
            setTab("channels");
          }}
        />
      )}
    </div>
  );
}

// ------------------------------------------------------------ rules

const working = (v: AlertsView, r: Rule) => v.channels.filter((c) => c.state === "ok" && r.channels.includes(c.kind));

function Rules({ view, start }: { view: AlertsView; start: StartSetup }) {
  const phone = useApp((s) => s.phone);
  const pcs = useApp((s) => s.pcs);
  const pc = useCurrentPc();
  const [everywhere, setEverywhere] = useState(true);
  const [chosen, setChosen] = useState<RuleId>("ram");
  const [open, setOpen] = useState(false);
  const several = pcs.length > 1;
  const set = (rule: RuleId, value: Rule) =>
    act("/rule", { pc: !everywhere && !ACCOUNT_RULES.includes(rule) ? pc?.id : null, rule, value });
  const why = (id: RuleId) => view.cannot[ACCOUNT_RULES.includes(id) ? "" : (pc?.id ?? "-")]?.[id];
  const row = ({ id, name }: (typeof RULES)[number]) => {
    const r = ruleFor(view, pc?.id ?? null, id);
    const to = working(view, r);
    const cannot = r.on ? why(id) : undefined;
    const names = to.map((c) => NAME[c.kind] + (c.muted_until ? " (muted)" : ""));
    const who = names.length > 3 ? `${names.slice(0, 2).join(", ")} and ${names.length - 2} more` : names.join(", ");
    return (
      <div className={`li rrow ${chosen === id && !phone ? "sel" : ""}`} key={id}>
        <button
          className="two alerts-pick"
          aria-current={chosen === id && !phone}
          onClick={() => {
            setChosen(id);
            setOpen(true);
          }}
        >
          <span className={r.on ? "" : "mut"}>{name}</span>
          <small>
            {ruleText(id, r)}
            {r.on &&
              (to.length ? (
                ` · ${who}`
              ) : (
                <>
                  {" · "}
                  <span className="c-amber">no working channel</span>
                </>
              ))}
            {several && view.own[pc?.id ?? ""]?.[id] && ` · only on ${pc?.name}`}
          </small>
          {cannot && <small className="c-amber">{cannot}</small>}
        </button>
        <Switch on={r.on} label={name} onChange={(on) => void set(id, { ...r, on })} />
      </div>
    );
  };
  const editor = (
    <Editor
      key={`${pc?.id} ${chosen}`}
      id={chosen}
      view={view}
      pc={pc?.id ?? null}
      scope={ACCOUNT_RULES.includes(chosen) || !several ? null : everywhere ? "all PCs" : `only ${pc?.name}`}
      cannot={why(chosen)}
      set={set}
      suggest={() => act("/suggested", { pc: everywhere ? null : pc?.id, rule: chosen }, "Back to the suggested values.")}
      start={(kind) => {
        setOpen(false);
        start(kind);
      }}
    />
  );
  return (
    <div className="md2">
      <div>
        <div className="sec row wrap">
          <span className="two alerts-scope">
            <b>Rules for {pc?.name ?? "this PC"}</b>
            {several && <small>{everywhere ? "Changes apply to all PCs." : `Changes apply to ${pc?.name} only.`}</small>}
          </span>
          {several && (
            <span className="row">
              <span className="fg2">Apply to all PCs</span>
              <Switch on={everywhere} label="Apply rule changes to all PCs" onChange={setEverywhere} />
            </span>
          )}
        </div>
        <div className="list">
          {RULES.filter((r) => !ACCOUNT_RULES.includes(r.id)).map(row)}
          <div className="li head">Claude account limits · all PCs together</div>
          {RULES.filter((r) => ACCOUNT_RULES.includes(r.id)).map(row)}
        </div>
      </div>
      {!phone && <div className="det">{editor}</div>}
      {phone && open && (
        <Dialog label={ruleName(chosen)} onClose={() => setOpen(false)}>
          <DialogHead title={ruleName(chosen)} onClose={() => setOpen(false)} />
          <div className="alerts-sheet">{editor}</div>
        </Dialog>
      )}
    </div>
  );
}

function Editor(p: {
  id: RuleId;
  view: AlertsView;
  pc: string | null;
  scope: string | null;
  cannot?: string;
  set(rule: RuleId, value: Rule): Promise<boolean>;
  suggest(): Promise<boolean>;
  start: StartSetup;
}) {
  const phone = useApp((s) => s.phone);
  const about = RULES.find((r) => r.id === p.id);
  const r = ruleFor(p.view, p.pc, p.id);
  const range = p.view.suggested[p.id].range;
  const set = (change: Partial<Rule>) => p.set(p.id, { ...r, ...change });
  const account = ACCOUNT_RULES.includes(p.id);
  const toggles = (k: Kind) => (r.channels.includes(k) ? r.channels.filter((c) => c !== k) : [...r.channels, k]);
  return (
    <div className="form">
      <div className="row">
        <span className="two alerts-scope">
          {!phone && <b>{about?.name}</b>}
          <small>
            {about?.about}
            {p.scope && ` · ${p.scope}`}
          </small>
        </span>
        <Switch on={r.on} label={`${about?.name}: on or off`} onChange={(on) => void set({ on })} />
      </div>
      {p.cannot && (
        <p className="note warn">
          <Icon name="warn" />
          {p.cannot}
        </p>
      )}
      {range && (
        <NumberField
          label={p.id === "forecast" ? "Alert when it runs out" : account ? "Alert at" : "Alert when above"}
          unit={p.id === "forecast" ? "h or more before the reset" : (UNIT[p.id] ?? "")}
          hint={p.id === "weekly" ? "A second message comes at 95%." : undefined}
          value={r.above}
          min={range[0]}
          max={range[1]}
          onChange={(above) => set({ above })}
        />
      )}
      {(!account || p.id === "forecast") && (
        <NumberField
          label={p.id === "offline" || p.id === "waiting" ? "After" : p.id === "done" ? "Only when it worked at least" : "It must last"}
          unit="min"
          hint={p.id === "offline" || p.id === "waiting" || p.id === "done" ? undefined : "Shorter peaks are ignored."}
          value={r.lasts}
          min={0}
          max={1440}
          onChange={(lasts) => set({ lasts })}
        />
      )}
      {r.on && !working(p.view, r).length && (
        <div className="note warn">
          <Icon name="warn" />
          <span className="alerts-stack">
            This alert has no working channel, so nobody is told.
            <button className="btn sm" onClick={() => p.start(null)}>
              Add a channel
            </button>
          </span>
        </div>
      )}
      <div className="frm" role="group" aria-label="Send to">
        <span>Send to</span>
        <div className="row wrap">
          {p.view.channels.map((c) =>
            c.state === "off" ? (
              <button className="chip" key={c.kind} onClick={() => p.start(c.kind)}>
                {NAME[c.kind]} <span className="mut">(set up)</span>
              </button>
            ) : (
              <button
                className="chip"
                key={c.kind}
                aria-pressed={r.channels.includes(c.kind)}
                onClick={() => void set({ channels: toggles(c.kind) })}
              >
                {NAME[c.kind]}
                {c.state === "failed" && <span className="c-red">(failing)</span>}
              </button>
            ),
          )}
        </div>
      </div>
      {!NEWS.includes(p.id) && (
        <details className="more">
          <summary>{account ? "More options: repeat" : 'More options: repeat and "back to normal"'}</summary>
          <div>
            <NumberField
              label="Repeat after"
              unit="min"
              hint={account ? "0 sends one message until the limit is reset." : "While it stays that way. 0 sends one message only."}
              value={r.repeat}
              min={0}
              max={1440}
              onChange={(repeat) => set({ repeat })}
            />
            {!account && (
              <div className="setrow alerts-flat">
                <span className="two">
                  <span>Send "back to normal"</span>
                  <small>One message when it is over.</small>
                </span>
                <Switch on={r.back} label="Send back to normal message" onChange={(back) => void set({ back })} />
              </div>
            )}
          </div>
        </details>
      )}
      <div className="note">
        <Icon name="help" />
        <span>
          <b>Suggested:</b> {about?.why}
        </span>
      </div>
      <div className="row wrap">
        <button className="btn" onClick={() => void p.suggest()}>
          Use the suggestion
        </button>
      </div>
    </div>
  );
}

function NumberField(p: {
  label: string;
  unit: string;
  hint?: string;
  value: number;
  min: number;
  max: number;
  onChange(v: number): Promise<boolean>;
}) {
  const [text, setText] = useState<string | null>(null);
  const [bad, setBad] = useState(false);
  const id = useId();
  const save = async () => {
    if (text === null) return;
    const v = Number(text);
    const wrong = text.trim() === "" || !Number.isInteger(v) || v < p.min || v > p.max;
    setBad(wrong);
    if (wrong) return;
    // On failure the saved value comes back.
    if (v !== p.value) await p.onChange(v);
    setText(null);
  };
  return (
    <div className="frm">
      <label htmlFor={id}>{p.label}</label>
      <span className="row">
        <input
          id={id}
          className="inp alerts-num"
          type="number"
          inputMode="numeric"
          min={p.min}
          max={p.max}
          value={text ?? p.value}
          aria-invalid={bad}
          aria-describedby={`${id}-hint`}
          onChange={(e) => setText(e.target.value)}
          onBlur={() => void save()}
          onKeyDown={(e) => {
            if (e.key === "Enter") void save();
          }}
        />
        <span className="fg2">{p.unit}</span>
      </span>
      <small id={`${id}-hint`} className={bad ? "c-red" : ""} role={bad ? "alert" : undefined}>
        {bad ? `Enter a whole number from ${p.min} to ${p.max}. It is not saved yet.` : p.hint}
      </small>
    </div>
  );
}

// ------------------------------------------------------------ history

const when = (at: number) => {
  const d = new Date(at);
  const today = d.toDateString() === new Date().toDateString();
  return d.toLocaleString([], {
    ...(today ? {} : { weekday: "short", day: "numeric", month: "short" }),
    hour: "2-digit",
    minute: "2-digit",
  });
};
function sentText(e: AlertEvent): string[] {
  const by = (state: AlertEvent["sent"][number]["state"]) => e.sent.filter((s) => s.state === state);
  const names = (list: AlertEvent["sent"]) => list.map((s) => NAME[s.channel]).join(", ");
  const out = [];
  if (by("sent").length) out.push(`sent to ${names(by("sent"))}`);
  if (by("held").length) out.push(`held for ${names(by("held"))} until quiet hours end`);
  if (by("summary").length) out.push(`in the summary to ${names(by("summary"))}`);
  if (by("other").length) out.push("sent by the other hub");
  if (by("muted").length) out.push(`${names(by("muted"))} muted`);
  if (by("waiting").length) out.push(`waiting for ${names(by("waiting"))}`);
  if (!e.sent.length) out.push("no channel");
  return out;
}

function History({ active }: { active: number }) {
  const pcs = useApp((s) => s.pcs);
  const [events, setEvents] = useState<AlertEvent[] | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [end, setEnd] = useState(false);
  const page = async (before?: number) => {
    const r = await call<AlertEvent[]>(`/history${before ? `?before=${before}` : ""}`);
    if (!r.ok) {
      setFailed(r.why);
      return;
    }
    setFailed(null);
    for (const e of r.value) e.text = e.text.replace(/\nAccount: .*$/, "");
    // The first page is asked for again and again; older pages stay below it.
    const oldest = r.value.at(-1)?.id ?? 0;
    setEvents((had) => (before ? [...(had ?? []), ...r.value] : [...r.value, ...(had ?? []).filter((e) => e.id < oldest)]));
    if (before || r.value.length < 50) setEnd(r.value.length < 50);
  };
  useEffect(() => {
    void page();
    const timer = setInterval(() => void page(), 10_000);
    return () => clearInterval(timer);
  }, [active]);
  if (!events) return <div className="empty">{failed ?? "Loading…"}</div>;
  if (!events.length) return <div className="empty">No alerts yet. They are listed here once a rule finds something.</div>;
  return (
    <div className="sbody">
      <div className="list">
        {events.map((e) => {
          const opens = e.rule && OPENS[e.rule];
          return (
            <div className="li alerts-event" key={e.id}>
              <span className={`badge ${e.state === "active" ? "c-red" : "mut"}`}>
                {e.state === "active" ? "◆ active" : e.state === "ended" ? "✓ over" : "• note"}
              </span>
              <span className="two">
                <span>{e.title}</span>
                <small className="fg2">{e.text.split("\n")[0]}</small>
                <small>
                  {[
                    when(e.at),
                    ...(e.reminders ? [`repeated ${e.reminders}×`] : []),
                    ...sentText(e),
                    ...(e.ended_at ? [`over at ${when(e.ended_at)}: ${e.how}`] : []),
                  ].join(" · ")}
                </small>
                {e.sent
                  .filter((s) => s.note && (s.state === "dropped" || s.state === "waiting"))
                  .map((s) => (
                    <small className="c-amber" key={s.channel}>
                      {NAME[s.channel]}, {s.state === "dropped" ? "not delivered" : "will be tried again"}: {s.note}
                    </small>
                  ))}
              </span>
              {opens && (
                <button
                  className="btn"
                  onClick={() => {
                    const pc = pcs.find((x) => x.name === e.pc);
                    if (pc) selectPc(pc.id);
                    go(opens[0]);
                  }}
                >
                  {opens[1]}
                </button>
              )}
            </div>
          );
        })}
      </div>
      <div className="sec">
        {!end && (
          <button className="btn" onClick={() => void page(events.at(-1)?.id)}>
            Show older
          </button>
        )}
        <p className="hint">All PCs and Claude accounts. Kept for 90 days, at most 1000 alerts.</p>
      </div>
    </div>
  );
}

// ------------------------------------------------------------ bot and privacy

function Bot({ view, start }: { view: AlertsView; start: StartSetup }) {
  const telegram = view.channels.find((c) => c.kind === "telegram");
  return (
    <div className="md2">
      <div>
        <div className="form">
          <h3>Privacy</h3>
          <p className="note">
            <Icon name="lock" />
            Telegram, Discord and the others are outside services. A message carries only numbers, process names and the
            names of your PCs and Claude accounts. It never carries chat text, commands or file paths. Notifications in your own browsers also name the chat:
            they are encrypted, so the push service in between cannot read them.
          </p>
          <div className="setrow alerts-flat">
            <span className="two">
              <span>Hide process and chat names too</span>
              <small>Messages say "process 1" and "a Claude chat". History in DeskRoost still shows the name.</small>
            </span>
            <Switch
              on={view.hide_names}
              label="Hide process and chat names in messages"
              onChange={(hide_names) => void act("/privacy", { hide_names })}
            />
          </div>
          <QuietHours view={view} />
          <h3>Bot commands (Telegram)</h3>
          <dl className="kv">
            <dt>/status</dt>
            <dd>CPU, RAM, fullest drive and network of each PC</dd>
            <dt>/top</dt>
            <dd>The 5 processes that use the most memory</dd>
            <dt>/disk</dt>
            <dd>Every drive with free space</dd>
            <dt>/usage</dt>
            <dd>5-hour and weekly limit of each Claude account</dd>
          </dl>
          {telegram?.state === "off" ? (
            <div className="row wrap">
              <button className="btn" onClick={() => start("telegram")}>
                Set up Telegram
              </button>
              <span className="fg2 s2">The commands work once Telegram is connected.</span>
            </div>
          ) : view.bot_problem ? (
            <p className="note warn">
              <Icon name="warn" />
              Commands do not work now. {view.bot_problem}
            </p>
          ) : (
            <p className="fg2 s2">All four only read. The bot answers only you. Anyone else gets no reply at all.</p>
          )}
        </div>
      </div>
      <div className="side">
        <Preview view={view} />
      </div>
    </div>
  );
}

function QuietHours({ view }: { view: AlertsView }) {
  const q = view.quiet;
  const set = (change: Partial<Quiet>) => void act("/quiet", { ...q, ...change });
  const time = (key: "from" | "to", label: string) => (
    <input
      className="inp"
      type="time"
      aria-label={label}
      disabled={!q.on}
      // A new saved value replaces what was typed.
      key={q[key]}
      defaultValue={clock(q[key])}
      onBlur={(e) => {
        const at = readClock(e.target.value);
        if (at === null) e.target.value = clock(q[key]);
        else if (at !== q[key]) set({ [key]: at });
      }}
    />
  );
  return (
    <>
      <h3>Quiet hours</h3>
      <div className="setrow alerts-flat">
        <span className="two">
          <span>Hold alerts at night</span>
          <small>
            They arrive as one summary afterwards. "PC is offline" and a drive above 95% still come through once.
          </small>
        </span>
        <Switch on={q.on} label="Quiet hours" onChange={(on) => set({ on })} />
      </div>
      <div className="row wrap">
        <span className="row">
          <span className="fg2">From</span>
          {time("from", "Quiet hours start")}
        </span>
        <span className="row">
          <span className="fg2">to</span>
          {time("to", "Quiet hours end")}
        </span>
        <span className="fg2 s2">
          Clock of the hub PC, now {view.time}
          {view.in_quiet_hours && ". It is quiet now."}
        </span>
      </div>
    </>
  );
}

function Preview({ view }: { view: AlertsView }) {
  const [all, setAll] = useState<Previews | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [chosen, setChosen] = useState("ram");
  useEffect(() => {
    void call<Previews>("/preview").then((r) => {
      if (r.ok) setAll(r.value);
      setFailed(r.ok ? null : r.why);
    });
  }, [view.hide_names, view.rules]);
  const m = all?.messages.find((x) => x.id === chosen);
  const command = all?.commands.find((c) => c[0] === chosen);
  return (
    <div className="form">
      <h3>Exactly what is sent</h3>
      {failed && <p className="c-red">{failed}</p>}
      {all && (
        <label className="frm">
          <span>Message, with invented numbers</span>
          <select className="inp" value={chosen} onChange={(e) => setChosen(e.target.value)}>
            <optgroup label="Alerts">
              {all.messages.map((x) => (
                <option key={x.id} value={x.id}>
                  {x.name}
                </option>
              ))}
            </optgroup>
            <optgroup label="Answers of the bot">
              {all.commands.map(([c]) => (
                <option key={c}>{c}</option>
              ))}
            </optgroup>
          </select>
        </label>
      )}
      {(m || command) && (
        <div>
          <div className="pvl">Telegram</div>
          <div className="bub tg">
            {m ? (
              <>
                <b>DeskRoost · {m.title}</b>
                <span>{m.lines.join("\n")}</span>
                {all?.address && (
                  <span>
                    <span className="bbtn">Open DeskRoost</span>
                  </span>
                )}
              </>
            ) : (
              <span>{command?.[1]}</span>
            )}
          </div>
        </div>
      )}
      {m && (
        <div>
          <div className="pvl">Discord</div>
          <div className={`bub dc ${m.good ? "ok" : ""}`}>
            <b className={all?.address ? "c-blue" : ""}>DeskRoost · {m.title}</b>
            <span>{m.lines.join("\n")}</span>
          </div>
        </div>
      )}
      {command && <p className="pvl">Alerts reach Discord through a webhook, which cannot answer commands.</p>}
      {m && all?.address && <p className="hint">The link opens {all.address}, which only your own devices can reach.</p>}
    </div>
  );
}
