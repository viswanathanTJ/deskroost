// "Last prompt first" moves the tabs in tmux too, so that the Terminal screen and any other terminal have the same order.

import type { PcId, WindowId } from "./proto";
import { chatsByUse, getState, hub, onChange, tabsArranged, windowsOf } from "./state";
import { movesTo, tabsArrangedBy } from "./tab-order";

/** A prompt may be followed by another one. */
const CALM = 1000;
/** After a start of the PC its tabs come back one by one, by their numbers. Nothing may move until they are all there. */
const NEW_TABS = 10_000;
/** What did not work is not tried again before that. */
const AGAIN = 60_000;

interface Plan {
  pc: PcId;
  /** The wanted order. */
  then: string;
  moves: { window: WindowId; beside: WindowId }[];
}
function plan(): Plan | null {
  const s = getState();
  const data = s.pc ? s.data[s.pc] : undefined;
  if (!s.pc || !data?.tmux || !data.chats || data.old || !tabsArranged(s) || !s.pcs.some((p) => p.id === s.pc && p.online)) return null;
  // An older DeskRoost there does not tell when the prompts were, and then the work of Claude would move the tabs.
  if (!data.chats.some((c) => c.prompted_at)) return null;
  const chats = chatsByUse(data);
  const rows = data.tmux.sessions.map((x) => ({ now: x.windows.map((w) => w.id), then: tabsArrangedBy(x.windows, chats).map((w) => w.id) }));
  return {
    pc: s.pc,
    then: rows.map((r) => r.then.join(" ")).join("|"),
    moves: rows.flatMap((r) => movesTo(r.now, r.then)),
  };
}

let timer = 0;
let moving = false;
/** The same for the same tabs in any order, and since when there are these. */
let tabs = { known: "", since: 0 };
let failed = { then: "", at: 0 };
function look() {
  const now = Date.now();
  const { pc, data } = getState();
  const known = [pc, ...windowsOf(data[pc ?? ""]?.tmux).map((w) => w.id).sort()].join(" ");
  if (known !== tabs.known) tabs = { known, since: now };
  if (moving || timer) return;
  const p = plan();
  if (!p?.moves.length || (failed.then === p.then && now - failed.at < AGAIN)) return;
  // Pages on two devices want the same. The one in view goes first, and then the other one has nothing to do.
  const calm = document.hidden ? 3 * CALM : CALM;
  timer = window.setTimeout(() => void move(), Math.max(calm, tabs.since + NEW_TABS - now));
}
async function move() {
  timer = 0;
  const p = plan();
  // New ones came meanwhile.
  if (!p || Date.now() - tabs.since < NEW_TABS) return look();
  moving = true;
  try {
    for (const { window, beside } of p.moves) await hub.request(p.pc, { op: "move_window", window, beside, after: false });
    // Until tmux has told the new order.
    await new Promise((done) => setTimeout(done, CALM));
  } catch {
    // The page shows the order anyway.
    failed = { then: p.then, at: Date.now() };
  }
  moving = false;
  look();
}
onChange(look);
