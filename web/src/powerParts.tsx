// Power on every screen: the countdown bar and the keep-awake sign in the top bar.

import "./screens/power.css";
import { useEffect, useState } from "react";
import { RequestFailed } from "./hub";
import type { Pending, Req } from "./power";
import { ACTIONS, awakeShort, awakeText, type ChatsNow, clock, moment, waitText } from "./powerText";
import { getState, go, hub, useApp, useCurrentPc, usePcData } from "./state";
import type { Chat } from "./proto";
import { chatName, Icon, toast } from "./ui";

/** Draws again as time passes. */
export function useNow(every: number): number {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), every);
    return () => clearInterval(timer);
  }, [every]);
  return now;
}

export const chatsNow = (chats: Chat[] | null): ChatsNow => ({
  running: chats?.filter((c) => c.state === "running" || c.state === "waiting").map(chatName) ?? [],
  silent: chats?.filter((c) => c.state === "unknown").map(chatName) ?? [],
  hooks: !!chats?.some((c) => c.state !== "unknown"),
});

/** `null` when it worked, else what to tell the person. */
export async function ask(req: Req): Promise<string | null> {
  const { pc } = getState();
  if (!pc) return "No PC is selected.";
  try {
    await hub.request(pc, { op: "power", ...req });
    return null;
  } catch (e) {
    if (e instanceof RequestFailed && e.error.code === "offline") return "This PC is not connected right now.";
    return e instanceof Error ? e.message : "This PC did not answer.";
  }
}
/** Asks and says how it went. */
export async function send(req: Req, done?: string): Promise<boolean> {
  const problem = await ask(req);
  if (problem) toast(problem, "err");
  else if (done) toast(done, "ok");
  return !problem;
}

export function Countdown({ p, onHide }: { p: Pending; onHide?(): void }) {
  const now = useNow(1000);
  const pc = useCurrentPc();
  const zone = usePcData().power?.zone ?? null;
  const what = `${ACTIONS[p.action].name} of ${pc?.name ?? "this PC"}`;
  return (
    <div className="pwrbar" role="group" aria-label={what}>
      <span className="sr" role="alert">
        {p.at ? `${what} ${moment(p.at, zone)}` : `${what} waits: ${waitText(p)}`}
      </span>
      <Icon name={ACTIONS[p.action].icon} />
      <span className="two grow">
        {p.at ? (
          <b>
            {what} in <span className="num">{clock(p.at - now)}</span>
          </b>
        ) : (
          <b>{what} waits</b>
        )}
        <small>
          {p.at ? p.by : `${waitText(p)}. ${p.gives_up ? `Skipped if that lasts until ${moment(p.gives_up, zone, now)}.` : ""}`}
        </small>
      </span>
      <span className="row">
        {p.at && (
          <button className="btn" onClick={() => void send({ do: "postpone", pending: p.id }, "Postponed by 30 min.")}>
            Postpone 30 min
          </button>
        )}
        <button className="btn" onClick={() => void send({ do: "cancel", pending: p.id }, "Cancelled.")}>
          Cancel
        </button>
        {onHide && (
          <button className="btn ghost icon" aria-label="Hide until the last minute" title="Hide until the last minute" onClick={onHide}>
            <Icon name="x" />
          </button>
        )}
      </span>
    </div>
  );
}

/** Over every screen but Power, which has the bars in its page. */
export function PowerBar() {
  const screen = useApp((s) => s.screen);
  const power = usePcData().power;
  const [hidden, setHidden] = useState<string | null>(null);
  const next = power?.pending.find((p) => p.at != null);
  const now = useNow(1000);
  if (screen === "power" || !next?.at) return null;
  const key = `${next.id} ${next.at}`;
  const last = next.at - now < 60_000;
  if (hidden === key && !last) return null;
  return (
    <div id="pwrfix">
      <Countdown p={next} onHide={last ? undefined : () => setHidden(key)} />
    </div>
  );
}

/** In the top bar while the current PC is kept awake. */
export function AwakeChip() {
  const { power, chats } = usePcData();
  const pc = useCurrentPc();
  const now = useNow(10_000);
  if (!pc?.online || !power) return null;
  const { awake } = power;
  if (!awake.held && !awake.keep) return null;
  // Wanted, but the system did not agree.
  const broken = !awake.held && awake.problem;
  const text = broken ? `${pc.name} may fall asleep: ${awake.problem}` : `${pc.name} is kept awake. ${awakeText(awake, chatsNow(chats), pc.name, power.zone, now)}`;
  return (
    <button className="btn ghost kachip" title={text} aria-label={`${text} Open Power`} onClick={() => go("power")}>
      <Icon name={broken ? "warn" : "awake"} />
      <span className="kal">{broken ? "Not awake" : "Awake"}</span>
      {!broken && <b className="num">{awakeShort(awake, now)}</b>}
    </button>
  );
}
