// Closing tabs and splits, and ending programs: what is asked first, and what is done.

import "./ending.css";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { RequestFailed } from "../hub";
import type { AgentReq, Chat, PaneId, PcId, Process, TmuxTree, WindowId } from "../proto";
import {
  currentPane,
  currentWindow,
  getState,
  hub,
  selectPane,
  selectPc,
  selectWindow,
  setState,
  useApp,
  windowsOf,
} from "../state";
import { bytes, chatName, Dialog, DialogHead, folderName, Icon, toast } from "../ui";
import {
  appFinder,
  chatApp,
  isShell,
  type Last,
  lastIn,
  lossOf,
  neighbour,
  refusal,
  runningIn,
  same,
  userOf,
  windowOfPane,
} from "./programs";
import { holdKeys } from "./term";

interface Closing {
  kind: "close";
  title: string;
  /** Program and folder. `null` when the PC did not say what runs there. */
  running: [string, string][] | null;
  last: Last | null;
  button: string;
  run(): void;
}
export type Target =
  | { kind: "process"; pid: number; start_ticks: number; name: string }
  | { kind: "app"; app: string; name: string }
  | { kind: "chat"; pid: number; name: string };
type Ask = Closing | { kind: "end"; pc: PcId; target: Target };

let asked: Ask | null = null;
const listeners = new Set<() => void>();
function ask(next: Ask | null) {
  asked = next;
  for (const l of listeners) l();
}
export function askToEnd(target: Target) {
  const { pc } = getState();
  if (pc) ask({ kind: "end", pc, target });
}

/** Shows the question. Every screen that can ask one has it. */
export function Ending() {
  const now = useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => asked,
  );
  useEffect(() => () => ask(null), []);
  if (!now) return null;
  return now.kind === "close" ? <CloseDialog {...now} /> : <EndDialog pc={now.pc} target={now.target} />;
}

const say = (e: unknown) => (e instanceof Error ? e.message : "it did not answer");
const notFound = (e: unknown) => e instanceof RequestFailed && e.error.code === "not_found";

// ------------------------------------------------------------ tabs and splits

const treeOf = (pc: PcId): TmuxTree | null => getState().data[pc]?.tmux ?? null;
let deciding = false;

export async function closeTab(id: WindowId) {
  const { pc } = getState();
  const w = pc && windowsOf(treeOf(pc)).find((x) => x.id === id);
  if (w) await close(pc, w.id, null);
}
export async function closeSplit(pane: PaneId) {
  const { pc } = getState();
  const w = pc && windowOfPane(treeOf(pc), pane);
  if (w) await close(pc, w.id, w.panes.length > 1 ? pane : null);
}

/** `pane` is `null` for the whole tab. */
async function close(pc: PcId, window: WindowId, pane: PaneId | null) {
  if (deciding || asked) return;
  deciding = true;
  holdKeys(true);
  try {
    // The list on the page can be seconds old, and a program may have started since.
    const known = await Promise.all([hub.request(pc, { op: "processes" }), hub.request(pc, { op: "chats" })]).catch(() => null);
    const tree = treeOf(pc);
    const w = windowsOf(tree).find((x) => x.id === window);
    const panes = w?.panes.filter((p) => !pane || p.id === pane) ?? [];
    if (!tree || !w || !panes.length || getState().pc !== pc) return;
    const running =
      known &&
      panes.flatMap((p): [string, string][] => {
        const name = runningIn(p, ...known);
        return name ? [[name, folderName(p.cwd)]] : [];
      });
    const last = pane ? null : lastIn(tree, window);
    const run = () => void closeNow(pc, window, pane);
    if (running && !running.length && !last) return run();
    const chat = known?.[1].find((c) => panes.some((p) => p.id === c.pane));
    const name = chat ? chatName(chat) : w.name || "shell";
    ask({
      kind: "close",
      title: pane ? "Close this split?" : `Close the tab ${name}?`,
      running,
      last,
      button: pane ? "Close split" : "Close tab",
      run,
    });
  } finally {
    deciding = false;
    holdKeys(false);
  }
}

async function closeNow(pc: PcId, window: WindowId, pane: PaneId | null) {
  const back = leave(window, pane);
  const req: AgentReq = pane ? { op: "close_pane", pane } : { op: "close_window", window };
  try {
    await hub.request(pc, req);
  } catch (e) {
    // It closed by itself in the meantime.
    if (notFound(e)) return;
    if (getState().pc === pc) back();
    toast(`It was not closed: ${say(e)}`, "err");
  }
}

/**
 * Shows the neighbour before anything closes, so keys never reach a terminal that tmux or the page
 * picked. Returns the way back.
 */
function leave(window: WindowId, pane: PaneId | null): () => void {
  const stay = () => {};
  const w = currentWindow();
  if (w?.id !== window) return stay;
  if (pane) {
    if (currentPane() !== pane) return stay;
    const next = neighbour(w.panes.map((p) => p.id), pane, () => true);
    if (!next) return stay;
    selectPane(next);
    setState({ zoomed: false });
    return () => currentPane() === next && selectPane(pane);
  }
  const { data, pc } = getState();
  const next = neighbour(windowsOf(data[pc ?? ""]?.tmux).map((x) => x.id), window, () => true);
  if (!next) return stay;
  selectWindow(next);
  return () => currentWindow()?.id === next && selectWindow(window);
}

function CloseDialog({ title, running, last, button, run }: Closing) {
  const pc = useApp((s) => s.pcs.find((p) => p.id === s.pc)?.name);
  const end = () => ask(null);
  return (
    <Dialog label={title} onClose={end}>
      <DialogHead title={title} onClose={end} />
      <div className="db">
        {running?.map(([name, folder], i) => (
          <p key={i}>
            <b>{name}</b> is running in <b>{folder}</b>.
          </p>
        ))}
        {!running && <p>DeskRoost could not check whether something is still running in it.</p>}
        {(!running || running.length > 0) && (
          <p className="fg2">
            {running?.some(([name]) => name.startsWith("Claude"))
              ? "It ends, and the step it is working on is lost. The chat itself is saved and can be resumed."
              : "It ends, and anything not saved is lost."}
          </p>
        )}
        {last && (
          <div className="note warn">
            <Icon name="warn" />
            <span>
              This is the last tab of the tmux session <b>{last.sessions.join(", ")}</b>, so the session ends too.
              {last.terminals > 0 &&
                ` ${last.terminals === 1 ? "Another terminal shows it and is" : `${last.terminals} other terminals show it and are`} disconnected.`}
              {last.all && ` No other session is left on ${pc}. New tabs work again once tmux is started there.`}
            </span>
          </div>
        )}
      </div>
      <div className="df">
        <button className="btn" onClick={end}>
          Cancel
        </button>
        <button
          className="btn dan fill"
          onClick={() => {
            end();
            run();
          }}
        >
          {button}
        </button>
      </div>
    </Dialog>
  );
}

// ------------------------------------------------------------ programs

const PATIENCE = 5000;
const pause = (ms: number) => new Promise((r) => setTimeout(r, ms));
const names = (list: string[], most = 4) => {
  const all = [...new Set(list)];
  return all.length > most ? `${all.slice(0, most).join(", ")} and ${all.length - most} more` : all.join(", ");
};
const processes = (n: number) => `${n} ${n === 1 ? "process" : "processes"}`;

interface Found {
  all: Process[];
  chats: Chat[];
  group: Process[];
  /** Members that cannot be ended, with the reason. */
  kept: [Process, string][];
}
async function find(pc: PcId, target: Target): Promise<Found> {
  // Chats first: a number in that list is then still the same program in the later one.
  const chats = await hub.request(pc, { op: "chats" });
  const all = await hub.request(pc, { op: "processes" });
  const appOf = appFinder(all, chats);
  const app = target.kind === "chat" ? chatApp(target.pid) : target.kind === "app" ? target.app : null;
  const members = all.filter((p) => (target.kind === "process" ? same(p, target) : appOf(p) === app));
  const me = userOf(all, treeOf(pc));
  const found: Found = { all, chats, group: [], kept: [] };
  for (const p of members) {
    const why = refusal(p, me);
    if (why) found.kept.push([p, why]);
    else found.group.push(p);
  }
  return found;
}

/** Sends the signal to each and returns those that refused, with the reason. */
async function signal(pc: PcId, list: Process[], force: boolean): Promise<[Process, string][]> {
  const refused: [Process, string][] = [];
  const AT_ONCE = 8;
  for (let i = 0; i < list.length; i += AT_ONCE) {
    const some = list.slice(i, i + AT_ONCE).map(async (p) => {
      try {
        await hub.request(pc, { op: "end_process", pid: p.pid, start_ticks: p.start_ticks, force });
      } catch (e) {
        if (!notFound(e)) refused.push([p, say(e)]);
      }
    });
    await Promise.all(some);
  }
  return refused;
}
const remaining = async (pc: PcId, list: Process[]) => {
  const all = await hub.request(pc, { op: "processes" });
  return list.filter((p) => all.some((x) => same(x, p)));
};

type Phase =
  | { at: "ask"; trouble?: string }
  | { at: "wait"; force: boolean }
  | { at: "still"; left: Process[]; force: boolean }
  | { at: "refused"; list: [Process, string][]; ended: number };

function EndDialog({ pc, target }: { pc: PcId; target: Target }) {
  const where = useApp((s) => s.pcs.find((p) => p.id === pc)?.name);
  const [found, setFound] = useState<Found | "failed" | null>(null);
  const [phase, setPhase] = useState<Phase>({ at: "ask" });
  const open = useRef(true);
  useEffect(() => {
    open.current = true;
    find(pc, target).then(
      (f) => open.current && setFound(f),
      () => open.current && setFound("failed"),
    );
    return () => {
      open.current = false;
    };
  }, [pc, target]);
  const end = () => ask(null);
  const { name } = target;
  const chat = target.kind === "chat" || (target.kind === "app" && target.app.startsWith("chat "));

  const done = (n: number, freed: number) => {
    if (open.current) end();
    if (!n) toast(`${name} had already ended.`, "ok");
    else toast(`${chat ? "Stopped" : "Ended"} ${name}${n > 1 ? `, ${processes(n)}` : ""}. Freed about ${bytes(freed)}.`, "ok");
    // Asks for the chats and tabs again, which would otherwise take a few seconds.
    if (getState().pc === pc) selectPc(pc);
  };
  const run = async (force: boolean, only?: Process[]) => {
    setPhase({ at: "wait", force });
    try {
      // What counts is what runs now, not when the question was asked.
      const list = only ? await remaining(pc, only) : (await find(pc, target)).group;
      const refused = await signal(pc, list, force);
      const mine = list.filter((p) => !refused.some(([r]) => r === p));
      const until = Date.now() + PATIENCE;
      let left = mine;
      while (left.length && Date.now() < until) {
        await pause(400);
        left = await remaining(pc, left);
      }
      if (left.length) {
        if (open.current) setPhase({ at: "still", left, force });
        else toast(`${names(left.map((p) => p.name))} is still running.`);
      } else if (refused.length) {
        if (open.current) setPhase({ at: "refused", list: refused, ended: mine.length });
      } else done(mine.length, mine.reduce((n, p) => n + p.rss_bytes, 0));
    } catch (e) {
      if (open.current) setPhase({ at: "ask", trouble: say(e) });
      else toast(`${name}: ${say(e)}`, "err");
    }
  };
  // It may still end while the second question is open.
  const left = phase.at === "still" ? phase.left : null;
  const forced = phase.at === "still" && phase.force;
  useEffect(() => {
    if (!left) return;
    let on = true;
    const timer = setInterval(() => {
      remaining(pc, left).then(
        (rest) => {
          if (!on || rest.length === left.length) return;
          if (rest.length) setPhase({ at: "still", left: rest, force: forced });
          else done(left.length, left.reduce((n, p) => n + p.rss_bytes, 0));
        },
        () => {},
      );
    }, 1500);
    return () => {
      on = false;
      clearInterval(timer);
    };
  }, [left, forced, pc]);

  const f = found && found !== "failed" ? found : null;
  const group = f?.group ?? [];
  const loss = f && lossOf(group, f.all, f.chats);
  const title =
    phase.at === "still"
      ? `${name} is still running`
      : chat
        ? `Stop the chat ${name.replace(/^Claude chat: /, "")}?`
        : target.kind === "app" && group.length > 1
          ? `End all ${group.length} processes of ${name}?`
          : `End ${name}?`;
  const listed = phase.at === "still" ? phase.left : group;
  const memory = listed.reduce((n, p) => n + p.rss_bytes, 0);
  const waiting = phase.at === "wait";
  return (
    <Dialog label={title} onClose={end}>
      <DialogHead title={title} onClose={end} />
      <div className="db" aria-live="polite">
        {!found && <p className="mut">Loading…</p>}
        {found === "failed" && <p>{where} did not answer. Try again in a moment.</p>}
        {f && !group.length && !f.kept.length && <p>It has already ended.</p>}
        {listed.length > 0 && phase.at !== "refused" && (
          <div className="props flat endlist">
            {listed.map((p) => (
              <div key={`${p.pid} ${p.start_ticks}`}>
                <span className="ell">
                  {p.name}
                  <span className="mut">PID {p.pid}</span>
                </span>
                <span className="num">{bytes(p.rss_bytes)}</span>
              </div>
            ))}
          </div>
        )}
        {phase.at === "ask" && group.length > 0 && loss && (
          <>
            <p className="fg2">
              {group.length === 1 ? "It is" : `${group.length} processes are`} asked to close and given 5 seconds. If something is still there, you
              are asked before it is forced. Anything not saved is lost. Frees about {bytes(memory)} on {where}.
            </p>
            {loss.session && (
              <div className="note err">
                <Icon name="warn" />
                <span>
                  <b>This ends the desktop session on {where}.</b> You are logged out there, and every open window closes.
                </span>
              </div>
            )}
            {loss.chats.length > 0 && (
              <div className="note warn">
                <Icon name="warn" />
                <span>
                  Ends the Claude {loss.chats.length === 1 ? "chat" : "chats"} <b>{names(loss.chats.map(chatName))}</b>. The current step is
                  lost; the chat is saved and can be resumed.
                </span>
              </div>
            )}
            {loss.claude && (
              <div className="note warn">
                <Icon name="warn" />
                <span>
                  <b>Claude is running in it.</b> The current step is lost; a saved chat can be resumed.
                </span>
              </div>
            )}
            {loss.below.length > 0 && (
              <div className="note warn">
                <Icon name="warn" />
                <span>
                  {group.some((p) => isShell(p.name)) ? "Programs run in this shell and usually end too:" : "Programs it started may end too:"}{" "}
                  <b>{names(loss.below.map((p) => p.name))}</b>.
                </span>
              </div>
            )}
          </>
        )}
        {f && f.kept.length > 0 && phase.at === "ask" && (
          <div className="note">
            <Icon name="lock" />
            <span>
              {group.length ? "These stay: " : "This cannot be ended from here: "}
              {names(f.kept.map(([p, why]) => `${p.name} ${why}`))}.
            </span>
          </div>
        )}
        {phase.at === "ask" && phase.trouble && (
          <div className="note err" role="alert">
            <Icon name="warn" />
            <span>That did not work: {phase.trouble}</span>
          </div>
        )}
        {waiting && <p>{phase.force ? "Stopping it…" : "Asked to close. Waiting up to 5 seconds…"}</p>}
        {phase.at === "still" && (
          <p className="fg2">
            {phase.force
              ? "Even a forced stop did not end it. It most likely waits for a drive or a device and ends when that answers."
              : "It was asked to close and did not. Force stop ends it at once, without a chance to save."}
          </p>
        )}
        {phase.at === "refused" && (
          <>
            {phase.ended > 0 && <p>{processes(phase.ended)} ended.</p>}
            {phase.list.slice(0, 6).map(([p, why]) => (
              <div className="note" key={p.pid}>
                <Icon name="lock" />
                <span>
                  <b>{p.name}</b> keeps running. {why}
                </span>
              </div>
            ))}
          </>
        )}
      </div>
      <div className="df">
        <button className="btn" onClick={end}>
          {phase.at === "ask" && group.length ? "Cancel" : phase.at === "still" && !phase.force ? "Leave it running" : "Close"}
        </button>
        {phase.at === "ask" && group.length > 0 && (
          <button className="btn dan fill" onClick={() => void run(false)}>
            {chat ? "Stop chat" : target.kind === "app" ? "End app" : "End"}
          </button>
        )}
        {phase.at === "still" && !phase.force && (
          <button className="btn dan fill" onClick={() => void run(true, phase.left)}>
            Force stop
          </button>
        )}
      </div>
    </Dialog>
  );
}
