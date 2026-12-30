// The tabs above a terminal and above a chat. They are the same ones with the same numbers, and the switch between the
// two views stays at the same place.

import { useEffect, useRef, useState, type ReactNode } from "react";
import { docsNow } from "./docs";
import { dockNow } from "./docks";
import { arrangeTabs, closeThisSplit, closeThisTab, dropTab, moveTab, newChat, newTab, openOverlay, openTab, showDoc, split, swapView, tabsBeside, toggleDock, toggleLeft, zoom } from "./keys";
import type { Chat, ChatState, TmuxWindow } from "./proto";
import { chatRow, isNormal, NORMAL, stepPane, tabsArranged, terminalRow, useApp, useCurrentPc, usePcData } from "./state";
import { useTabDrag } from "./screens/carry";
import { closeTab } from "./screens/ending";
import { FoldedTabs, keepAwake, letSleep, wakeUp } from "./naps";
import { busy, isAway } from "./sleep";
import { sessionLabel } from "./tab-order";
import { bytes, markOf, chatName, Dialog, DialogHead, Icon, MARK_TEXT, StateMark } from "./ui";

const URGENT: ChatState[] = ["waiting", "running", "idle", "unknown"];
/** The chat that matters most in a tab. */
export function chatOf(w: TmuxWindow, chats: Chat[] | null): Chat | null {
  const here = chats?.filter((c) => w.panes.some((p) => p.id === c.pane)) ?? [];
  return here.sort((a, b) => URGENT.indexOf(a.state) - URGENT.indexOf(b.state))[0] ?? null;
}
/** tmux names a window after its program, so most would be called "claude". */
export const tabName = (w: TmuxWindow, chat: Chat | null) => (chat ? chatName(chat) : w.name || "shell");

/** `w` is the tab in view. `hasChat`: the other view can show it too. */
export function Tabs({ view, w, hasChat, children }: { view: "terminal" | "chat"; w: TmuxWindow | null; hasChat: boolean; children?: ReactNode }) {
  const pc = useCurrentPc();
  const phone = useApp((s) => s.phone);
  const { tmux, chats } = usePcData();
  // Folding or not changes the row.
  useApp((s) => s.look.foldAsleep);
  const [menu, setMenu] = useState<{ window: string; at: HTMLElement } | null>(null);
  const strip = useRef<HTMLDivElement>(null);
  const inChat = view === "chat";
  const arranged = useApp(tabsArranged) && inChat;
  // Numbered as they stand here, so the first one is always 1.
  const { row: tabs, folded } = inChat ? chatRow() : terminalRow();
  const place = tabs.findIndex((t) => t.id === w?.id);
  useEffect(() => {
    strip.current?.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [w?.id, place]);
  const drag = useTabDrag(strip, dropTab, (at) => at.dataset.tab && setMenu({ window: at.dataset.tab, at }));
  const sessions = tmux?.sessions ?? [];
  // Arranged by use, the sessions are mixed.
  const groups = arranged ? [{ id: "", name: "", windows: tabs }] : sessions.map((s) => ({ ...s, windows: s.windows.filter((t) => tabs.includes(t)).sort((a, b) => tabs.indexOf(a) - tabs.indexOf(b)) })).filter((s) => s.windows.length);
  const ready = !!pc?.online && !!tmux;
  return (
    <div className="tabrow">
      <div className="ptabs" role="tablist" aria-label="Tabs" ref={strip}>
        {groups.map((group) => (
          <div className={`tgroup ${group.id === NORMAL ? "normal" : ""}`} role="presentation" key={group.id}>
            {groups.length > 1 && (
              <small className="tglabel" title={group.id === NORMAL ? "Normal terminals, without tmux" : `tmux session ${group.name}`}>
                {group.id === NORMAL ? "Without tmux" : sessionLabel(group.name)}
              </small>
            )}
            {group.windows.map((t) => {
              const session = sessions.find((s) => s.windows.includes(t));
              const i = tabs.indexOf(t);
              const chat = chatOf(t, chats);
              const name = tabName(t, chat);
              return (
                <button
                  key={t.id}
                  data-tab={t.id}
                  {...drag}
                  className={`ptab ${chat ? markOf(chat) : ""}`}
                  role="tab"
                  data-key={i < 9 ? i + 1 : undefined}
                  aria-selected={t.id === w?.id}
                  title={`${name}${chat ? ` · ${MARK_TEXT[markOf(chat)]}` : ""}${i < 9 ? ` · Ctrl+${i + 1}` : ""}${!session || session.id === NORMAL ? "" : ` · tmux session ${session.name}`}${!arranged && group.windows.length > 1 ? " · Drag to move" : ""}`}
                  aria-keyshortcuts="Delete"
                  onClick={() => openTab(t.id)}
                  onKeyDown={(e) => e.key === "Delete" && void closeTab(t.id)}
                  // Else Linux pastes the selected text into the terminal, and the page starts to scroll.
                  onMouseDown={(e) => e.button === 1 && e.preventDefault()}
                  onMouseUp={(e) => e.button === 1 && e.preventDefault()}
                  onAuxClick={(e) => {
                    if (e.button !== 1) return;
                    e.preventDefault();
                    void closeTab(t.id);
                  }}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    setMenu({ window: t.id, at: e.currentTarget });
                  }}
                >
                  <span className="ix">{i + 1}</span>
                  {chat && <StateMark state={markOf(chat)} />}
                  <span>{name}</span>
                  <span
                    className="tx"
                    aria-hidden="true"
                    title={`Close this tab${t.id === w?.id && !inChat ? " (Ctrl+Shift+Q)" : ""}`}
                    onClick={(e) => {
                      e.stopPropagation();
                      void closeTab(t.id);
                    }}
                  >
                    <Icon name="x" />
                  </span>
                </button>
              );
            })}
          </div>
        ))}
      </div>
      <FoldedTabs tabs={folded} from={tabs.length} chatOf={(t) => chatOf(t, chats)} open={openTab} />
      <div className="plus">
        {inChat ? (
          <button className="btn" data-does="new" aria-label="New chat" title="New chat (Alt+N)" disabled={!ready} onClick={newChat}>
            <Icon name="plus" />
          </button>
        ) : (
          <button className="btn" data-does="new" aria-label="New tab" title="New tab of the same kind, in the same folder (Ctrl+Shift+T)" disabled={!ready} onClick={() => void newTab()}>
            <Icon name="plus" />
          </button>
        )}
        <button className="btn" id="newterm" data-does="choose" aria-label="Choose what to open" aria-haspopup="dialog" title="Choose what to open, and where (Ctrl+; then N)" disabled={!ready} onClick={() => openOverlay("newterm")}>
          <Icon name="chevd" />
        </button>
      </div>
      {inChat && (
        <button className="btn tarr" aria-label="Last prompt first" aria-pressed={arranged} title={arranged ? "The chat you wrote to last comes first, in tmux too. Click to leave the tabs where they are" : "Arrange the tabs, in tmux too: the chat you wrote to last comes first"} onClick={arrangeTabs}>
          <Icon name="byuse" />
        </button>
      )}
      <div className="tools">
        {hasChat && phone && (
          <button className="btn swap" onClick={swapView}>
            {inChat ? "Terminal" : "Chat"}
          </button>
        )}
        {inChat && !phone && <Layout />}
        {hasChat && !phone && (
          <div className="seg" role="group" aria-label="Show this tab as" title="Ctrl+; then W, or Ctrl+Shift+E">
            <button data-does={inChat ? undefined : "swap"} aria-pressed={inChat} onClick={() => inChat || swapView()}>
              Chat
            </button>
            <button data-does={inChat ? "swap" : undefined} aria-pressed={!inChat} onClick={() => inChat && swapView()}>
              Terminal
            </button>
          </div>
        )}
        {phone && !inChat && (
          <button className="btn" aria-label="Tab and split actions" disabled={!w} onClick={(e) => w && setMenu({ window: w.id, at: e.currentTarget })}>
            <Icon name="more" />
          </button>
        )}
        {children}
      </div>
      {menu && <TabMenu {...menu} current={!inChat && menu.window === w?.id ? w : null} onClose={() => setMenu(null)} />}
    </div>
  );
}

/** Shows and hides what is around a chat. */
function Layout() {
  const side = useApp((s) => s.look.side);
  const left = useApp((s) => s.left);
  const dock = useApp(() => dockNow().open);
  const doc = useApp(() => docsNow().paths.length > 0 && !docsNow().hidden);
  const one = (does: string, icon: string, name: string, key: string, on: boolean, run: () => void) => (
    <button className="btn" data-does={does} aria-label={name} aria-pressed={on} title={`${name} (Ctrl+; then ${key})`} onClick={run}>
      <Icon name={icon} />
    </button>
  );
  const bar = one("left", side === "right" ? "atright" : "atleft", "Side bar", "B", left !== null, toggleLeft);
  const file = one("doc", side === "right" ? "file" : "atright", "File beside the chat", "V", doc, showDoc);
  return (
    <div className="tlayout" role="group" aria-label="Parts of the chat">
      {side === "left" && bar}
      {one("dock", "below", "Terminal below", "H", dock, toggleDock)}
      {file}
      {side === "right" && bar}
    </div>
  );
}

/** `current` is the tab in view, when the menu belongs to it. */
function TabMenu(p: { window: string; at: HTMLElement; current: TmuxWindow | null; onClose(): void }) {
  const phone = useApp((s) => s.phone);
  const zoomed = useApp((s) => s.zoomed);
  const pc = useApp((s) => s.pc);
  const { tmux, chats } = usePcData();
  const mine = tmux?.sessions.flatMap((s) => s.windows).find((w) => w.id === p.window);
  const chat = mine ? chatOf(mine, chats) : null;
  const why = chat && busy(chat);
  const splits = p.current?.panes.length ?? 0;
  const [before, next] = tabsBeside(p.window);
  const item = (icon: string, text: string, run: () => void, keys?: string, note?: string, off = false) => (
    <button
      className="li"
      disabled={off}
      onClick={() => {
        p.onClose();
        run();
      }}
    >
      <Icon name={icon} />
      <span className="grow">{text}</span>
      {note && <small>{note}</small>}
      {keys && !phone && <kbd>{keys}</kbd>}
    </button>
  );
  return (
    <Dialog kind="pop" label="Tab and splits" anchor={p.at} onClose={p.onClose}>
      <DialogHead title="Tab and splits" onClose={p.onClose} />
      <div className="list" data-menu>
        {p.current && (
          <>
            {item("plus", "New tab of the same kind", () => void newTab(), "Ctrl+Shift+T")}
            {!isNormal(p.current.id) && item("splitr", "Split side by side", () => void split(false), "Ctrl+Shift+Enter")}
            {!isNormal(p.current.id) && item("splitd", "Split below", () => void split(true), "Ctrl+Shift+\\")}
            {splits > 1 && (
              <>
                {!phone && item("zoom", zoomed ? "Show all splits" : "Zoom this split", zoom, "Ctrl+Shift+Z")}
                {item("chevr", "Next split", () => stepPane(1), "Ctrl+O")}
                {item("x", "Close this split", closeThisSplit, "Ctrl+Shift+W")}
              </>
            )}
            <div className="msep" role="separator" />
          </>
        )}
        {pc && chat?.sleep && (
          <>
            {isAway(chat) ? item("sun", "Wake", () => wakeUp(pc, chat)) : item("moon", "Sleep now", () => void letSleep(pc, [chat]), undefined, why ?? bytes(chat.rss_bytes), !!why)}
            {item("pin", chat.sleep.keep ? "May sleep again" : "Keep awake", () => keepAwake(pc, chat, !chat.sleep?.keep))}
            <div className="msep" role="separator" />
          </>
        )}
        {before && item("chevl", "Move to the left", () => moveTab(p.window, before, false), "Ctrl+; then <")}
        {next && item("chevr", "Move to the right", () => moveTab(p.window, next, true), "Ctrl+; then >")}
        {(before || next) && <div className="msep" role="separator" />}
        {p.current ? item("x", "Close this tab", closeThisTab, "Ctrl+Shift+Q") : item("x", "Close this tab", () => void closeTab(p.window))}
      </div>
    </Dialog>
  );
}
