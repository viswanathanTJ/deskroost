// What is open around each chat (left part, files, terminals) goes on after the page was closed.

import type { Dock } from "./docks";
import type { Docs } from "./docs";
import { getState, isPhone, type Left, onChange, setState, type State } from "./state";

const KEPT = "deskroost-around";
/** The chats used last. */
const MOST = 40;
interface Around {
  at: number;
  docs?: Docs;
  dock?: Dock;
  left?: Left;
}
type All = Record<string, Around>;

function read(): All {
  try {
    const all = JSON.parse(localStorage.getItem(KEPT) ?? "{}") as All;
    return all && typeof all === "object" ? all : {};
  } catch {
    return {};
  }
}
/** Nothing is open beside a chat that has neither. */
export function merged(before: All, s: Pick<State, "docs" | "docks" | "lefts">, seen: ReadonlySet<string>, now: number): All {
  const all = { ...before };
  for (const key of seen) {
    const docs = s.docs[key];
    const dock = s.docks[key];
    const left = s.lefts[key];
    const next: Around = { at: now, ...(docs?.paths.length && { docs }), ...(dock && { dock }), ...(left !== undefined && { left }) };
    if (Object.keys(next).length > 1) all[key] = next;
    else delete all[key];
  }
  return Object.fromEntries(Object.entries(all).sort(([, a], [, b]) => b.at - a.at).slice(0, MOST));
}

const docs: State["docs"] = {};
const docks: State["docks"] = {};
const lefts: State["lefts"] = {};
for (const [key, a] of Object.entries(read())) {
  // On a phone a file covers the chat, and nobody asked for it now.
  if (Array.isArray(a?.docs?.paths)) docs[key] = { ...a.docs, hidden: a.docs.hidden || isPhone() };
  if (typeof a?.dock?.open === "boolean") docks[key] = a.dock;
  if (a?.left !== undefined) lefts[key] = a.left;
}
setState({ docs, docks, lefts });

/** Chats whose entries changed here. Others may belong to another browser tab. */
const changed = new Set<string>();
let was: Pick<State, "docs" | "docks" | "lefts"> = getState();
let timer = 0;
function save() {
  clearTimeout(timer);
  timer = 0;
  if (!changed.size) return;
  try {
    localStorage.setItem(KEPT, JSON.stringify(merged(read(), getState(), changed, Date.now())));
  } catch {
    // Private mode. It lasts until the page closes.
  }
  changed.clear();
}
addEventListener("pagehide", save);

let here = "";
onChange(() => {
  const s = getState();
  if (s.docs !== was.docs || s.docks !== was.docks || s.lefts !== was.lefts) {
    for (const of of ["docs", "docks", "lefts"] as const)
      if (s[of] !== was[of]) for (const key of new Set([...Object.keys(s[of]), ...Object.keys(was[of])])) if (s[of][key] !== was[of][key]) changed.add(key);
    was = s;
    timer ||= window.setTimeout(save, 300);
  }
  const now = s.screen === "chats" && s.pc && s.chat ? `${s.pc} ${s.chat}` : "";
  if (now === here) return;
  here = now;
  const left = s.lefts[now];
  // Whoever goes through the list of all chats keeps it.
  if (left !== undefined && left !== s.left && s.left !== "chats") setState({ left });
});
