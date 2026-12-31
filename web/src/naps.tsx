// What the page shows of sleeping chats, and what it asks of their PC.

import { type ReactNode, useEffect, useState } from "react";
import type { Chat, PcId, TmuxWindow } from "./proto";
import { useNow } from "./powerParts";
import { memPercent } from "./shell";
import { freed, held, isAsleep, isAway, type Rules, unused } from "./sleep";
import { hub, setLook, useApp, useCurrentPc, usePcData } from "./state";
import { bytes, chatName, Dialog, DialogHead, duration, Icon, markOf, Segments, shortPath, StateMark, Switch, toast } from "./ui";

const failed = (e: unknown) => toast(`That did not work: ${e instanceof Error ? e.message : "no answer"}`, "err");
/** Each one ends dozens of programs. */
const CLOSE_WITHIN = 60_000;
export async function letSleep(pc: PcId, chats: Chat[]) {
  if (chats.length > 1) toast(`${chats.length} chats go to sleep…`);
  try {
    const r = await hub.request(pc, { op: "sleep", do: "sleep", chats: chats.flatMap((c) => c.id ?? []) }, CLOSE_WITHIN);
    if (r.is !== "slept") return;
    const { chats: done, freed, why } = r.data;
    if (done.length) toast(`${done.length === 1 ? "1 chat sleeps" : `${done.length} chats sleep`}. ${bytes(freed)} of memory freed`, "ok");
    if (why.length) toast(`Still awake: ${why.join(", ")}`);
  } catch (e) {
    failed(e);
  }
}
export const wake = (pc: PcId, chat: string, text = "", pictures: string[] = [], once?: string) => hub.request(pc, { op: "sleep", do: "wake", chat, text, pictures, once });
export const wakeUp = (pc: PcId, c: Chat) => void (c.id && wake(pc, c.id).catch(failed));
export const forget = (pc: PcId, chat: string) => void hub.request(pc, { op: "sleep", do: "forget", chat }).catch(failed);
export function keepAwake(pc: PcId, c: Chat, on: boolean) {
  if (!c.id) return;
  hub.request(pc, { op: "sleep", do: "keep", chat: c.id, on }).then(() => toast(on ? "This chat stays awake" : "This chat may sleep again", "ok"), failed);
}

// ------------------------------------------------------------ in a chat

/** Above the message box, or over the terminal. */
export function NapStrip({ pc, chat, children }: { pc: PcId; chat: Chat; children?: ReactNode }) {
  if (!isAway(chat) && !chat.sleep?.trouble) return null;
  const { trouble } = chat.sleep ?? {};
  const asleep = isAsleep(chat);
  /** Its Claude runs, only not where anybody sees it. */
  const hidden = !!chat.detached;
  const opening = hidden && chat.sleep?.state === "waking";
  return (
    <div className={`nap ${trouble ? "bad" : ""}`} role="status">
      <StateMark state={asleep ? "asleep" : hidden && !opening ? markOf(chat) : "waking"} label={false} />
      <span className="grow">
        {trouble ? (
          <>
            <b>{hidden ? "It did not open." : "It did not wake."}</b> {trouble}.
          </>
        ) : opening ? (
          <>
            <b>Opening its tab…</b> You can go on writing.
          </>
        ) : hidden ? (
          <>
            <b>In the background.</b> No tab shows it. It gets one when you write.
          </>
        ) : asleep ? (
          <>
            <b>Asleep.</b> {children ?? "Write, and it goes on where it was."}
          </>
        ) : (
          <>
            <b>Waking up…</b> {children ? "" : "You can go on writing."}
          </>
        )}
      </span>
      {(asleep || trouble || (hidden && !opening)) && (
        <button className="btn" onClick={() => wakeUp(pc, chat)}>
          {trouble ? "Try again" : hidden ? "Open a tab" : "Wake"}
        </button>
      )}
    </div>
  );
}

// ------------------------------------------------------------ in the row of tabs

/** The tabs that are not in the row. */
export function FoldedTabs({ tabs, from, chatOf, open }: { tabs: TmuxWindow[]; from: number; chatOf(w: TmuxWindow): Chat | null; open(id: string): void }) {
  const [at, setAt] = useState<HTMLElement | null>(null);
  if (!tabs.length) return null;
  const chats = tabs.flatMap((w) => chatOf(w) ?? []);
  return (
    <>
      <button className="btn napfold" aria-haspopup="dialog" aria-expanded={!!at} title="Tabs whose chats sleep" onClick={(e) => setAt(e.currentTarget)}>
        <StateMark state="asleep" label={false} />
        <span className="num">{tabs.length}</span>
        <span className="only-d">asleep</span>
      </button>
      {at && (
        <Dialog kind="pop" label="Sleeping tabs" className="naplist" anchor={at} onClose={() => setAt(null)}>
          <DialogHead title={`${tabs.length} asleep · ${bytes(freed(chats))} freed`} onClose={() => setAt(null)} />
          <div className="list" data-menu>
            {tabs.map((w, i) => {
              const c = chatOf(w);
              return (
                <button
                  className="li"
                  key={w.id}
                  onClick={() => {
                    setAt(null);
                    open(w.id);
                  }}
                >
                  <span className="tlnum num">{from + i + 1}</span>
                  <StateMark state="asleep" label={false} />
                  <span className="two grow">
                    <b className="ell">{c ? chatName(c) : w.name}</b>
                    <small className="ell">{shortPath(c?.cwd ?? "")}</small>
                  </span>
                  <small>{c && lastUse(c)}</small>
                </button>
              );
            })}
          </div>
        </Dialog>
      )}
    </>
  );
}
/** How long ago somebody wrote to it or it finished. */
export const lastUse = (c: Chat) => duration(Date.now() - Math.max(c.state_since ?? 0, c.prompted_at ?? 0));

// ------------------------------------------------------------ in the top bar

/** In percent, as on the PC. */
const SHORT = 85;
const NOT_NOW = 30 * 60_000;
let quietUntil = 0;
/** Only while there is something to gain. */
export function ShortMemory() {
  const now = useNow(20_000);
  const pc = useCurrentPc();
  const { sample, chats } = usePcData();
  const here = useApp((s) => (s.screen === "chats" ? s.chat : null));
  const [at, setAt] = useState<HTMLElement | null>(null);
  const some = unused(chats ?? [], here, now);
  if (!pc?.online || !some.length || (memPercent(sample) ?? 0) <= SHORT || now < quietUntil) return null;
  const close = () => setAt(null);
  return (
    <>
      <button className="btn ghost shortmem" aria-haspopup="dialog" title="Memory is short. Chats that nobody uses can sleep" aria-label="Memory is short" onClick={(e) => setAt(e.currentTarget)}>
        <Icon name="warn" />
        <span className="only-d">Memory is short</span>
      </button>
      {at && (
        <Dialog kind="pop" label="Memory is short" className="napask" anchor={at} onClose={close}>
          <DialogHead title="Memory is short" onClose={close} />
          <p>
            <b>
              {some.length === 1 ? "1 chat that you have not used for a while holds" : `${some.length} chats that you have not used for a while hold`} {bytes(held(some))}.
            </b>{" "}
            They keep their tab and their text, and wake when you write.
          </p>
          <div className="row">
            <button
              className="btn pri"
              onClick={() => {
                close();
                void letSleep(pc.id, some);
              }}
            >
              Let them sleep
            </button>
            <button
              className="btn"
              onClick={() => {
                quietUntil = Date.now() + NOT_NOW;
                close();
              }}
            >
              Not now
            </button>
          </div>
        </Dialog>
      )}
    </>
  );
}

// ------------------------------------------------------------ in the settings

const AFTER: [string, string][] = [
  ["30", "30 min"],
  ["60", "1 h"],
  ["180", "3 h"],
  ["480", "8 h"],
];
export function SleepSettings() {
  const pc = useCurrentPc();
  const fold = useApp((s) => s.look.foldAsleep);
  const [rules, setRules] = useState<Rules | null>(null);
  const [trouble, setTrouble] = useState("");
  const id = pc?.id;
  const online = pc?.online;
  useEffect(() => {
    let on = true;
    setRules(null);
    setTrouble("");
    if (!id || !online) return;
    hub.request(id, { op: "sleep", do: "rules" }).then(
      (r) => on && r.is === "rules" && setRules(r.data),
      (e: Error) => on && setTrouble(e.message),
    );
    return () => {
      on = false;
    };
  }, [id, online]);
  if (!pc) return null;
  const change = (part: Partial<Rules>) => {
    if (!rules) return;
    const next = { ...rules, ...part };
    setRules(next);
    hub.request(pc.id, { op: "sleep", do: "set_rules", rules: next }).catch((e) => {
      setRules(rules);
      failed(e);
    });
  };
  const line = (text: string, note: string, on: boolean, run: (on: boolean) => void) => (
    <div className="li">
      <span className="two grow">
        <span>{text}</span>
        {note && <small>{note}</small>}
      </span>
      <Switch label={text} on={on} onChange={run} />
    </div>
  );
  return (
    <section className="sec">
      <h2>Sleeping chats</h2>
      <p className="hint">Closes the Claude of chats that you do not use, with all its helper programs. Their tabs and texts stay, and Claude is back when you write.</p>
      {!pc.online ? (
        <p className="note">{pc.name} is offline.</p>
      ) : trouble ? (
        <p className="note">
          {pc.name} cannot do this yet: {trouble}
        </p>
      ) : (
        rules && (
          <div className="list rows">
            {line(`Let unused chats on ${pc.name} sleep`, "", rules.on, (on) => change({ on }))}
            {rules.on && (
              <>
                <div className="li wrap">
                  <span className="grow">After</span>
                  <Segments label="Without use for" value={String(rules.after_minutes)} options={AFTER} onChange={(v) => change({ after_minutes: Number(v) })} />
                </div>
                {line("Sooner when memory is short", `Over ${SHORT}%: the longest unused first, not before 15 minutes`, rules.when_short, (when_short) => change({ when_short }))}
                {line("After a restart of the PC, chats go back to sleep", "They start with tmux, and close again after a minute if you do not use them", rules.after_restart, (after_restart) => change({ after_restart }))}
              </>
            )}
          </div>
        )
      )}
      <div className="list rows">{line("Fold sleeping tabs into one button", "Else they stay in the row", fold, (foldAsleep) => setLook({ foldAsleep }))}</div>
      <p className="hint">
        <b>These never fall asleep by themselves:</b> at work · waiting for you · background commands or agents still run · something is planned for later · unsent text · the chat you look at · chats with “Keep awake”.
      </p>
    </section>
  );
}
