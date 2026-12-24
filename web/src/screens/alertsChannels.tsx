import { useRef, useState } from "react";
import {
  act,
  type AlertsView,
  browserOn,
  browserProblem,
  allowBrowser,
  type Channel,
  clock,
  type Kind,
  NAME,
  pageOnly,
  ruleFor,
  type RuleId,
  testBrowser,
  turnBrowserOff,
  turnBrowserOn,
} from "../alerts";
import { canPush, pushId } from "../push";
import { useApp, useCurrentPc } from "../state";
import { Dialog, DialogHead, Icon, Switch, toast } from "../ui";
import type { StartSetup } from "./Alerts";

const time = (at: number) => new Date(at).toLocaleString([], { weekday: "short", hour: "2-digit", minute: "2-digit" });
const LIMIT = "Shown only while DeskRoost is open in this browser, in any tab.";
const PUSHED = "Arrives here even when DeskRoost is closed.";

function State({ c }: { c: Channel }) {
  return c.state === "ok" ? (
    <span className="badge">
      <span className="c-green">●</span> connected
    </span>
  ) : c.state === "failed" ? (
    <span className="badge c-red">✕ failing</span>
  ) : (
    <span className="badge mut">○ not set up</span>
  );
}
const note = (c: Channel) =>
  c.state === "off"
    ? "Not set up"
    : [
        c.failed ?? c.about ?? (pageOnly() ? LIMIT : browserOn() ? PUSHED : "Off in this browser"),
        ...(c.muted_until ? [`muted until ${time(c.muted_until)}`] : []),
      ].join(" · ");

export function Channels(p: { view: AlertsView; chosen: Kind; choose(kind: Kind): void; start: StartSetup }) {
  const phone = useApp((s) => s.phone);
  const [open, setOpen] = useState(false);
  const channel = p.view.channels.find((c) => c.kind === p.chosen);
  const start: StartSetup = (kind, edit) => {
    setOpen(false);
    p.start(kind, edit);
  };
  const form = channel && <Form key={channel.kind} c={channel} view={p.view} start={start} />;
  return (
    <div className="md2">
      <div>
        <div className="list">
          {p.view.channels.map((c) => (
            <button
              className={`li ${c.kind === p.chosen && !phone ? "sel" : ""}`}
              key={c.kind}
              aria-current={c.kind === p.chosen && !phone}
              onClick={() => {
                p.choose(c.kind);
                setOpen(true);
              }}
            >
              <span className="two">
                <span>{NAME[c.kind]}</span>
                <small className={`ell ${c.state === "failed" ? "c-red" : ""}`}>{note(c)}</small>
              </span>
              <State c={c} />
              <Icon name="chevr" className="mut" />
            </button>
          ))}
        </div>
      </div>
      {!phone && <div className="det">{form}</div>}
      {phone && open && channel && (
        <Dialog label={NAME[channel.kind]} onClose={() => setOpen(false)}>
          <DialogHead title={NAME[channel.kind]} onClose={() => setOpen(false)} />
          <div className="alerts-sheet">{form}</div>
        </Dialog>
      )}
    </div>
  );
}

function Form({ c, view, start }: { c: Channel; view: AlertsView; start: StartSetup }) {
  const phone = useApp((s) => s.phone);
  const pc = useCurrentPc();
  const [busy, setBusy] = useState(false);
  const [ask, setAsk] = useState<"mute" | "remove" | null>(null);
  const muteButton = useRef<HTMLButtonElement>(null);
  const name = NAME[c.kind];
  const kind = c.kind;
  if (c.state === "off") {
    return (
      <div className="form">
        {!phone && <b>{name}</b>}
        <p className="fg2">Not set up yet.</p>
        <div className="row">
          <button className="btn pri" onClick={() => start(kind)}>
            <Icon name="plus" />
            {kind === "browser" ? "Turn on notifications" : `Set up ${name}`}
          </button>
        </div>
      </div>
    );
  }
  const test = async () => {
    setBusy(true);
    if (kind === "browser") {
      const why = await testBrowser();
      toast(why ?? "The browser shows a test notification.", why ? "err" : "ok");
    } else await act("/channel/test", { kind }, `Test message sent to ${name}.`);
    setBusy(false);
  };
  const here = kind === "browser" && browserOn();
  const rules = Object.keys(view.rules) as RuleId[];
  const on = rules.filter((r) => ruleFor(view, pc?.id ?? null, r).on);
  const used = on.filter((r) => ruleFor(view, pc?.id ?? null, r).channels.includes(kind));
  return (
    <div className="form">
      <div className="row">
        {!phone && <b className="grow">{name}</b>}
        <State c={c} />
      </div>
      {c.about && <p>{c.about}</p>}
      {c.failed && (
        <p className="note err" role="alert">
          <Icon name="warn" />
          {c.failed}
        </p>
      )}
      {c.muted_until && <p className="c-amber">Muted until {time(c.muted_until)}. Alerts still show in History.</p>}
      {c.last_sent && <p className="fg2 s2">Last message delivered {time(c.last_sent)}</p>}
      {kind === "browser" && <ThisBrowser on={here} view={view} />}
      <div className="row wrap">
        <button className="btn pri" disabled={busy || (kind === "browser" && !here)} onClick={() => void test()}>
          {busy ? "Sending…" : "Send test"}
        </button>
        <button
          className="btn"
          ref={muteButton}
          onClick={() => (c.muted_until ? void act("/channel/mute", { kind, until: null }, `${name} is on again.`) : setAsk("mute"))}
        >
          {c.muted_until ? "Unmute" : "Mute…"}
        </button>
        {kind === "email" && (
          <button className="btn" onClick={() => start(kind, true)}>
            Edit setup
          </button>
        )}
      </div>
      {c.fields.map((f) => (
        <div className="frm" key={f.name}>
          <span>{f.name}</span>
          {f.value !== null ? (
            <span className="fg">{f.value}</span>
          ) : (
            <>
              <span className="row">
                <input className="inp grow" value="••••••••••••" readOnly aria-label={`${f.name}, saved and hidden`} />
                <button className="btn" aria-label={`Replace ${f.name}`} onClick={() => start(kind, true)}>
                  Replace
                </button>
              </span>
              <small>Hidden after saving. It cannot be shown again, only replaced.</small>
            </>
          )}
        </div>
      ))}
      <div className="setrow alerts-flat">
        <span className="two">
          <span>Follow quiet hours</span>
          <small>
            {view.quiet.on ? `Held from ${clock(view.quiet.from)} to ${clock(view.quiet.to)}.` : "Quiet hours are off."}
          </small>
        </span>
        <Switch
          on={c.follow_quiet}
          label={`${name} follows quiet hours`}
          onChange={(follow) => void act("/channel/quiet", { kind, follow })}
        />
      </div>
      <p className="fg2 s2">
        {used.length} of {on.length} active rules send here. Choose under Rules.
      </p>
      <div className="row">
        <button className="btn dan" onClick={() => setAsk("remove")}>
          Remove…
        </button>
      </div>
      {ask === "mute" && (
        <Dialog label={`Mute ${name}`} kind="pop" anchor={muteButton.current} onClose={() => setAsk(null)}>
          <div className="list" data-menu>
            {(
              [
                ["hour", "For 1 hour"],
                ["eight_hours", "For 8 hours"],
                ["tomorrow", "Until tomorrow 07:00"],
              ] as const
            ).map(([until, text]) => (
              <button
                className="li"
                key={until}
                onClick={() => {
                  setAsk(null);
                  void act("/channel/mute", { kind, until }, `${name} is muted. Alerts still show in History.`);
                }}
              >
                {text}
              </button>
            ))}
          </div>
        </Dialog>
      )}
      {ask === "remove" && (
        <Dialog label={`Remove ${name}?`} onClose={() => setAsk(null)}>
          <DialogHead title={`Remove ${name}?`} onClose={() => setAsk(null)} />
          <div className="db">
            <p>
              {kind === "browser" ? "No browser shows alerts any more." : "What you saved for it is deleted."}{" "}
              {used.length > 0 && `${used.length} rules lose this channel and keep their others.`}
            </p>
          </div>
          <div className="df">
            <button className="btn" onClick={() => setAsk(null)}>
              Cancel
            </button>
            <button
              className="btn dan fill"
              onClick={async () => {
                setAsk(null);
                if ((await act("/channel/remove", { kind }, `${name} was removed.`)) && kind === "browser") await turnBrowserOff();
              }}
            >
              Remove
            </button>
          </div>
        </Dialog>
      )}
    </div>
  );
}

function ThisBrowser({ on, view }: { on: boolean; view: AlertsView }) {
  const problem = browserProblem();
  const [busy, setBusy] = useState(false);
  const others = view.devices.filter((d) => d.id !== pushId());
  const turnOn = async () => {
    const why = (await allowBrowser()) ?? (await turnBrowserOn());
    toast(why ?? "Notifications are on in this browser.", why ? "err" : "ok");
  };
  return (
    <>
      <p className="note">
        <Icon name="help" />
        {on && pageOnly() ? LIMIT : "Notifications arrive even when DeskRoost is closed, on a phone too. Turn them on in each browser."}
      </p>
      {on && pageOnly() && canPush() && (
        <div className="row">
          <button className="btn" disabled={busy} onClick={() => void turnOn()}>
            Also when DeskRoost is closed
          </button>
        </div>
      )}
      <div className="setrow alerts-flat">
        <span className="two">
          <span>Notifications in this browser</span>
          <small className={problem ? "c-amber" : ""}>{problem ?? "Other browsers have their own switch."}</small>
        </span>
        {!problem && (
          <Switch
            on={on}
            label="Notifications in this browser"
            onChange={async (want) => {
              if (busy) return;
              setBusy(true);
              await (want ? turnOn() : turnBrowserOff());
              setBusy(false);
            }}
          />
        )}
      </div>
      {others.map((d) => (
        <div className="setrow alerts-flat" key={d.id}>
          <span className="two">
            <span>{d.name}</span>
            <small className={d.failed ? "c-amber" : ""}>{d.failed ?? "Gets notifications too."}</small>
          </span>
          <button
            className="btn"
            aria-label={`Turn off notifications in ${d.name}`}
            onClick={() => void act("/push/off", { id: d.id }, `${d.name} gets no more notifications.`)}
          >
            Turn off
          </button>
        </div>
      ))}
    </>
  );
}
