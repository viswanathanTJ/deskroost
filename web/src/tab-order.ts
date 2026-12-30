// Tabs put elsewhere in their session, and the tabs that the chat view shows.

import { seated } from "./chat-order";
import type { Chat, TmuxTree, TmuxWindow, WindowId } from "./proto";

export const tabsWithChat = (all: TmuxWindow[], chats: Chat[] | null | undefined) =>
  all.filter((w) => chats?.some((c) => w.panes.some((p) => p.id === c.pane)));

/** In the order of `chats`. A tab with several stands where its first one does. */
export function tabsAsChats(tabs: TmuxWindow[], chats: Chat[]): TmuxWindow[] {
  const at = (w: TmuxWindow) => {
    const n = chats.findIndex((c) => w.panes.some((p) => p.id === c.pane));
    return n < 0 ? chats.length : n;
  };
  return [...tabs].sort((a, b) => at(a) - at(b));
}

/** All tabs of a session, those with a chat in the order of `chats`. The others stay where they are. */
export const tabsArrangedBy = (all: TmuxWindow[], chats: Chat[]) => seated(all, tabsAsChats(tabsWithChat(all, chats), chats));
/** One after another they turn `now` into `then`, which has the same tabs: each puts `window` right before `beside`. */
export function movesTo(now: WindowId[], then: WindowId[]): { window: WindowId; beside: WindowId }[] {
  const row = [...now];
  return then.flatMap((window, i) => {
    const beside = row[i];
    if (beside === undefined || beside === window) return [];
    row.splice(row.indexOf(window), 1);
    row.splice(i, 0, window);
    return [{ window, beside }];
  });
}

/** `null` when the two are not in one session: a tab stays in its own. */
export function withMoved(tree: TmuxTree, window: WindowId, beside: WindowId, after: boolean): TmuxTree | null {
  const home = tree.sessions.find((s) => s.windows.some((w) => w.id === window));
  const mine = home?.windows.find((w) => w.id === window);
  if (!home || !mine || window === beside || !home.windows.some((w) => w.id === beside)) return null;
  const windows = home.windows.filter((w) => w !== mine).flatMap((w) => (w.id !== beside ? [w] : after ? [w, mine] : [mine, w]));
  return { ...tree, sessions: tree.sessions.map((s) => (s === home ? { ...s, windows } : s)) };
}

/** Over a group of tabs. A session that has only a number would look like one more tab. */
export const sessionLabel = (name: string) => (/^\d+$/.test(name) ? `Session ${name}` : name);
