// Which cards for `news.ts` are shown, and where a tap on one goes.

import { type News, newsOf } from "./news";
import type { Chat, PcId } from "./proto";
import { currentPane, getState, go, onChange, openChat, selectPc, setState, type State } from "./state";

/** The user has it in front of them. */
const inView = (n: News, s: State) =>
  s.pc === n.pc && s.file === null && (s.screen === "chats" ? !!n.chat.id && s.chat === n.chat.id : s.screen === "terminal" && !!n.chat.pane && currentPane(s) === n.chat.pane);

let news: News[] = [];
const seen = new Map<PcId, Chat[]>();
const listeners = new Set<() => void>();
function show(next: News[]) {
  if (next.length === news.length && next.every((n, i) => n === news[i])) return;
  news = next;
  for (const l of listeners) l();
}
export const allNews = () => news;
export function onNews(l: () => void) {
  listeners.add(l);
  return () => void listeners.delete(l);
}
export const dropNews = (id: string) => show(news.filter((n) => n.id !== id));

onChange(() => {
  const s = getState();
  let next = news;
  for (const { id } of s.pcs) {
    const now = s.data[id]?.chats;
    const before = seen.get(id);
    if (!now || now === before) continue;
    seen.set(id, now);
    if (before) next = newsOf(next, id, before, now);
  }
  show(next.filter((n) => !inView(n, s)));
});

/** To its text, not to its terminal. */
export function openNews({ pc, chat }: News) {
  if (getState().file !== null) setState({ file: null, around: [] });
  selectPc(pc);
  if (chat.id) openChat(chat.id);
  else go("chats");
}
