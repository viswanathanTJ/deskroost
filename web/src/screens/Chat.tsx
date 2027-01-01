// One Claude chat as text. It is the chat that runs in tmux: the terminal shows the same one.

import { memo, type ReactNode, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { followChat } from "../docks";
import { ChatFind } from "./ChatFind";
import { later, NARROW } from "../focus";
import { hideDoc } from "../docs";
import { keepInView, lastView, newest } from "../last-view";
import { copied, CopyBox, copyBox } from "../CopyBox";
import { addressIn, openPath } from "../open-path";
import { pathBehind, pathOf } from "../paths";
import { moveTab, inShell, newChat, startChat as start } from "../keys";
import type { Chat as Live } from "../proto";
import { chatsInOrder, chatsToStep, chatTabs, getState, go, holdRound, hub, openChat, seatChats, selectPc, setLook, setState, showChat, stepAtWork, stepChat, showPane, useApp, useCurrentPc, usePcData, waitingIn, windowsOf } from "../state";
import {
  BUILT_IN,
  type Command,
  commandAt,
  diffOf,
  type Item,
  type Key,
  matching,
  type Place,
  type Row,
  arrived,
  rowsOf,
  withCommand,
  withoutMarks,
  withSlash,
  type Screen,
  type Seat,
  type AgentAct,
  waiting,
  type Step,
  stepText,
  workText,
} from "../talk";
import { picturesIn } from "../files";
import { ACCEPT, addPictures, dropPicture, giveBack, type Picture, takePictures, usePictures } from "../pictures";
import { ACTIVE_HOURS, type ChatOrder, isActive, ORDERS, pickChats, put as putAt, seated } from "../chat-order";
import { steady } from "../steady";
import { markOf, bytes, chatName, duration, Icon, modelName, Segments, shortPath, StateMark, toast } from "../ui";
import { below, hasAnswers, runningIn, taskView, uncovered } from "../claude-view";
import { between, canSpeak, hintsFor, listen, type Listening, type Voice } from "../voice";
import { forget, keepAwake, lastUse, letSleep, NapStrip, wake } from "../naps";
import { ChatPicker } from "../ChatPicker";
import { freed, goesOnAs, held, isAsleep, isAway, isClosed, isFolded, unused } from "../sleep";
import { Tabs } from "../Tabs";
import { PhoneUsage } from "../TopItems";
import { Again, Ask, Context, ModeButton, ModelButton, Notices, TaskCard, Waits, Working } from "./chat-parts";
import { type Links, Markdown } from "./disk/Markdown";
import { askToEnd, closeTab } from "./ending";
import { type By, useTwice } from "../twice";
import { sticks } from "./stick";
import { useSwipe } from "./swipe";
import { useCarry } from "./carry";
import { Beside, Changes, countOf, DockBar, Files, useGit } from "./Workspace";
import { intoSide, Part, RunningButton, Side, type SideState, useSide, sideWidth, Strip, Title } from "./Side";
import "./chat.css";

// ------------------------------------------------------------ data

interface Kept {
  items: Item[];
  rows: Row[];
  older: number | null;
  next: Place | null;
  /** Sent from here and not in the chat yet. */
  sent: { id: number; text: string; pictures: Picture[]; /** The PC said that it waits. */ waited?: boolean; /** The PC cannot be reached. */ offline?: boolean }[];
  draft: string;
}
/** Chats that were open stay ready. */
const KEPT = new Map<string, Kept>();
const MOST_KEPT = 12;
/** The page that shows a chat. A message may arrive when its chat was left, or opened again. */
const SHOWN = new Map<string, { change(c: Partial<Kept>): void; now(): Kept }>();
const keep = (key: string, kept: Kept) => {
  KEPT.delete(key);
  KEPT.set(key, kept);
  for (const k of KEPT.keys()) if (KEPT.size > MOST_KEPT) KEPT.delete(k);
};
/** Messages of a chat go out one after the other. */
const TURNS = new Map<string, Promise<void>>();
/** A page that stays open for days must not grow without end. */
const MOST_ITEMS = 1500;
const EMPTY: Kept = { items: [], rows: [], older: null, next: null, sent: [], draft: "" };
/** What the terminal of a chat showed last. It is one for the chat and all of its agents. */
const SCREENS = new Map<string, Screen>();
// The page opens with the end of the chat that was read last. It is asked for anew, because `next` is not known.
if (lastView?.talk) KEPT.set(lastView.talk.key, { ...EMPTY, items: lastView.talk.items, rows: rowsOf(lastView.talk.items, []) });
keepInView(() => {
  const { pc, chat } = getState();
  const key = `${pc} ${chat}`;
  const items = newest(KEPT.get(key)?.items ?? []);
  return items.length ? { talk: { key, items } } : {};
});
let numbers = 0;
/** What is read stays in place when something above it grows. */
const KEEPS_PLACE = CSS.supports("overflow-anchor", "auto");
/** Older messages are asked for this many screens before the top, so a quick swipe does not run into it. */
const AHEAD = 5;
/** Claude has read a message, which then comes with the others, or somebody took it back in the terminal. */
const ARRIVES_WITHIN = 3000;
const pause = (ms: number) => new Promise((r) => setTimeout(r, ms));

function useTalk(pc: string, id: string, seat: Seat | null, mark: { current: number | null }, shows: (s: Screen) => void, stuck: { current: boolean }) {
  const key = `${pc} ${id}`;
  const [kept, setKept] = useState<Kept>(() => KEPT.get(key) ?? EMPTY);
  const now = useRef(kept);
  const put = useCallback(
    (change: Partial<Kept>) => {
      now.current = { ...now.current, ...change };
      keep(key, now.current);
      setKept(now.current);
    },
    [key],
  );
  useLayoutEffect(() => {
    const me = { change: put, now: () => now.current };
    SHOWN.set(key, me);
    return () => {
      if (SHOWN.get(key) === me) SHOWN.delete(key);
    };
  }, [key, put]);
  const pane = seat?.pane;
  const pid = seat?.pid;
  const [trouble, setTrouble] = useState("");
  useEffect(() => {
    let on = true;
    const at = pane && pid ? { pane, pid } : null;
    const page = async (before: number | null) => {
      const r = await hub.request(pc, { op: "talk", do: "page", chat: id, before });
      if (r.is !== "page") throw new Error("unexpected answer");
      return r.data;
    };
    const run = async () => {
      let again = false;
      while (on) {
        if (document.visibilityState !== "visible") {
          await new Promise((r) => document.addEventListener("visibilitychange", r, { once: true }));
          continue;
        }
        try {
          if (!now.current.next || again) {
            const { items, older, next } = await page(null);
            if (!on) return;
            put({ items, rows: rowsOf(items, now.current.rows), older, next, sent: unsent(now.current.sent, items) });
            again = false;
          }
          const after = now.current.next;
          if (!after) continue;
          // The answer comes when there is something new. Waiting for it is not trouble any more.
          const waits = window.setTimeout(() => on && setTrouble((t) => (t === "offline" ? "" : t)), 1000);
          const r = await hub.request(pc, { op: "talk", do: "more", chat: id, after, at, seen: mark.current }).finally(() => clearTimeout(waits));
          if (!on || r.is !== "more") return;
          setTrouble("");
          const { items, next, screen } = r.data;
          again = r.data.again;
          const change: Partial<Kept> = again ? {} : { next };
          if (screen) shows(screen);
          if (items.length) {
            change.items = [...now.current.items, ...items];
            if (change.items.length > MOST_ITEMS && stuck.current) {
              // The start can be loaded again only from a known place, so everything is. Not while somebody reads further up.
              again = true;
            }
            change.rows = rowsOf(change.items, now.current.rows);
            change.sent = unsent(now.current.sent, items);
          }
          if (Object.keys(change).length > 1 || items.length) put(change);
          else if (change.next) now.current = { ...now.current, next };
        } catch (e) {
          if (!on) return;
          if (getState().link !== "online") {
            // The top of the page says so. This is about the chat only.
            await hub.online();
            continue;
          }
          setTrouble(e instanceof Error ? e.message : "no answer");
          await pause(1500);
        }
      }
    };
    void run();
    return () => {
      on = false;
    };
  }, [pc, id, pane, pid, put, mark, shows, stuck]);

  const loading = useRef(false);
  const loadOlder = useCallback(async () => {
    const before = now.current.older;
    if (before === null || loading.current) return;
    loading.current = true;
    try {
      const r = await hub.request(pc, { op: "talk", do: "page", chat: id, before });
      if (r.is === "page" && now.current.older === before) {
        const items = [...r.data.items, ...now.current.items];
        put({ items, rows: rowsOf(items, now.current.rows), older: r.data.older });
      }
    } catch {
      // Scrolling asks again.
    } finally {
      loading.current = false;
    }
  }, [pc, id, put]);
  return { kept, put, now, trouble, loadOlder };
}
function unsent(sent: Kept["sent"], items: Item[]): Kept["sent"] {
  let left = sent;
  for (const i of items) {
    if (i.kind !== "user" || !left.length) continue;
    const found = arrived(left.map((s) => s.text), i.text);
    if (found.length) left = left.filter((_, n) => !found.includes(n));
  }
  return left;
}

// ------------------------------------------------------------ the page

/** `null`: no chat is chosen. */
export function ChatPage({ id }: { id: string | null }) {
  const right = useApp((x) => x.look.side === "right" && !x.phone);
  const pc = useCurrentPc();
  const phone = useApp((s) => s.phone);
  const left = useApp((s) => s.left);
  const { chats, tmux } = usePcData();
  const live = chats?.find((c) => c.id && c.id === id) ?? null;
  const last = useRef<Live | null>(null);
  const next = chats && id ? goesOnAs(chats, id, last.current?.id === id ? last.current : null) : undefined;
  if (live && !next) last.current = live;
  const known = live ?? (last.current?.id === id ? last.current : null);
  useEffect(() => {
    if (!next || !id) return;
    if (pc) followChat(pc.id, id, next);
    openChat(next, true);
  }, [next, id]);
  if (!pc) return null;
  const w = (live?.pane && windowsOf(tmux).find((x) => x.panes.some((p) => p.id === live.pane))) || null;
  const list = phone ? !id : left !== null;
  return (
    <>
      {!phone && <Tabs view="chat" w={w} hasChat={!!live?.pane} />}
      <div className={`talk ${right ? "right" : ""}`}>
        {!phone && <Strip />}
        {list && (phone || !id) && (phone ? <List id={id} /> : <aside className="tside" style={{ width: sideWidth() }}><List id={id} /></aside>)}
        {id ? (
          <Conversation key={`${pc.id} ${id}`} pc={pc.id} name={pc.name} online={pc.online} id={id} live={live} known={known} />
        ) : (
          !phone && (
            <section className="tnone">
              {chats ? (
                <>
                  <p>No Claude chat is running on {pc.name}.</p>
                  <button className="btn pri" disabled={!pc.online} onClick={newChat}>
                    <Icon name="plus" />
                    New chat
                  </button>
                </>
              ) : (
                <p>{pc.online ? "Loading the chats…" : `${pc.name} is offline.`}</p>
              )}
            </section>
          )
        )}
      </div>
    </>
  );
}

function endChat(c: Live) {
  if (!isClosed(c)) return askToEnd({ kind: "chat", pid: c.pid, name: chatName(c) });
  // Nothing runs that could end. Its text stays among the earlier chats.
  const { pc, data } = getState();
  const tab = windowsOf(data[pc ?? ""]?.tmux).find((w) => w.panes.some((p) => p.id === c.pane));
  if (tab?.panes.length === 1) void closeTab(tab.id);
  else if (pc && c.id) forget(pc, c.id);
}

/** The PC does not know what is written here and not sent. It lets those chats sleep only after a while without this. */
setInterval(() => {
  const drafts = new Map<string, string[]>();
  for (const [key, kept] of KEPT) {
    const [pc = "", chat = ""] = key.split(" ");
    if (kept.draft.trim()) drafts.set(pc, [...(drafts.get(pc) ?? []), chat]);
  }
  for (const [pc, chats] of drafts) if (getState().data[pc]?.chats?.some((c) => c.sleep)) hub.request(pc, { op: "sleep", do: "drafts", chats }).catch(() => {});
}, 60_000);

/** The list is drawn anew with each chat. */
let lastQuery = "";
function List({ id }: { id: string | null }) {
  const [query, setText] = useState(lastQuery);
  const setQuery = (q: string) => setText((lastQuery = q));
  const pc = useCurrentPc();
  const phone = useApp((s) => s.phone);
  const pcs = useApp((s) => s.pcs);
  const all = useApp((s) => s.data);
  const data = usePcData();
  const text = query.toLowerCase();
  // As in the tabs above. 0: not in a tab.
  const tabs = chatTabs();
  const order = useApp((s) => s.look.chatOrder);
  const activeOnly = useApp((s) => s.look.chatActive);
  const running = chatsInOrder(data);
  const awake = running.filter((c) => !isFolded(c, Date.now()));
  const active = awake.filter((c) => isActive(c, Date.now())).length;
  // A search looks at all of them.
  const seats = useApp((s) => s.seats[s.pc ?? ""]);
  const numbered = (c: Live) => ({ c, n: tabs.findIndex((w) => w.panes.some((p) => p.id === c.pane)) + 1 });
  const fits = (c: Live) => `${c.name ?? ""} ${c.cwd} ${c.profile} ${modelName(c.model)}`.toLowerCase().includes(text);
  const shown = pickChats(awake, order, activeOnly && !text, id, Date.now(), seats).filter(fits).map(numbered);
  const naps = pickChats(running.filter((c) => isFolded(c, Date.now())), "used", false, null, 0).filter(fits).map(numbered);
  const [open, setOpen] = useState(!activeOnly);
  const idle = unused(awake, id, Date.now());
  const carry = useCarry((from, to) => {
    const next = putAt(shown, from, to);
    if (order === "tabs") {
      const home = (x: (typeof shown)[number] | undefined) => tabs.find((w) => w.panes.some((p) => p.id === x?.c.pane))?.id;
      const [mine, beside] = [home(shown[from]), home(next[from < to ? to - 1 : to + 1])];
      if (mine && beside && moveTab(mine, beside, from < to)) return;
      toast("Only tabs of one session change places. The chats are in your own order now");
    } else if (order !== "mine") toast("The chats are in your own order now", "ok");
    seatChats(seated(pickChats(running, order, false, id, Date.now(), seats), next.map((x) => x.c)));
  });
  const newOne = (
    <button className="btn pri icon" aria-label="New chat" title="New chat (Alt+N)" disabled={!pc?.online} onClick={newChat}>
      <Icon name="plus" />
    </button>
  );
  return (
    <section className="tlist" aria-label={`Chats on ${pc?.name}`}>
      {!phone && (
        <Title name="Chats">
          <button className="btn ghost icon" aria-label="New chat" title="New chat (Alt+N)" disabled={!pc?.online} onClick={newChat}>
            <Icon name="plus" />
          </button>
        </Title>
      )}
      <header>
        <label className="field grow">
          <Icon name="search" />
          <span className="sr">Search chats</span>
          <input
            placeholder="Search chats"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && shown[0]) showChat(shown[0].c);
              if (e.key === "Escape") setQuery("");
            }}
          />
        </label>
        {phone && newOne}
      </header>
      <div className="tlsort">
        <Segments<"active" | "all">
          label="Which chats"
          value={activeOnly ? "active" : "all"}
          options={[
            ["active", <span key="a" title={`Working, waiting for you, or with background work, or finished in the last ${ACTIVE_HOURS} hours`}>Active <span className="num mut">{active}</span></span>],
            ["all", <span key="b">All <span className="num mut">{running.length}</span></span>],
          ]}
          onChange={(v) => setLook({ chatActive: v === "active" })}
        />
        <select className="inp" aria-label="Order of the chats" value={order} onChange={(e) => setLook({ chatOrder: e.target.value as ChatOrder })}>
          {ORDERS.map(([id, name]) => (
            <option key={id} value={id}>
              {name}
            </option>
          ))}
        </select>
      </div>
      {!text && awake.length > 0 && awake.some((c) => c.sleep) && (
        <div className="tlsec">
          <b>Awake</b>
          <span className="num">
            {awake.filter((c) => !isAsleep(c)).length} · {bytes(held(awake))}
          </span>
          {idle.length > 0 && pc && (
            <button className="btn" disabled={!pc.online} title={`Not used for 15 minutes: ${idle.map(chatName).join(", ")}. ${bytes(held(idle))}`} onClick={() => void letSleep(pc.id, idle)}>
              Let {idle.length} sleep now
            </button>
          )}
        </div>
      )}
      <div className="tlrows" ref={carry.box}>
        {shown.map(({ c, n }, i) => (
          <div className={`tlrow ${isAsleep(c) ? "asleep" : ""}`} key={c.pid} {...carry.row(i, shown.length)}>
            <button
              data-key={!phone && n && n < 10 ? n : undefined}
              aria-current={!!c.id && c.id === id}
              disabled={!c.id && !c.pane}
              title={`${n && n < 10 ? `Ctrl+${n} · ` : ""}${modelName(c.model)} · ${bytes(c.rss_bytes)}`}
              onClick={() => {
                showChat(c);
                // It is open already, so nothing else takes the keyboard there.
                if (!phone && c.id === id) document.querySelector<HTMLElement>(".tbox textarea")?.focus();
              }}
            >
              <span className="tlnum num">{n || ""}</span>
              <StateMark state={markOf(c)} />
              <span className="two grow">
                <span className="tlname">
                  <b className={`ell ${c.state === "waiting" ? "c-amber" : ""}`}>{chatName(c)}</b>
                  {!!c.running && (
                    <span className="tlruns num" title="Agents and background tasks at work">
                      <span className="tbullet live" aria-hidden />
                      {c.running}
                      <span className="sr"> at work</span>
                    </span>
                  )}
                  {c.state_since && <time>{duration(Date.now() - c.state_since)}</time>}
                </span>
                <small className="ell">
                  {c.state === "waiting" && <span className="c-amber">Waiting for you · </span>}
                  {markOf(c) === "background" && <span className="c-cyan">Background work · </span>}
                  {c.sleep?.branched && "Before the branch · "}
                  {c.detached && "Without a tab · "}
                  {shortPath(c.cwd)}
                </small>
              </span>
            </button>
            {phone && (
              <button className="btn ghost icon" aria-label={`End the chat ${chatName(c)}`} disabled={!pc?.online} onClick={() => endChat(c)}>
                <Icon name="stop" />
              </button>
            )}
            {shown.length > 1 && (
              <button className="btn ghost icon tlgrip" aria-label={`Move ${chatName(c)}, now number ${i + 1}. The arrow keys move it too.`} title="Drag to move" {...carry.grip(i, shown.length)}>
                <Icon name="grip" />
              </button>
            )}
          </div>
        ))}
        {naps.length > 0 && (
          <div className="tlnaps">
            <button className="tlsec" aria-expanded={open || !!text} onClick={() => setOpen(!open)}>
              <Icon name="chevr" />
              <b>Asleep</b>
              <span className="num">
                {naps.length} · {bytes(freed(naps.map((x) => x.c)))} freed
              </span>
            </button>
            {(open || !!text) &&
              naps.map(({ c, n }) => (
                <div className="tlrow asleep" key={c.pid}>
                  <button data-key={!phone && n && n < 10 ? n : undefined} aria-current={c.id === id} title={n && n < 10 ? `Ctrl+${n}` : undefined} onClick={() => showChat(c)}>
                    <span className="tlnum num">{n || ""}</span>
                    <StateMark state="asleep" />
                    <span className="two grow">
                      <span className="tlname">
                        <b className="ell">{chatName(c)}</b>
                        <time>{lastUse(c)}</time>
                      </span>
                      <small className="ell">{shortPath(c.cwd)}</small>
                    </span>
                  </button>
                  {phone && (
                    <button className="btn ghost icon" aria-label={`Close the chat ${chatName(c)}`} disabled={!pc?.online} onClick={() => endChat(c)}>
                      <Icon name="x" />
                    </button>
                  )}
                </div>
              ))}
          </div>
        )}
        {data.chats && !shown.length && !(text && naps.length) && <p className="mut">{text ? "No chats match." : running.length ? `No chat was active in the last ${ACTIVE_HOURS} hours. “All” shows the others.` : "No chats are running."}</p>}
      </div>
      <footer>
        {pcs
          .filter((p) => p.id !== pc?.id)
          .map((p) => {
            const other = all[p.id]?.chats;
            const waiting = waitingIn(other).length;
            return (
              <button className="tlpc" key={p.id} title={`Show the chats on ${p.name}`} onClick={() => selectPc(p.id)}>
                <StateMark state={p.online ? "ok" : "off"} />
                <b className="ell">{p.name}</b>
                <small className="grow">
                  {!p.online ? "offline" : other ? `${other.length} ${other.length === 1 ? "chat" : "chats"}` : ""}
                  {waiting > 0 && <span className="c-amber"> · {waiting} waiting</span>}
                </small>
                <Icon name="swap" />
              </button>
            );
          })}
      </footer>
    </section>
  );
}

interface Chosen {
  pc: string;
  /** The PC's name. */
  name: string;
  online: boolean;
  id: string;
  live: Live | null;
  known: Live | null;
}
type PhonePart = "chat" | "files" | "changes" | "terminal";
const PHONE_PARTS: [PhonePart, string][] = [
  ["chat", "Chat"],
  ["files", "Files"],
  ["changes", "Changes"],
  ["terminal", "Terminal"],
];
/** The chat, or the one of its agents that its terminal shows. */
function Conversation(p: Chosen) {
  const key = `${p.pc} ${p.id}`;
  const [last, setScreen] = useState(() => SCREENS.get(key) ?? null);
  // What stood there before it was closed is no longer true.
  const screen = isClosed(p.live) ? null : last;
  const mark = useRef(last?.mark ?? null);
  const starts = useRef(false);
  starts.current = isAway(p.live);
  const shows = useCallback(
    (now: Screen) => {
      // While Claude starts, whatever its terminal shows looks like a question. A real one has answers to choose from.
      if (starts.current && now.ask.length && !hasAnswers(now.ask)) {
        mark.current = now.mark;
        return;
      }
      const before = SCREENS.get(key)?.foot ?? [];
      // A question stands in the place of all that is below the input line.
      const s = { ...now, foot: now.ask.length && !now.foot.length ? before : uncovered(now.foot, before) };
      mark.current = s.mark;
      SCREENS.delete(key);
      SCREENS.set(key, s);
      for (const k of SCREENS.keys()) if (SCREENS.size > MOST_KEPT) SCREENS.delete(k);
      setScreen(s);
    },
    [key],
  );
  const talk = (p.live && screen?.viewing) || p.id;
  const { pc, live } = p;
  const closed = isClosed(live);
  const seat = useMemo<Seat | null>(() => (live?.pane && !closed ? { pane: live.pane, pid: live.pid } : null), [live?.pane, live?.pid, closed]);
  const turn = useRef<Promise<unknown>>(Promise.resolve());
  const agent = useCallback(
    (act: AgentAct, row: number, label: string, total: number) => {
      if (!seat) return;
      const said = () => (act === "stop" ? toast("Told this agent to stop") : act === "view" && document.querySelector<HTMLElement>("html:not(.phone) .tbox textarea")?.focus());
      // Each one looks at Claude's list and moves in it, so two at once would lose their way.
      const ask = () => hub.request(pc, { op: "talk", do: "agent", at: seat, act, row, label, total });
      turn.current = turn.current.then(ask).then(said, (e: Error) => toast(`That did not work: ${e.message}`, "err"));
    },
    [pc, seat],
  );
  /** In Claude's own list, which it opens for that. */
  const stopTask = useCallback(
    (name: string, newer: number, of: number): Promise<void> => {
      if (!seat) return Promise.resolve();
      const ask = () => hub.request(pc, { op: "talk", do: "stop_task", at: seat, name, newer, of });
      const done = turn.current.then(ask).then(
        () => toast(`Stopped: ${name}`, "ok"),
        (e: Error) => toast(`Not stopped: ${e.message}`, "err"),
      );
      turn.current = done;
      return done;
    },
    [pc, seat],
  );
  const running = runningIn(seat ? screen : null);
  const side = useSide(running.count);
  const manage = () => {
    if (seat) hub.request(pc, { op: "talk", do: "say", at: seat, text: "/tasks", pictures: [] }).catch((e: Error) => toast(`That did not work: ${e.message}`, "err"));
    if (!side.beside) side.show(false);
  };
  const phone = useApp((s) => s.phone);
  const left = useApp((s) => s.left);
  const cwd = (live ?? p.known)?.cwd ?? null;
  const view = useGit(pc, cwd, live?.state === "running");
  const [onPhone, setOnPhone] = useState<PhonePart>("chat");
  // A mention is for the message box.
  useEffect(() => {
    const back = () => setOnPhone("chat");
    const show = (e: Event) => {
      hideDoc();
      setOnPhone((e as CustomEvent<PhonePart>).detail);
    };
    addEventListener("deskroost-mention", back);
    addEventListener("deskroost-part", show);
    return () => {
      removeEventListener("deskroost-mention", back);
      removeEventListener("deskroost-part", show);
    };
  }, []);
  const changed = countOf(view.git);
  useEffect(() => {
    setState({ changed });
    return () => setState({ changed: 0 });
  }, [changed]);
  const now = useApp((s) => {
    const d = s.docs[key];
    return d && !d.hidden ? d.paths[d.at] : undefined;
  });
  const mid = useRef<HTMLDivElement>(null);
  const [narrow, setNarrow] = useState(false);
  useLayoutEffect(() => {
    const el = mid.current;
    if (!el) return;
    const measure = () => {
      const now = el.clientWidth < NARROW;
      // The file is about to cover the message box. Whoever writes there goes on.
      if (now && document.activeElement?.closest(".tbox")) hideDoc();
      setNarrow(now);
    };
    measure();
    const size = new ResizeObserver(measure);
    size.observe(el);
    return () => size.disconnect();
  }, []);
  const large = useApp((s) => !!s.docs[key]?.large);
  /** Under a file or another part nobody sees what they type. */
  const covered = (now !== undefined && (large || narrow)) || (phone && !!cwd && onPhone !== "chat");
  const under = useApp((s) => !!s.docks[key]?.open && !!s.docks[key]?.large) && !phone;
  /** The bar lies over the file that was opened from it. */
  const then = () => {
    if (side.beside) return;
    side.show(false);
    later(".tdoc .dtab [aria-current=true]");
  };
  const agents = <Side side={side} running={running} asks={!!screen?.ask.length} manage={manage} agent={agent} stopTask={seat && screen?.stops ? stopTask : null} />;
  const part =
    left === "chats" ? (
      <Part side={side} name="Chats">
        <List id={p.id} />
      </Part>
    ) : left === "agents" ? agents : (
      <Part side={side} name={left === "files" ? "Files" : "Changes"}>
        {!cwd ? <><Title name={left === "files" ? "Files" : "Changes"} /><p className="tnote">This chat is not running.</p></> : left === "files" ? <Files key={cwd} pc={pc} cwd={cwd} view={view} now={now} then={then} /> : <Changes view={view} now={now} then={then} />}
      </Part>
    );
  return (
    <div className={`tduo ${side.beside ? "beside" : ""}`} ref={side.box}>
      {phone && !!cwd && (
        <div className="tpick" role="group" aria-label="Parts of the chat">
          {PHONE_PARTS.filter(([id]) => id !== "terminal" || live?.pane).map(([id, name]) => (
            <button
              key={id}
              aria-pressed={onPhone === id}
              onClick={() => {
                setOnPhone(id);
                hideDoc();
              }}
            >
              {name}
              {id === "changes" && changed > 0 && <span className="num"> {changed}</span>}
            </button>
          ))}
        </div>
      )}
      <div className="tupper" inert={under}>
      {side.open && !phone && part}
      <div className="tmid" ref={mid}>
        <div style={{ display: "contents" }} inert={covered}>
          <Talk key={talk} {...p} seat={seat} talk={talk} screen={screen} mark={mark} shows={shows} side={side} running={running.count} stopTask={stopTask} />
        </div>
        {phone && cwd && onPhone !== "chat" && (
          <div className="tcover">
            {onPhone === "files" && <Files key={cwd} pc={pc} cwd={cwd} view={view} now={now} />}
            {onPhone === "changes" && <Changes view={view} now={now} />}
            {onPhone === "terminal" && <DockBar pc={pc} chat={p.id} chatPane={live?.pane ?? null} whole />}
          </div>
        )}
        <Beside pc={pc} chat={p.id} cwd={cwd ?? "/"} view={view} />
      </div>
      </div>
      {!phone && <DockBar pc={pc} chat={p.id} chatPane={live?.pane ?? null} />}
      {side.open && phone && agents}
    </div>
  );
}
function Talk(p: Chosen & { seat: Seat | null; side: SideState; running: number; talk: string; screen: Screen | null; mark: { current: number | null }; shows(s: Screen): void; stopTask(name: string, newer: number, of: number): Promise<void> }) {
  const { pc, id, live, known, talk, screen, seat } = p;
  const phone = useApp((s) => s.phone);
  const link = useApp((s) => s.link);
  // An open chat has its own title bar, and a phone has no room for two.
  useLayoutEffect(() => {
    const root = document.documentElement;
    root.classList.add("inchat");
    return () => root.classList.remove("inchat");
  }, []);
  const stuck = useRef(true);
  const { kept, put, now, trouble, loadOlder } = useTalk(pc, talk, seat, p.mark, p.shows, stuck);
  const { rows, sent, older } = kept;
  /** What is being taken back: one message, or all of them. */
  const [taking, setTaking] = useState<string | true | null>(null);
  /** Just taken back. The PC tells what waits a moment later. */
  const [back, setBack] = useState<{ mark: number | undefined; waits: string[] }>({ mark: 0, waits: [] });
  const waits = useMemo(() => {
    const gone = back.mark === screen?.mark ? [...back.waits] : [];
    const left = screen?.waits?.filter((w) => !gone.includes(w) || !gone.splice(gone.indexOf(w), 1));
    return waiting(sent, left);
  }, [sent, screen, back]);
  // Claude gives back all of them even for one, so meanwhile the others are gone for a moment as well.
  const still = useRef(waits);
  if (taking === null) still.current = waits;
  useEffect(() => {
    for (const w of waits) if (w.mine && w.waits !== null) w.mine.waited = true;
    const lost = waits.flatMap((w) => (w.mine?.waited && w.waits === null ? [w.mine.id] : []));
    if (!lost.length || !screen?.waits) return;
    const timer = window.setTimeout(() => put({ sent: now.current.sent.filter((s) => !lost.includes(s.id)) }), ARRIVES_WITHIN);
    return () => clearTimeout(timer);
  }, [waits, screen, put, now]);
  const whole = useRef<HTMLElement>(null);
  const { chats } = usePcData();
  useApp((s) => s.look);
  useEffect(holdRound, [id, !chats]);
  const steps = phone ? chatsToStep() : [];
  const at = steps.findIndex((c) => c.id === id);
  const others = steps.some((c) => c.id !== id);
  const pull = useSwipe(whole, phone && others, (way) => stepChat(way, true));
  const beside = pull && (steps[at + pull.way] ?? null);
  const lastWork = rows.findLastIndex((r) => r.kind === "work");
  const box = useRef<HTMLDivElement>(null);
  const top = useRef(0);
  const [away, setAway] = useState(false);

  // Stays at the newest line, or at what is read when older messages come in above.
  const seen = useRef({ height: 0, first: "" });
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const first = rows[0]?.id ?? "";
    if (stuck.current) el.scrollTop = el.scrollHeight;
    // Browsers keep the place themselves, without stopping the finger, but not at the very top.
    else if (seen.current.first && first !== seen.current.first && (!KEEPS_PLACE || el.scrollTop < 1)) el.scrollTop += el.scrollHeight - seen.current.height;
    top.current = el.scrollTop;
    seen.current = { height: el.scrollHeight, first };
  }, [rows, waits, screen]);
  useEffect(() => {
    const el = box.current;
    const inner = el?.firstElementChild;
    if (!el || !inner) return;
    // Pictures, opened steps and the phone keyboard change the height too.
    const size = new ResizeObserver(() => {
      if (stuck.current) el.scrollTop = el.scrollHeight;
      seen.current.height = el.scrollHeight;
      top.current = el.scrollTop;
    });
    size.observe(inner);
    size.observe(el);
    return () => size.disconnect();
  }, []);
  const scrolled = () => {
    const el = box.current;
    if (!el) return;
    stuck.current = sticks({ stuck: stuck.current, top: top.current }, { top: el.scrollTop, height: el.scrollHeight, view: el.clientHeight });
    top.current = el.scrollTop;
    setAway(!stuck.current);
    if (el.scrollTop < AHEAD * el.clientHeight) void loadOlder();
  };
  /** While reading, whatever is typed goes to the message box. */
  const reading = (e: React.KeyboardEvent) => {
    if (e.target !== box.current || e.ctrlKey || e.altKey || e.metaKey || e.nativeEvent.isComposing) return;
    const back = e.key === "Enter" || e.key === "Escape";
    if (!back && (e.key.length !== 1 || e.key === " ")) return;
    const area = document.querySelector<HTMLElement>(".tbox textarea");
    if (!area) return;
    area.focus();
    if (back) e.preventDefault();
  };
  // A short page may not fill the screen, and then nothing can be scrolled. One that came may already be read through.
  useEffect(() => {
    const el = box.current;
    if (el && older !== null && (el.scrollHeight < el.clientHeight * 2 || (!stuck.current && el.scrollTop < AHEAD * el.clientHeight))) void loadOlder();
  }, [older, rows, loadOlder]);

  const say = useCallback(
    async (text: string, pictures: Picture[] = []) => {
      const asleep = isAway(live);
      if (!seat && !asleep) return;
      const mine = { id: ++numbers, text, pictures };
      stuck.current = true;
      put({ sent: [...now.current.sent, mine] });
      const key = `${pc} ${talk}`;
      const kept = () => SHOWN.get(key)?.now() ?? KEPT.get(key) ?? EMPTY;
      const change = (c: Partial<Kept>) => {
        const shown = SHOWN.get(key);
        if (shown) shown.change(c);
        else keep(key, { ...kept(), ...c });
      };
      const gone = () => change({ sent: kept().sent.filter((s) => s.id !== mine.id) });
      const offline = (offline: boolean) => change({ sent: kept().sent.map((s) => (s.id === mine.id ? { ...s, offline } : s)) });
      const before = TURNS.get(key);
      let next = () => {};
      TURNS.set(key, new Promise((r) => (next = r)));
      await before;
      try {
        const files = pictures.flatMap((p) => p.path ?? []);
        const once = Array.from(crypto.getRandomValues(new Uint32Array(4)), (n) => n.toString(36)).join("-");
        // Its PC keeps the message until Claude can take it, also when this page is closed by then.
        const ask = (): Promise<unknown> => (asleep || !seat ? wake(pc, id, text, files, once) : hub.request(pc, { op: "talk", do: "say", at: seat, text, pictures: files, once }));
        await steady(ask, { waits: () => offline(true), ready: () => hub.online() });
        offline(false);
        // A command such as /model answers on Claude's screen, not as a message.
        if (/^[/!#]/.test(text)) window.setTimeout(gone, 1500);
      } catch (e) {
        gone();
        giveBack(`${pc} ${id}`, pictures);
        const { draft } = kept();
        change({ draft: draft ? `${text}\n${draft}` : text });
        toast(`Not sent: ${e instanceof Error ? e.message : "no answer"}`, "err");
      } finally {
        next();
      }
    },
    [pc, id, talk, seat, live, put, now],
  );
  /** Takes back all that waits, into the message box, or drops `only` this one. `false`: nothing waited any more. */
  const takeBack = useCallback(
    async (only: string | null): Promise<boolean> => {
      if (!seat || taking !== null) return true;
      setTaking(only ?? true);
      try {
        const known = waits.flatMap((w) => (w.waits !== null && w.mine?.pictures.length ? [{ waits: w.waits, text: w.mine.text, pictures: w.mine.pictures.flatMap((p) => p.path ?? []) }] : []));
        const r = await hub.request(pc, { op: "talk", do: "take_back", chat: id, at: seat, only, sent: known });
        const taken = r.is === "taken" ? r.data : [];
        const old = waiting(now.current.sent, taken).filter((w) => w.waits !== null);
        setBack({ mark: screen?.mark, waits: taken });
        const dropped = only === null ? -1 : old.findIndex((w) => w.waits === only);
        const kept = old.filter((_, i) => i !== dropped);
        giveBack(`${pc} ${id}`, kept.flatMap((w) => w.mine?.pictures ?? []));
        const mine = old.map((w) => w.mine);
        const draft = [...kept.map((w) => w.text), now.current.draft].filter(Boolean).join("\n");
        put({ sent: now.current.sent.filter((s) => !mine.includes(s)), ...(kept.length ? { draft } : {}) });
        if (only === null ? !taken.length : dropped < 0) {
          toast("Claude has already read it");
          return false;
        }
      } catch (e) {
        toast(`It could not be taken back: ${e instanceof Error ? e.message : "no answer"}`, "err");
      } finally {
        setTaking(null);
      }
      return true;
    },
    [pc, id, seat, waits, taking, screen, put, now],
  );
  const press = useCallback(
    async (key: Key) => {
      if (!seat) return false;
      try {
        await hub.request(pc, { op: "talk", do: "press", at: seat, key });
        return true;
      } catch (e) {
        toast(`That did not work: ${e instanceof Error ? e.message : "no answer"}`, "err");
        return false;
      }
    },
    [pc, seat],
  );
  const from = (live ?? known)?.cwd ?? "/";
  const links = useMemo<Links>(
    () => ({
      // Only addresses of this app may be loaded.
      picture: () => null,
      open: (href, tab) => {
        const path = pathBehind(href);
        if (path) void openPath(pc, from, path, tab);
      },
      path: (code) => {
        const path = pathOf(code);
        return path === null ? null : (tab) => void openPath(pc, from, path, tab);
      },
      address: (to) => addressIn(pc, from, pathBehind(to)),
      box: copyBox,
    }),
    [pc, from],
  );
  const woken = useRef(0);
  const unwoken = live?.sleep?.trouble;
  /** With the first letter, so that Claude is mostly ready when the message is sent. */
  const keepDraft = (draft: string) => {
    put({ draft });
    if (!draft || !isAsleep(live) || unwoken || Date.now() - woken.current < 5000) return;
    woken.current = Date.now();
    wake(pc, id).catch(() => {});
  };
  // It could not wake, so what waited for that was not sent.
  useEffect(() => {
    const { sent, draft } = now.current;
    if (!unwoken || !sent.length) return;
    giveBack(`${pc} ${id}`, sent.flatMap((s) => s.pictures));
    put({ sent: [], draft: [...sent.map((s) => s.text), draft].filter(Boolean).join("\n") });
    toast("Not sent: Claude did not wake", "err");
  }, [unwoken]);
  const asks = !!screen?.ask.length && !!seat;
  const tasks = asks && screen?.stops ? taskView(screen.ask) : null;
  const closed = isClosed(live);
  const status = live ? screen?.status : null;
  const name = known ? chatName(known) : "Earlier chat";
  const inAgent = talk === id ? null : below(screen?.foot ?? []).agents.find((a) => a.here);
  return (
    <section className="tconv" aria-label={`Chat ${name}`} ref={whole}>
      {pull && (
        <div className={`tpull ${pull.way > 0 ? "next" : "before"} ${pull.far ? "far" : ""}`} aria-hidden>
          {beside && <StateMark state={markOf(beside)} />}
          <b>{beside ? chatName(beside) : pull.way > 0 ? "From the top again" : "To the last one"}</b>
          <small>{pull.far ? "Let go to open" : pull.way > 0 ? "Next chat" : "Chat before"}</small>
        </div>
      )}
      <ChatFind />
      <header className="thead">
        {phone && (
          <button className="btn ghost icon" aria-label="All chats" onClick={() => go("chats")}>
            <Icon name="back" />
          </button>
        )}
        <div className="two grow">
          <h1 className="ell">
            {name}
            {inAgent && <span className="mut"> › {inAgent.what || inAgent.name}</span>}
          </h1>
          <small className="ell mut">
            {phone && (link !== "offline" ? `${p.name} · ` : <span className="c-amber">Reconnecting… </span>)}
            {known ? shortPath(known.cwd) : "Not running"}
            {status?.branch && ` · ${status.branch}`}
            {!!status && status.added + status.removed > 0 && (
              <>
                {" · "}
                <span className="c-green">+{status.added}</span> <span className="c-red">−{status.removed}</span>
              </>
            )}
          </small>
        </div>
        {live && <StateMark state={markOf(live)} />}
        {phone && others && (
          <button className="btn ghost tnext" aria-label={`Next chat at work. ${at < 0 ? "This one is not running" : `This is ${at + 1} of ${steps.length}`}`} onClick={() => stepAtWork() || toast("No other chat is at work. Swipe to go through all of them")}>
            <span className="num">
              {at < 0 ? "–" : at + 1}/{steps.length}
            </span>
            <Icon name="chevr" />
          </button>
        )}
        <RunningButton side={p.side} count={p.running} />
        {live?.pane && phone && (
          <button className="btn ghost" data-key="W" title="The same chat in the terminal (Ctrl+; then W, or Ctrl+Shift+E)" aria-label="Open in the terminal" onClick={() => live.pane && showPane(live.pane)}>
            <Icon name="term" />
          </button>
        )}
        {live?.sleep?.keep && (
          <button className="btn ghost icon" title="This chat stays awake. Click to let it sleep again" aria-label="Stays awake. Let it sleep again" onClick={() => keepAwake(pc, live, false)}>
            <Icon name="pin" />
          </button>
        )}
        {live && !phone && (
          <button className="btn ghost icon" data-end-chat title={closed ? "Close this chat" : "End this chat"} aria-label={closed ? "Close this chat" : "End this chat"} disabled={!p.online} onClick={() => endChat(live)}>
            <Icon name="x" />
          </button>
        )}
      </header>
      <div className="tscroll" ref={box} onScroll={scrolled} tabIndex={-1} onKeyDown={reading}>
        <div className="tmsgs" role="log" aria-label="Messages">
          {older !== null && <p className="tnote">Loading older messages…</p>}
          {rows.map((r, i) => (
            <RowView key={r.id} row={r} links={links} busy={i >= lastWork && live?.state === "running"} newest={i === lastWork} />
          ))}
          {still.current.map((w, i) => (
            <div className={`tme waits ${taking === true || (taking !== null && taking === w.waits) ? "going" : ""}`} key={w.mine?.id ?? `w${i}`}>
              <Chevron />
              <span>
              {!!w.mine?.pictures.length && (
                <span className="tpics">
                  {w.mine.pictures.map((p) => (
                    <img key={p.id} src={p.url} alt="" />
                  ))}
                </span>
              )}
              {w.text}
              </span>
              <span className="twaiting">
                {w.mine?.offline && w.waits === null ? <small className="c-amber" role="status">No connection. Sends by itself</small> : <small className="mut">waits</small>}
                {seat && w.waits !== null && (
                  <button className="btn ghost icon" title="Cancel this message. ↑ in the empty message box takes back all that waits, to change it" aria-label={`Cancel the waiting message ${w.text.slice(0, 60)}`} disabled={taking !== null} onPointerDown={(e) => e.preventDefault()} onClick={() => void takeBack(w.waits)}>
                    <Icon name="x" />
                  </button>
                )}
              </span>
            </div>
          ))}
          {!rows.length && !waits.length && (kept.next ? <p className="tnote">No messages yet. Write the first one below.</p> : <p className="tnote" data-opening>Opening…</p>)}
          {!!screen?.work.length && <Working lines={screen.work} idle={live?.state === "idle"} />}
          {!!screen?.work.length && <Notices lines={screen.work} />}
        </div>
      </div>
      <div className="tfoot">
        {away && (
          <button
            className="btn tdown"
            onClick={() => {
              stuck.current = true;
              box.current?.scrollTo({ top: box.current.scrollHeight });
            }}
          >
            <Icon name="down" />
            Newest
          </button>
        )}
        {trouble && <p className="tnote c-amber">{p.online ? `Reading the chat failed, trying again: ${trouble}` : "This PC is offline."}</p>}
        {asks && screen && tasks && <TaskCard view={tasks} ask={screen.ask} press={press} stop={p.stopTask} />}
        {asks && screen && !tasks && (
          <Ask
            screen={screen}
            press={press}
            terminal={() => seat && showPane(seat.pane)}
            write={() => {
              press("escape");
              setTimeout(() => document.querySelector<HTMLElement>(".tbox textarea")?.focus(), 400);
            }}
          />
        )}
        {seat && screen && !asks && live?.state === "waiting" && <Waits terminal={() => showPane(seat.pane)} />}
        {live && <NapStrip pc={pc} chat={live} />}
        {seat || isAway(live) ? (
          <Composer key={talk} pc={pc} id={id} agent={talk === id ? null : (below(screen?.foot ?? []).agents.find((a) => a.here) ?? null)} cwd={known?.cwd ?? "/"} live={live} screen={screen} asks={!isAway(live) && (asks || (!!screen && live?.state === "waiting" && !screen.foot.length))} side={p.side} draft={kept.draft} keep={keepDraft} say={say} press={press} takeBack={seat && screen?.waits && waits.length ? () => takeBack(null) : null} />
        ) : (
          <div className="tended row wrap">
            <span className="grow">{live ? "This chat runs outside tmux, so it can only be read here." : "This chat is not running."}</span>
            {!live && known?.profile === "default" && (
              <button className="btn pri" onClick={() => void start(known.cwd, `claude --resume ${inShell(id)}`)}>
                Go on with it
              </button>
            )}
          </div>
        )}
        {phone && <PhoneUsage />}
      </div>
    </section>
  );
}

// ------------------------------------------------------------ messages

const RowView = memo(function RowView({ row, links, busy, newest }: { row: Row; links: Links; busy: boolean; newest: boolean }) {
  if (row.kind === "work") return <Work steps={row.steps} busy={busy} newest={newest} />;
  if (row.kind === "note") {
    const [first, ...rest] = row.text.split("\n");
    return rest.length ? (
      <details className="tmore" open={!first?.startsWith("Message from")}>
        <summary>{first}</summary>
        <pre>{rest.join("\n")}</pre>
      </details>
    ) : (
      <p className="tnote">{first}</p>
    );
  }
  if (row.kind === "summary")
    return (
      <details className="tmore">
        <summary>What Claude kept from before</summary>
        <Markdown text={row.text} links={links} />
      </details>
    );
  const mine = row.kind === "user";
  return (
    <div className={`tturn ${mine ? "mine" : ""}`}>
      {mine ? (
        <div className="tme">
          <Chevron />
          <span>
          {row.pictures > 0 ? withoutMarks(row.text) : row.text}
          {row.pictures > 0 && <small className="mut"> {row.pictures === 1 ? "1 picture" : `${row.pictures} pictures`}</small>}
          </span>
        </div>
      ) : (
        <>
          <span className="tbullet" aria-hidden />
          <WithLinks>
            <Markdown text={row.text} links={links} />
          </WithLinks>
        </>
      )}
      <div className="tacts">
        <time>{new Date(row.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}</time>
      </div>
    </div>
  );
});
const Chevron = () => (
  <span className="tprompt" aria-hidden>
    ❯
  </span>
);

/** A link that shows other words than its address says where it goes, so the address can be copied. */
function WithLinks({ children }: { children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  const [at, setAt] = useState<{ top: number; right: number; to: string } | null>(null);
  const over = (e: React.SyntheticEvent) => {
    if (!(e.target instanceof Element) || e.target.closest(".tlink")) return;
    const a = e.target.closest("a");
    const box = ref.current?.getBoundingClientRect();
    const to = a?.getAttribute("href")?.replace(/^mailto:/i, "");
    const line = a && [...a.getClientRects()].at(-1);
    if (!to || !box || !line || a.textContent?.trim() === to) return setAt(null);
    // Right behind the link, or over its end when the line is full.
    setAt({ top: line.top - box.top - 2, right: Math.max(0, box.right - line.right - 82), to });
  };
  return (
    <div className="tai" ref={ref} onPointerOver={over} onFocus={over} onPointerLeave={() => setAt(null)}>
      {children}
      {at && (
        <button className="tlink" style={{ top: at.top, right: at.right }} title={at.to} onClick={() => void copied(at.to)}>
          Copy link
        </button>
      )}
    </div>
  );
}

/** Of a long group only the end is open at first. */
const LAST_STEPS = 4;
function Work({ steps, busy, newest }: { steps: Step[]; busy: boolean; newest: boolean }) {
  // The newest group is open, like in a terminal, until the user says otherwise.
  const [chosen, setOpen] = useState<boolean | null>(null);
  const open = chosen ?? false;
  const failed = steps.filter((s) => s.result?.error).length;
  const now = busy ? steps.filter((s) => !s.result) : [];
  const done = newest && chosen === null ? steps.filter((s) => s.result && s.name).slice(-LAST_STEPS) : [];
  const all = now.length + done.length >= steps.filter((s) => s.name).length && now.length + done.length > 0;
  return (
    <div className="tsteps">
      {!all && (
        <button className="tgroup" aria-expanded={open} onClick={() => setOpen(!open)}>
          <Icon name="chevr" />
          <span className="ell">{workText(steps)}</span>
          {failed > 0 && <span className="c-amber">{failed} failed</span>}
        </button>
      )}
      {open ? steps.filter((s) => !now.includes(s)).map((s) => <StepView key={s.id} step={s} />) : done.map((s) => <Done key={s.id} step={s} />)}
      {now.map((s) => (
        <Running key={s.id} step={s} />
      ))}
    </div>
  );
}
/** A finished step: what it was and its command, as in a terminal. The output waits behind a button. */
function Done({ step }: { step: Step }) {
  const [all, setAll] = useState(false);
  const [verb, what] = stepText(step);
  const command = commandOf(step);
  const failed = !!step.result?.error;
  const said = (step.result?.text ?? "").trim();
  const lines = said ? said.split("\n").length : 0;
  return (
    <div className="tnow">
      <button aria-expanded={all} onClick={() => setAll(!all)}>
        <span className={`tbullet ${failed ? "bad" : "good"}`} role="img" aria-label={failed ? "failed" : "done"} />
        <span className="ell">
          {!command && <b>{verb} </b>}
          {command && what === command ? "Ran a command" : what}
        </span>
        <small className="tmoreof">
          {all ? "Less" : lines > 0 ? `${lines} ${lines === 1 ? "line" : "lines"}` : "Details"}
          <Icon name="chevr" />
        </small>
      </button>
      {all ? (
        <StepBody step={step} />
      ) : (
        (command || failed) && (
          <CopyBox text={command || said}>
            <pre className="tout">
              {command && <span className="cmd ell">$ {command.replace(/\s*\n\s*/g, " ")}</span>}
              {failed && <span className="c-red">{said.split("\n").slice(-ERROR_LINES).join("\n")}</span>}
            </pre>
          </CopyBox>
        )
      )}
    </div>
  );
}
/** Why it failed is worth a look without a click. */
const ERROR_LINES = 3;
const commandOf = (s: Step) => (s.name === "Bash" && typeof s.input.command === "string" ? s.input.command : "");
/** The step Claude works on, open without a click. */
function Running({ step }: { step: Step }) {
  const [, tick] = useState(0);
  const [all, setAll] = useState(false);
  useEffect(() => {
    const timer = setInterval(() => tick((n) => n + 1), 1000);
    return () => clearInterval(timer);
  }, []);
  const [verb, what] = stepText(step);
  const command = commandOf(step);
  const told = !command || what !== command;
  return (
    <div className="tnow">
      <div>
        <span className="tbullet live" aria-hidden />
        <span className="grow">
          {!command && <b>{verb} </b>}
          {told ? what : "Runs a command"}
        </span>
        <small className="mut">{duration(Math.max(0, Date.now() - step.at))}</small>
      </div>
      {command && (
        <CopyBox text={command}>
          <pre className={all ? "" : "short"} onClick={() => !getSelection()?.toString() && setAll(!all)} title={all ? "Click for less" : "Click for the whole command"}>
            $ {command}
          </pre>
        </CopyBox>
      )}
    </div>
  );
}
function StepView({ step }: { step: Step }) {
  const [open, setOpen] = useState(false);
  const [verb, what] = stepText(step);
  return (
    <div className="tstep">
      <button aria-expanded={open} onClick={() => setOpen(!open)}>
        <span className={`tbullet ${step.result?.error ? "bad" : step.result ? "good" : "live"}`} role="img" aria-label={step.result?.error ? "failed" : step.result ? "done" : "running"} />
        <b>{verb}</b>
        <span className="ell mono grow">{what}</span>
      </button>
      {open && <StepBody step={step} />}
    </div>
  );
}
function StepBody({ step }: { step: Step }) {
  const { input, result, name } = step;
  const text = (v: unknown) => (typeof v === "string" ? v : "");
  const edits = name === "MultiEdit" && Array.isArray(input.edits) ? (input.edits as Record<string, unknown>[]) : name === "Edit" ? [input] : [];
  let asked: ReactNode = null;
  if (edits.length) {
    asked = edits.map((e, i) => (
      <pre className="tdiff" key={i}>
        {diffOf(text(e.old_string), text(e.new_string)).map((l, n) => (
          <span key={n} className={l.sign === "+" ? "add" : l.sign === "-" ? "del" : ""}>
            {l.sign} {l.text || " "}
          </span>
        ))}
      </pre>
    ));
  } else if (name === "Write") asked = copyBox(text(input.content), <pre>{text(input.content)}</pre>);
  else if (name === "Bash") asked = copyBox(text(input.command), <pre>$ {text(input.command)}</pre>);
  else if (name && name !== "Read") asked = copyBox(JSON.stringify(input, null, 2), <pre>{JSON.stringify(input, null, 2)}</pre>);
  const said = result && (!edits.length || result.error) ? result.text : "";
  return (
    <div className="tbody">
      {asked}
      {said && copyBox(said, <pre className={result?.error ? "c-red" : ""}>{said}</pre>)}
    </div>
  );
}

// ------------------------------------------------------------ writing

const SAYS = { download: "Downloading speech, only once…", start: "Starting…", on: "Listening" };
const COMMANDS = new Map<string, Command[]>();
function Composer(p: { pc: string; id: string; agent: { name: string; what: string } | null; cwd: string; live: Live | null; screen: Screen | null; asks: boolean; side: SideState; draft: string; keep(draft: string): void; say(text: string, pictures?: Picture[]): void; press(key: Key): void; /** `null`: nothing waits. */ takeBack: (() => Promise<boolean>) | null }) {
  const { pc, id, cwd, live, asks, press } = p;
  const phone = useApp((s) => s.phone);
  const [text, setText] = useState(p.draft);
  const area = useRef<HTMLTextAreaElement>(null);
  const [at, setAt] = useState(0);
  const [shut, setShut] = useState(false);
  /** Where the cursor is, for a command in the middle of the text. */
  const [caret, setCaret] = useState(p.draft.length);
  const placed = useRef(p.draft.length);
  const move = (to: number) => {
    placed.current = to;
    setCaret(to);
  };
  const [own, setOwn] = useState<Command[]>(COMMANDS.get(`${pc} ${cwd}`) ?? []);
  const given = useRef(p.draft);
  const key = `${pc} ${id}`;
  const pictures = usePictures(key);
  const pick = useRef<HTMLInputElement>(null);
  const coming = pictures.some((x) => !x.path);
  const opened = useRef(true);
  /** Enter was pressed while a picture was still on its way. */
  const [soon, setSoon] = useState(false);
  const [over, setOver] = useState(false);
  /** Going through earlier messages with the up arrow. `null`: not doing that. */
  const past = useRef<{ all: string[]; at: number } | null>(null);
  /** Choosing another chat. */
  const [picking, setPicking] = useState(false);
  const recall = async (by: 1 | -1) => {
    if (!past.current) {
      if (by < 0) return;
      const r = await hub.request(pc, { op: "talk", do: "typed", chat: id, cwd }).catch(() => null);
      const all = r?.is === "typed" ? r.data.map(withoutMarks).filter(Boolean) : [];
      // Something may have been typed since.
      if (past.current || given.current) return;
      if (!all.length) return toast(r ? "Nothing was written in this folder yet" : "The earlier messages did not come");
      past.current = { all, at: -1 };
    }
    const p = past.current;
    const at = Math.min(p.at + by, p.all.length - 1);
    change(p.all[at] ?? "");
    past.current = at < 0 ? null : { all: p.all, at };
    setShut(true);
    requestAnimationFrame(() => area.current?.setSelectionRange(area.current.value.length, area.current.value.length));
  };
  /** As in Claude Code: first what waits, to change it, then what was written before. */
  const up = async () => {
    if (!past.current && p.takeBack && (await p.takeBack())) return;
    await recall(1);
  };
  const add = useRef((_: string) => {});
  add.current = (words: string) => {
    const from = area.current?.selectionStart ?? text.length;
    const gap = from && !/\s$/.test(text.slice(0, from)) ? " " : "";
    change(text.slice(0, from) + gap + words + text.slice(area.current?.selectionEnd ?? from));
    area.current?.focus();
    const at = from + gap.length + words.length;
    requestAnimationFrame(() => area.current?.setSelectionRange(at, at));
  };
  useEffect(() => {
    const said = (e: Event) => add.current((e as CustomEvent<string>).detail);
    addEventListener("deskroost-mention", said);
    return () => removeEventListener("deskroost-mention", said);
  }, []);
  // A message that could not be sent comes back.
  useEffect(() => {
    if (p.draft !== given.current) {
      mic.current?.drop();
      setText(p.draft);
      move(p.draft.length);
    }
    given.current = p.draft;
  }, [p.draft]);
  const [voice, setVoice] = useState<Voice>("off");
  const mic = useRef<Listening | null>(null);
  /** What was written before the first word and where the cursor was, for Esc. */
  const unspoken = useRef({ text: "", from: 0, to: 0 });
  const unspeak = () => {
    const { text, from, to } = unspoken.current;
    change(text);
    requestAnimationFrame(() => area.current?.setSelectionRange(from, to));
  };
  useEffect(() => () => mic.current?.drop(), []);
  const change = (next: string) => {
    // Else the next word would bring the old text back.
    mic.current?.drop();
    write.current(next);
  };
  const write = useRef((_: string) => {});
  write.current = (next: string) => {
    given.current = next;
    past.current = null;
    setText(next);
    move(next.length);
    setShut(false);
    setAt(0);
    p.keep(next);
  };
  /** At once, so that the cursor is never seen at the end first. */
  const put = (next: { text: string; at: number }) => {
    flushSync(() => change(next.text));
    area.current?.focus();
    area.current?.setSelectionRange(next.at, next.at);
    move(next.at);
  };
  const speak = () => {
    const el = area.current;
    el?.focus();
    if (mic.current) return mic.current.stop();
    const from = el?.selectionStart ?? text.length;
    const to = el?.selectionEnd ?? from;
    const [before, after] = [text.slice(0, from), text.slice(to)];
    unspoken.current = { text, from, to };
    mic.current = listen(hintsFor([cwd.split("/").at(-1), live && chatName(live), p.screen?.status?.branch]), {
      state: setVoice,
      words: (all) => {
        const next = between(before, all, after);
        // At once: words come faster than the draft is kept, and an older draft looks like a message that came back.
        flushSync(() => write.current(next.text));
        requestAnimationFrame(() => area.current?.setSelectionRange(next.at, next.at));
      },
      end: (why) => {
        mic.current = null;
        setVoice("off");
        if (why) toast(why, "err");
      },
    });
  };
  const [wide, setWide] = useState(0);
  useEffect(() => {
    const el = area.current;
    if (!el) return;
    // The same text takes more lines in a narrower box.
    const size = new ResizeObserver(() => setWide(el.clientWidth));
    size.observe(el);
    return () => size.disconnect();
  }, []);
  useLayoutEffect(() => {
    const el = area.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
    // A scrollbar only for what does not fit. Rounding alone would bring one too.
    el.style.overflowY = el.scrollHeight > el.clientHeight + 2 ? "auto" : "hidden";
  }, [text, phone, wide]);
  useEffect(() => {
    // The question has the keys, and gives them back when it is gone.
    const on = document.activeElement;
    if (!phone && !asks && (on === document.body || (opened.current && !on?.closest(".tside")))) area.current?.focus();
    opened.current = false;
  }, [phone, asks]);
  const command = commandAt(text, caret);
  const typed = command?.typed;
  const wanted = typed !== undefined;
  /** Claude runs its own commands only at the start of a message. Skills also work inside it. */
  const first = command?.from === 0;
  /** Nothing else is written, so it can run at once. */
  const alone = first && !text.slice(caret).trim();
  useEffect(() => {
    const place = `${pc} ${cwd}`;
    if (!wanted || COMMANDS.has(place)) return;
    hub.request(pc, { op: "talk", do: "commands", chat: id, cwd }).then(
      (r) => {
        if (r.is !== "commands") return;
        COMMANDS.set(place, r.data);
        setOwn(r.data);
      },
      () => {},
    );
  }, [wanted, pc, cwd, id]);
  const found = useMemo(() => {
    if (typed === undefined) return [];
    const names = new Set(own.map((c) => c.name));
    return matching([...(first ? BUILT_IN.filter((c) => !names.has(c.name)) : []), ...own], typed).slice(0, 60);
  }, [typed, own, first]);
  const menu = !shut && found.length > 0;
  const send = (what = text) => {
    if (asks || (!what.trim() && !pictures.length)) return;
    if (coming) return setSoon(true);
    setSoon(false);
    change("");
    p.say(what.trim(), takePictures(key));
  };
  useEffect(() => {
    if (soon && !coming) {
      if (pictures.length) send();
      else setSoon(false);
    }
  });
  /** Tab only completes, so that something can be added. */
  const take = (c: Command | undefined, run: boolean) => {
    if (!c) return;
    if (!run || !alone) return put(withCommand(text, caret, c.name));
    send(`/${c.name}`);
    area.current?.focus();
  };
  const busy = live?.state === "running";
  // Send becomes Stop in the same place, and both keys are easily hit.
  const stopping = useTwice(busy);
  const stop = (by: By) => stopping.press(by, () => press("escape"));
  const changing = useTwice(!asks, true);
  const nextMode = (by: By) => changing.press(by, () => press("shift_tab"));
  const keys = (e: React.KeyboardEvent) => {
    if (e.nativeEvent.isComposing || e.ctrlKey || e.altKey || e.metaKey) return;
    const does = (f: () => void) => {
      e.preventDefault();
      f();
    };
    // Takes back what was said, and does not stop Claude.
    if (e.key === "Escape" && mic.current) return does(unspeak);
    if (menu && (e.key === "ArrowDown" || e.key === "ArrowUp")) return does(() => setAt((at + (e.key === "ArrowDown" ? 1 : -1) + found.length) % found.length));
    if (menu && e.key === "Tab" && !e.shiftKey) return does(() => take(found[at], false));
    // What only resembles the name is taken when it was chosen, or another command would run.
    // A name inside a message that is already complete lets Enter send.
    if (menu && e.key === "Enter" && !e.shiftKey && (alone || at > 0 || found[at]?.name !== typed) && (at > 0 || found[at]?.name.toLowerCase().startsWith((typed ?? "").toLowerCase()))) return does(() => take(found[at], true));
    if (menu && e.key === "Escape") return does(() => setShut(true));
    // Still as it was brought back, or nothing written: the arrows go through earlier messages.
    if (!e.shiftKey && ((e.key === "ArrowUp" && (!text || past.current)) || (e.key === "ArrowDown" && past.current))) return does(() => void (e.key === "ArrowUp" ? up() : recall(-1)));
    // The way Claude Code goes to its other chats.
    if (e.key === "ArrowLeft" && !text && !e.shiftKey) return does(() => setPicking(true));
    // The way Claude Code goes to its background work.
    if (e.key === "ArrowDown" && !text && !e.shiftKey) {
      if (p.side.shows)
        return does(() => {
          p.side.show(true);
          requestAnimationFrame(() => requestAnimationFrame(intoSide));
        });
    }
    // The messages scroll without leaving the box.
    const messages = document.querySelector(".tscroll");
    const page = e.key === "PageUp" ? -1 : e.key === "PageDown" ? 1 : 0;
    const line = e.shiftKey && !text ? (e.key === "ArrowUp" ? -1 : e.key === "ArrowDown" ? 1 : 0) : 0;
    if (messages && (page || line)) return does(() => messages.scrollBy({ top: page * messages.clientHeight * 0.85 + line * 80, behavior: e.repeat ? "instant" : "smooth" }));
    // A key that is held down is pressed once.
    if (e.key === "Tab" && e.shiftKey) return does(() => e.repeat || nextMode("key"));
    if (e.key === "Escape") return does(() => e.repeat || (busy ? stop("key") : document.querySelector<HTMLElement>(".tscroll")?.focus()));
    if (e.key === "Enter" && !e.shiftKey && !phone) return does(() => send());
  };
  const stops = busy && !text.trim() && !pictures.length;
  return (
    <div
      className={`tbox ${over ? "over" : ""}`}
      onDragOver={(e) => {
        if (!e.dataTransfer.types.includes("Files")) return;
        e.preventDefault();
        setOver(true);
      }}
      onDragLeave={() => setOver(false)}
      onDrop={(e) => {
        setOver(false);
        if (!e.dataTransfer.files.length) return;
        e.preventDefault();
        addPictures(pc, key, [...e.dataTransfer.files]);
        area.current?.focus();
      }}
    >
      {menu && <Menu found={found} at={at} take={(c) => take(c, true)} />}
      {pictures.length > 0 && (
        <div className="tpics" aria-label="Pictures in this message">
          {pictures.map((x, i) => (
            <span key={x.id} className={x.path ? "" : "coming"}>
              <img src={x.url} alt={`Picture ${i + 1}`} />
              <button aria-label={`Remove picture ${i + 1}`} title="Remove" onClick={() => (dropPicture(key, x.id), area.current?.focus())}>
                <Icon name="x" />
              </button>
            </span>
          ))}
          {soon && <small className="mut">Sends when the picture has arrived…</small>}
        </div>
      )}
      <div className="twrite">
        <textarea
          data-does="write"
        ref={area}
        onPaste={(e) => {
          const files = picturesIn(e.clipboardData);
          if (!files.length) return;
          e.preventDefault();
          addPictures(pc, key, files);
        }}
        rows={1}
        value={text}
        aria-label="Message to Claude"
        placeholder={p.agent ? `Message ${p.agent.name}: ${p.agent.what}` : asks ? "Answer above first" : isAsleep(live) ? "Message Claude to wake it" : phone ? "Message Claude" : "Message Claude. / for commands, Shift+Enter for a new line"}
        onChange={(e) => (change(e.target.value), move(e.target.selectionStart))}
        onSelect={(e) => {
          const to = e.currentTarget.selectionStart;
          if (to === placed.current) return;
          move(to);
          // Only typing brings the commands up, or the arrows could not go past one.
          setShut(true);
        }}
        onKeyDown={keys}
        enterKeyHint="enter"
        aria-expanded={menu}
        aria-haspopup="listbox"
      />
      {/* What the arrow keys do on a keyboard. A tap must not take the focus from the box, or the keyboard closes. */}
      {phone && !asks && (!text || past.current) && (
        <div className="tarrows" role="group" aria-label="Chats and earlier messages" onPointerDown={(e) => e.preventDefault()}>
          <button className="btn" aria-label="Previous message" onClick={() => void up()}>
            ↑
          </button>
          {text ? (
            <button className="btn" aria-label="Later message" onClick={() => void recall(-1)}>
              ↓
            </button>
          ) : (
            <button className="btn" aria-label="Go to another chat" onClick={() => setPicking(true)}>
              ←
            </button>
          )}
        </div>
      )}
      </div>
      {picking && <ChatPicker here={id} cwd={cwd} onClose={() => setPicking(false)} />}
      <div className="ttools">
        <button className="btn ghost" title="Add a picture. You can also paste or drop one" aria-label="Add a picture" onClick={() => pick.current?.click()}>
          <Icon name="image" />
        </button>
        <input
          ref={pick}
          type="file"
          accept={ACCEPT}
          multiple
          hidden
          onChange={(e) => {
            addPictures(pc, key, [...(e.target.files ?? [])]);
            e.target.value = "";
            area.current?.focus();
          }}
        />
        <button className="btn ghost" title="Commands and skills" aria-label="Commands and skills" onClick={() => put(withSlash(text, area.current?.selectionStart ?? text.length))}>
          <b className="mono">/</b>
        </button>
        <ModeButton screen={p.screen} next={(sure) => (sure ? press("shift_tab") : nextMode("tap"))} asks={changing.asks} disabled={asks} />
        <ModelButton name={modelName(live?.model ?? null)} effort={p.screen?.status?.effort ?? null} say={p.say} disabled={asks} />
        <span className="grow" />
        <Context status={p.screen?.status} />
        {!phone && canSpeak() && (
          <button data-does="speak" className="btn ghost tmic" data-voice={voice} aria-pressed={voice !== "off"} aria-label={voice === "off" ? "Speak" : "Stop listening"} title={voice === "off" ? "Speak (Alt+V). The sound stays on this computer" : "Stop listening (Alt+V). Esc takes the words back"} onClick={speak}>
            <Icon name="mic" />
            {voice !== "off" && <span role="status">{SAYS[voice]}</span>}
          </button>
        )}
        <span className="ttwice">
          <button data-does={stops ? "stop" : undefined} className={`btn icon ${stops ? "tstop" : "pri"} ${stops && stopping.asks ? "asks" : ""}`} aria-label={stops ? (p.agent ? "Stop this agent" : "Stop Claude") : "Send"} title={stops ? (p.agent ? "Stop this agent: click twice, or Esc twice" : "Stop: click twice, or Esc twice") : "Send (Enter)"} disabled={!stops && ((!text.trim() && !pictures.length) || asks)} onClick={(e) => (!stops ? send() : e.isTrusted ? stop("tap") : press("escape"))}>
            <Icon name={stops ? "stop" : "send"} />
          </button>
          <Again by={stopping.asks} name="Esc" does={p.agent ? "to stop this agent" : "to stop Claude"} />
        </span>
      </div>
    </div>
  );
}
function Menu({ found, at, take }: { found: Command[]; at: number; take(c: Command): void }) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    ref.current?.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest" });
  }, [at, found]);
  return (
    <div className="tmenu" role="listbox" aria-label="Commands and skills" ref={ref}>
      {found.map((c, i) => (
        <button key={c.name} role="option" aria-selected={i === at} tabIndex={-1} onPointerDown={(e) => e.preventDefault()} onClick={() => take(c)}>
          <b className="mono ell">/{c.name}</b>
          <span className="ell mut">{c.about}</span>
        </button>
      ))}
    </div>
  );
}
