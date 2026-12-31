// App shortcuts. Every other key belongs to the terminal that has focus.

import { tabsWithChat, withMoved } from "./tab-order";
import { listAll } from "./files-api";
import { type Does, doesOf, keysOf, type Place } from "./command-keys";
import { addDocked, dockedNow, dockNow, setDock, shownIn, stepDocked } from "./docks";
import { later, tellClaude, toBox } from "./focus";
import { closeDoc, docsNow, flipDoc, growDoc, stepDoc, toggleDoc } from "./docs";
import { arrowFrom, arrowInHints } from "./nav";
import {
  chatHere,
  currentPane,
  currentWindow,
  getState,
  go,
  hub,
  nextWaiting,
  onChange,
  openChat,
  selectPane,
  selectWindow,
  currentText,
  resetText,
  isNormal,
  setLook,
  setText,
  setState,
  showChat,
  type Left,
  chatTabs,
  setLeft,
  tabsArranged,
  terminalTabs,
  showPane,
  stepChat,
  stepPane,
  stepPc,
  stepWindow,
  tmuxSessions,
  windowsOf,
} from "./state";
import { inOrder, visited } from "./recent";
import { askToEnd, closeSplit, closeTab } from "./screens/ending";
import { closeHints, hintBegun, hintKey, hintsOpen, openHints, toggleHints } from "./hints";
import { chordName, chordOf, isModifier, unfit } from "./chords";
import { type Act, actOf, beside, type Way } from "./prefix";
import { chatName, toast } from "./ui";

export type Overlay = "palette" | "goto" | "cheat" | "newchat" | "newterm" | "tabs" | "keys" | "install" | "vitals" | null;
let show: (o: Overlay | ((now: Overlay) => Overlay)) => void = () => {};
export const onOverlay = (f: typeof show) => {
  show = f;
};
export const openOverlay = (o: Overlay) => show(o);

function report(e: unknown) {
  toast(e instanceof Error ? `That did not work: ${e.message}` : "That did not work", "err");
}

export type Kind = "normal" | "tmux" | "session" | "claude";
/** `null`: where the current terminal is. An empty text: the home folder. */
export type Where = string | null;

/** A new tmux window. Without any session a new one is made. */
async function tmuxWindow(pc: string, where: Where): Promise<string> {
  const s = getState();
  const w = currentWindow();
  const sessions = tmuxSessions(s.data[pc]?.tmux);
  const mine = sessions.find((x) => x.windows.some((y) => y.id === w?.id));
  const session = mine ?? sessions[0];
  const beside = mine ? currentPane() : session?.windows[0]?.panes[0]?.id;
  if (!session || !beside) return hub.request(pc, { op: "new_session", beside: where === null ? currentPane() : null, folder: where || null });
  const here = mine ? null : (w?.panes[0]?.cwd ?? null);
  return hub.request(pc, { op: "new_window", session: session.id, beside, folder: where === null ? here : where || (await home(pc)) });
}
const home = async (pc: string) => (await listAll(pc, null, () => {}, () => true))?.path ?? null;
/** `true` when it was opened. */
export async function openTerminal(kind: Kind, where: Where = null): Promise<boolean> {
  const { pc } = getState();
  if (!pc) return false;
  try {
    if (kind === "claude") {
      toast("Starting Claude in a new tab…");
      // Who is in the terminals stays there.
      const asChat = getState().screen !== "terminal";
      const from = where === null ? (currentWindow()?.panes.find((p) => p.id === currentPane())?.cwd ?? null) : where || null;
      const pane = await runInTab(from, "claude", revealSoon);
      if (pane && asChat) chatSoon(pc, pane);
      return !!pane;
    }
    const at = { beside: where === null ? currentPane() : null, folder: where || null };
    revealSoon(await (kind === "tmux" ? tmuxWindow(pc, where) : hub.request(pc, { op: kind === "normal" ? "new_shell" : "new_session", ...at })));
    return true;
  } catch (e) {
    report(e);
    return false;
  }
}
/** Until Claude has a chat its terminal is shown, which may ask whether to trust the folder. */
function chatSoon(pc: string, pane: string) {
  let done = false;
  const until = Date.now() + 60_000;
  const look = () => {
    if (done || Date.now() > until) return;
    if (!getState().data[pc]?.chats?.some((c) => c.pane === pane && c.id)) return;
    done = true;
    // Later, not inside the change that is going on. Only while this tab is in view.
    setTimeout(() => {
      const s = getState();
      const id = chatHere()?.id;
      if (s.pc === pc && s.screen === "terminal" && currentPane() === pane && id) openChat(id);
    });
  };
  onChange(look);
  look();
}
/** Of the same kind as the current tab, in `folder` or where that one is. `true` when it was made. */
export const newTab = (folder: string | null = null) => openTerminal(isNormal(currentWindow()?.id) ? "normal" : "tmux", folder);
export async function split(below: boolean) {
  const s = getState();
  const pane = currentPane();
  if (!s.pc || !pane) return;
  if (isNormal(pane)) return toast("Only tmux tabs can be split. Open one with the arrow next to +.");
  try {
    revealSoon(await hub.request(s.pc, { op: "split_pane", pane, below }));
  } catch (e) {
    report(e);
  }
}
/**
 * Types a command into a new tab. The shell first has to come up, or it would show the line twice.
 * The new pane, once the command is typed.
 */
export async function runInTab(folder: string | null, command: string, made: (pane: string) => void = () => {}): Promise<string | null> {
  const { pc } = getState();
  if (!pc) return null;
  try {
    const pane = await tmuxWindow(pc, folder);
    made(pane);
    await new Promise<void>((done) => {
      let timer = 0;
      const soon = (ms: number) => {
        clearTimeout(timer);
        timer = window.setTimeout(() => {
          link.type(new TextEncoder().encode(`${command}\r`));
          window.setTimeout(() => {
            link.close();
            done();
          }, 300);
        }, ms);
      };
      // The shell has written its prompt when it falls silent.
      const link = hub.openPane(pc, pane, { snapshot: () => soon(1500), output: () => soon(400), live: () => {}, closed: () => done() });
    });
    return pane;
  } catch (e) {
    report(e);
    return null;
  }
}
/** The new pane is shown as soon as the tree that has it arrives. */
function revealSoon(pane: string, tries = 40) {
  const s = getState();
  if (windowsOf(s.data[s.pc ?? ""]?.tmux).some((w) => w.panes.some((p) => p.id === pane))) {
    selectPane(pane);
    go("terminal");
  } else if (tries) {
    setTimeout(() => revealSoon(pane, tries - 1), 50);
  }
}
export function zoom() {
  if ((currentWindow()?.panes.length ?? 0) > 1) setState({ zoomed: !getState().zoomed });
  else toast("There is only one split in this tab");
}
/** Only what is on the screen can be closed. */
const terminalShown = () => {
  if (getState().screen === "terminal") return true;
  toast("Open the terminal first to close a tab or split");
  return false;
};
export function closeThisTab() {
  const w = currentWindow();
  if (w && terminalShown()) void closeTab(w.id);
}
/** The only split of a tab takes the tab along. */
export function closeThisSplit() {
  const pane = currentPane();
  if (pane && terminalShown()) void closeSplit(pane);
}
export function waitingOrSay() {
  if (!nextWaiting()) toast("No chat on this PC is waiting for you", "ok");
}
export function toggleRail() {
  const { look, narrow, screen } = getState();
  const icons = look.rail === "icons" || (look.rail === "auto" && (narrow || screen === "resources" || screen === "chats"));
  setLook({ rail: icons ? "labels" : "icons" });
}
/** 0 goes back to the normal size. */
export function textBy(px: number) {
  if (px) setText({ term: currentText().term + px });
  else resetText();
  toast(`Terminal text: ${currentText().term} px`);
}
export function goTab(n: number) {
  const s = getState();
  const w = terminalTabs()[n - 1];
  if (!w) return toast(`There is no tab ${n}`);
  selectWindow(w.id);
  go("terminal");
  // The tab in view may have lost the keyboard. On a phone this would open its keyboard.
  if (!s.phone) (document.querySelector<HTMLElement>(".tbox textarea") ?? document.querySelector<HTMLElement>(".pane.foc .xterm-helper-textarea") ?? document.querySelector<HTMLElement>(".pane .xterm-helper-textarea"))?.focus();
}

const onChats = () => getState().screen === "chats";
export function goChat(n: number) {
  const w = chatTabs()[n - 1];
  if (w) openTab(w.id);
  else toast(`There is no chat ${n}`);
}
/** In tmux too. `false` when the two are not in one session. */
export function moveTab(window: string, beside: string, after: boolean): boolean {
  const { pc, data } = getState();
  const now = pc && data[pc];
  const before = now && now.tmux;
  const tmux = before && withMoved(before, window, beside, after);
  if (!tmux) return false;
  // At once on the page. tmux says the same a moment later.
  setState({ data: { ...data, [pc]: { ...now, tmux } } });
  hub.request(pc, { op: "move_window", window, beside, after }).catch((e: unknown) => {
    const s = getState();
    const d = s.data[pc];
    if (d?.tmux === tmux) setState({ data: { ...s.data, [pc]: { ...d, tmux: before } } });
    report(e);
  });
  return true;
}
const ARRANGED = "The chats stand by your last prompt. Turn that off beside + above a chat to move them";
export function arrangeTabs() {
  const on = !tabsArranged();
  setLook({ chatOrder: on ? "used" : "tabs" });
  toast(on ? "The chat you wrote to last comes first now, in tmux too" : "The tabs stay where they are now", "ok");
}
/** Its place comes from the last prompt, on the Terminal screen too. */
function hasItsPlace(window: string) {
  const { pc, data } = getState();
  const { tmux, chats } = data[pc ?? ""] ?? {};
  return tabsArranged() && tabsWithChat(windowsOf(tmux), chats).some((w) => w.id === window);
}
/** For a tab that was dragged. */
export function dropTab(window: string, beside: string, after: boolean) {
  if (hasItsPlace(window)) toast(ARRANGED);
  else moveTab(window, beside, after);
}
/** The tabs beside `window` that this view shows. */
export function tabsBeside(window: string): [string | undefined, string | undefined] {
  const s = getState();
  if (hasItsPlace(window)) return [undefined, undefined];
  const { tmux, chats } = s.data[s.pc ?? ""] ?? {};
  const home = tmux?.sessions.find((x) => x.windows.some((w) => w.id === window))?.windows ?? [];
  const all = onChats() ? tabsWithChat(home, chats) : home;
  const at = all.findIndex((w) => w.id === window);
  return at < 0 ? [undefined, undefined] : [all[at - 1]?.id, all[at + 1]?.id];
}
function moveThisTab(by: 1 | -1) {
  const s = getState();
  const pane = onChats() ? s.data[s.pc ?? ""]?.chats?.find((c) => c.id && c.id === s.chat)?.pane : currentPane();
  const w = tabsNow().find((x) => x.panes.some((p) => p.id === pane));
  if (!w) return toast("No tab is open here");
  if (hasItsPlace(w.id)) return toast(ARRANGED);
  const to = tabsBeside(w.id)[by > 0 ? 1 : 0];
  if (to) moveTab(w.id, to, by > 0);
  else toast(`This is the ${by > 0 ? "last" : "first"} tab here`);
}
/** Starts Claude in a new tab and opens its chat when it is known, or its terminal on the Terminal screen. */
export const inShell = (s: string) => `'${s.replace(/'/g, `'\\''`)}'`;
export async function startChat(folder: string | null, command = "claude", says = "Starting Claude in a new tab…") {
  toast(says);
  const { pc, screen } = getState();
  // Who is in the terminals stays there.
  if (screen === "terminal") return void (await runInTab(folder, command, revealSoon));
  const pane = await runInTab(folder, command);
  if (!pane || !pc) return;
  const until = Date.now() + 25_000;
  let done = false;
  // A new folder: Claude asks whether to trust it, before it has a chat.
  window.setTimeout(() => {
    if (done || getState().pc !== pc || !onChats()) return;
    done = true;
    showPane(pane);
  }, 5000);
  onChange(() => {
    if (done || Date.now() > until) return;
    const made = getState().data[pc]?.chats?.find((c) => c.pane === pane)?.id;
    if (!made) return;
    done = true;
    // Later, not inside the change that is going on.
    if (getState().pc === pc && onChats()) setTimeout(() => openChat(made));
  });
}
/** The same tab in the other view. */
export function swapView() {
  const s = getState();
  if (onChats()) {
    const pane = s.data[s.pc ?? ""]?.chats?.find((c) => c.id && c.id === s.chat)?.pane;
    return smoothly(() => (pane ? showPane(pane) : go("terminal")));
  }
  const id = s.screen === "terminal" ? chatHere()?.id : null;
  if (id) smoothly(() => openChat(id));
  else if (s.screen === "terminal") toast("No Claude chat runs in this tab");
  else go("chats");
}
/** Longer than this the old view does not stay. */
const READY_WITHIN = 400;
/** The old view stays until the new one has its text, then one fades into the other. Nothing flashes in between. */
function smoothly(change: () => void) {
  if (!document.startViewTransition || matchMedia("(prefers-reduced-motion: reduce)").matches) return change();
  document.startViewTransition(async () => {
    change();
    const until = Date.now() + READY_WITHIN;
    // Not by frames: the browser draws none until this is done.
    do await new Promise((r) => setTimeout(r, 16));
    while (Date.now() < until && document.querySelector("#main .stale, #main [data-opening]"));
  });
}
/** Asks for the folder. */
export const newChat = () => show("newchat");

interface Shortcut {
  keys: string;
  what: string;
  test(e: KeyboardEvent): boolean;
  run(e: KeyboardEvent): void;
}
const plain = (e: KeyboardEvent, mods: string, code: string) =>
  e.code === code &&
  e.ctrlKey === mods.includes("C") &&
  e.shiftKey === mods.includes("S") &&
  e.altKey === mods.includes("A") &&
  !e.metaKey;
const arrow = (e: KeyboardEvent, mods: string) =>
  plain(e, mods, "ArrowLeft") || plain(e, mods, "ArrowRight");
/** The user can choose others. Terminals cannot be sent Ctrl+; so nothing is lost, and key remappers leave it alone. */
const escapes = (e: KeyboardEvent) => !e.metaKey && getState().look.labels.includes(chordOf(e));
const way = (e: KeyboardEvent) => (e.code === "ArrowLeft" || e.code === "BracketLeft" ? -1 : 1);
/** The terminal's own hidden input does not count as a text field. */
const inField = (e: KeyboardEvent) =>
  e.target instanceof Element &&
  e.target.matches("input,select,textarea") &&
  !e.target.matches(".xterm-helper-textarea");

export const SHORTCUTS: Shortcut[] = [
  {
    keys: "Ctrl+;",
    what: "Then one key for everything, listed below. Twice: back to typing",
    test: escapes,
    run: (e) => !e.repeat && prefix(),
  },
  {
    keys: "Ctrl+0",
    what: "Search tabs, terminals and chats together. Then Enter: back to the tab before",
    test: (e) => plain(e, "C", "Digit0"),
    run: (e) => !e.repeat && show((o) => (o === "tabs" ? null : "tabs")),
  },
  { keys: "Arrows", what: "To the nearest button, row or field on that side. Enter presses it", test: () => false, run: () => {} },
  {
    keys: "Ctrl+F",
    what: "Find text in the terminal. On other screens the browser finds it",
    test: (e) => plain(e, "C", "KeyF") && getState().screen === "terminal",
    run: () => dispatchEvent(new Event("deskroost-find")),
  },
  {
    keys: "Ctrl+1 … 9",
    what: "Tab by number. On the chats screen: chat by number",
    test: (e) => /^Digit[1-9]$/.test(e.code) && plain(e, "C", e.code),
    run: (e) => (onChats() ? goChat : goTab)(Number(e.code.slice(5))),
  },
  {
    keys: "Ctrl+[ / Ctrl+]",
    // Toshy turns Alt+[ into Alt+← in browsers, which would leave the page.
    what: "Previous, next tab. On the chats screen: chat",
    test: (e) => plain(e, "C", "BracketLeft") || plain(e, "C", "BracketRight") || arrow(e, "A"),
    run: (e) => (onChats() ? stepChat : stepWindow)(way(e)),
  },
  {
    keys: "Shift+← / Shift+→",
    what: "Previous, next tab",
    test: (e) => arrow(e, "S") && !inField(e),
    run: (e) => (onChats() ? stepChat : stepWindow)(way(e)),
  },
  {
    keys: "Ctrl+Shift+← / Ctrl+Shift+→",
    what: "Previous, next PC",
    test: (e) => arrow(e, "CS") && !inField(e),
    run: (e) => stepPc(way(e)),
  },
  { keys: "Alt+J", what: "Next chat that waits for you", test: (e) => plain(e, "A", "KeyJ"), run: waitingOrSay },
  { keys: "Ctrl+Shift+E", what: "Between a chat and its terminal", test: (e) => plain(e, "CS", "KeyE"), run: (e) => !e.repeat && swapView() },
  { keys: "Alt+N", what: "New chat, on the chats screen", test: (e) => plain(e, "A", "KeyN") && onChats(), run: (e) => !e.repeat && newChat() },
  { keys: "Alt+V", what: "Speak into the message box, and stop listening", test: (e) => plain(e, "A", "KeyV") && onChats() && !isBelow(e), run: (e) => !e.repeat && RUN.speak(0, "left") },
  { keys: "Ctrl+Shift+T", what: "New tab of the same kind, in the same folder", test: (e) => plain(e, "CS", "KeyT"), run: () => void newTab() },
  { keys: "Ctrl+Shift+Enter", what: "Split side by side", test: (e) => plain(e, "CS", "Enter"), run: () => void split(false) },
  { keys: "Ctrl+Shift+\\", what: "Split below", test: (e) => plain(e, "CS", "Backslash"), run: () => void split(true) },
  { keys: "Ctrl+Shift+Z", what: "Zoom one split", test: (e) => plain(e, "CS", "KeyZ"), run: zoom },
  // kitty's own keys. A held key must not close one after the other.
  { keys: "Ctrl+Shift+W", what: "Close this split", test: (e) => plain(e, "CS", "KeyW"), run: (e) => !e.repeat && closeThisSplit() },
  { keys: "Ctrl+Shift+Q", what: "Close this tab", test: (e) => plain(e, "CS", "KeyQ"), run: (e) => !e.repeat && closeThisTab() },
  { keys: "Ctrl+O", what: "Next split", test: (e) => plain(e, "C", "KeyO"), run: () => stepPane(1) },
  { keys: "Ctrl+Q", what: "Previous split", test: (e) => plain(e, "C", "KeyQ"), run: () => stepPane(-1) },
  {
    keys: "Ctrl+Shift+= / -",
    what: "Larger, smaller terminal text",
    test: (e) => plain(e, "CS", "Equal") || plain(e, "CS", "Minus"),
    run: (e) => textBy(e.code === "Equal" ? 1 : -1),
  },
  { keys: "Ctrl+Shift+0", what: "Normal terminal text size", test: (e) => plain(e, "CS", "Digit0"), run: () => textBy(0) },
  { keys: "Ctrl+Shift+P", what: "Commands", test: (e) => plain(e, "CS", "KeyP"), run: () => show((o) => (o === "palette" ? null : "palette")) },
  { keys: "Ctrl+Shift+G", what: "Go to a screen or PC", test: (e) => plain(e, "CS", "KeyG"), run: () => show((o) => (o === "goto" ? null : "goto")) },
  { keys: "Ctrl+Shift+B", what: "Collapse the sidebar", test: (e) => plain(e, "CS", "KeyB"), run: toggleRail },
  { keys: "Ctrl+Shift+/", what: "All shortcuts", test: (e) => plain(e, "CS", "Slash"), run: () => show((o) => (o === "cheat" ? null : "cheat")) },
];
const OVERLAYS = new Set(["Ctrl+;", "Ctrl+0", "Ctrl+Shift+P", "Ctrl+Shift+G", "Ctrl+Shift+/"]);

// ------------------------------------------------------------ tabs in the order of use

const USED = new Map<string, string[]>();
const tabsNow = (s = getState()) => windowsOf(s.data[s.pc ?? ""]?.tmux);
/** The tab that is on the screen, as terminal or as chat. */
export function tabInView(): string | null {
  const s = getState();
  if (s.screen === "terminal") return currentWindow()?.id ?? null;
  const pane = onChats() && s.data[s.pc ?? ""]?.chats?.find((c) => c.id && c.id === s.chat)?.pane;
  return (pane && tabsNow(s).find((w) => w.panes.some((p) => p.id === pane))?.id) || null;
}
export const usedTabs = () => USED.get(getState().pc ?? "") ?? [];
onChange(() => {
  const s = getState();
  // The chosen tab has just closed. tmux names another one, but nobody has looked at that yet.
  const chosen = s.window[s.pc ?? ""];
  if (s.screen === "terminal" && chosen && !tabsNow(s).some((w) => w.id === chosen)) return;
  const id = tabInView();
  if (id) USED.set(getState().pc ?? "", visited(usedTabs(), id));
});
/** As it was seen on this screen, or with `other` the other way. A tab without a chat is always a terminal. */
export function openTab(id: string, other = false) {
  const s = getState();
  const w = tabsNow(s).find((x) => x.id === id);
  if (!w) return toast("This tab has closed");
  // It lies over everything.
  if (s.file !== null) setState({ file: null, around: [] });
  const chats = s.data[s.pc ?? ""]?.chats ?? [];
  const pane = s.pane[`${s.pc} ${id}`];
  const mine = chats.filter((c) => c.id && w.panes.some((p) => p.id === c.pane));
  const chat = mine.find((c) => c.pane === pane) ?? mine[0];
  if (chat && onChats() !== other) {
    // A chat that opens takes the keyboard only when nothing else has it.
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
    if (onChats() && chat.id === s.chat) document.querySelector<HTMLElement>(".tbox textarea")?.focus();
    return showChat(chat);
  }
  const show = pane && w.panes.some((p) => p.id === pane) ? pane : (w.panes.find((p) => p.active) ?? w.panes[0])?.id;
  if (show) showPane(show);
}
function lastTab() {
  const here = tabInView();
  const to = inOrder(tabsNow().filter((w) => usedTabs().includes(w.id) && w.id !== here), usedTabs(), here)[0];
  if (to) openTab(to.id);
  else toast("No other tab was open before");
}

// ------------------------------------------------------------ the prefix: one key for everything

let waits = false;
/** The key that ended the prefix. */
let held: string | null = null;
/** Where the keyboard was. */
let from: HTMLElement | null = null;
export function placeNow(): Place {
  const s = getState();
  if (onChats()) return "chat";
  return s.screen === "terminal" ? "terminal" : "other";
}
function prefix() {
  // Behind a dialog nothing may happen, so there the keys are those of what it shows.
  if (hintsOpen() || document.querySelector("dialog[open]")) return toggleHints();
  const at = document.activeElement;
  from = at instanceof HTMLElement && at !== document.body ? at : null;
  // At once, so that the browser's own keys such as Ctrl+L work from here on.
  from?.blur();
  waits = true;
  show("keys");
  openHints(keysOf(placeNow()));
  addEventListener("blur", away);
  addEventListener("pointerdown", pointed, true);
}
const pointed = (e: PointerEvent) => !(e.target instanceof Element && e.target.closest("#keylist")) && leavePrefix();
/** To another window. Back here the keyboard is where it was. */
function away() {
  leavePrefix();
  focusBack();
}
function leavePrefix() {
  waits = false;
  closeHints();
  removeEventListener("blur", away);
  removeEventListener("pointerdown", pointed, true);
  show((o) => (o === "keys" ? null : o));
}
const focusBack = () => from?.isConnected && from.focus({ preventScroll: true });
/** True when the key belongs to the prefix. */
function prefixKey(e: KeyboardEvent): boolean {
  if (!waits) {
    // Still held down from the command: it must not be typed.
    if (e.repeat && held === e.code) return true;
    held = null;
    return false;
  }
  if (isModifier(e.key)) return false;
  if (escapes(e)) {
    // Still held down.
    if (e.repeat) return true;
    leavePrefix();
    focusBack();
    return true;
  }
  // The browser's or the app's own, such as Ctrl+L or Ctrl+Shift+P.
  if (e.ctrlKey || e.altKey || e.metaKey) {
    leavePrefix();
    // This key is already on its way to the page, so what gets the keyboard back does not see it.
    focusBack();
    return false;
  }
  held = e.code;
  // The first letter of a label decides: the second may be one that also is a command.
  const does = hintBegun() ? null : doesOf(e, placeNow());
  if (does?.does === "labels") listKeys();
  else if (does) runKey(does.does, does.n, does.way);
  else if (e.key !== "Escape" && hintsOpen() && (hintKey(e) || hintBegun())) {
    // It was pressed, and what it opened has the keyboard now.
    if (!hintsOpen()) leavePrefix();
  } else {
    leavePrefix();
    focusBack();
    if (e.key !== "Escape") toast(`${e.key.length === 1 ? `“${e.key}”` : e.key} does nothing here`);
  }
  return true;
}
/** Instead of the labels, which would cover it. */
function listKeys() {
  closeHints();
  dispatchEvent(new Event("deskroost-keylist"));
}
const press = (selector: string, otherwise: string) => {
  const el = document.querySelector<HTMLButtonElement>(selector);
  if (el && !el.disabled) el.click();
  else toast(otherwise);
};
let lastLeft: Left = "files";
onChange(() => {
  const { left } = getState();
  if (left) lastLeft = left;
});
/** A phone shows one part of the chat at a time. */
const showPart = (part: string) => dispatchEvent(new CustomEvent("deskroost-part", { detail: part }));
const DOCK = ".tdock .xterm-helper-textarea";
const inDock = () => !!from?.closest(".tdock");
function shutDock() {
  setDock({ open: false });
  toBox();
}
function intoDock() {
  if (getState().phone) return showPart(document.querySelector(".tcover .tdock") ? "chat" : "terminal");
  if (!dockedNow().length) return void addDocked().then((made) => made && later(DOCK));
  setDock({ open: true });
  later(DOCK);
}
/** Shows it and goes into it. */
function toLeft(left: Left) {
  if (getState().phone && (left === "files" || left === "changes")) return showPart(left);
  setLeft(left);
  later(".tside [aria-current=true][data-row]", ".tside [data-row]:not(:disabled)");
}
export function toggleLeft() {
  if (getState().phone) toast("On a phone the parts are in the row at the top");
  else setLeft(getState().left ? null : lastLeft);
}
export function otherSide() {
  setLook({ side: getState().look.side === "right" ? "left" : "right" });
  if (!getState().left && !getState().phone) setLeft(lastLeft);
}
export const toggleDock = () => (dockNow().open ? shutDock() : intoDock());
export function showDoc() {
  if (docsNow().paths.length) return toggleDoc();
  toLeft("files");
  toast("Choose a file to open it beside the chat");
}
/** From one part of the chat to the one beside it. */
function toPart(way: Way) {
  const inside = (selector: string) => !!from?.closest(selector);
  if (way === "down" && inDock()) return;
  if (way === "down" && dockNow().open) later(DOCK);
  else if (way === "up" && inDock()) toBox();
  else if (way === "up") document.querySelector<HTMLElement>(inside(".tbox") ? ".tscroll" : '.ptab[aria-selected="true"]')?.focus();
  else if (way === "down") toBox();
  else {
    const right = getState().look.side === "right";
    const { paths, hidden } = docsNow();
    const order = (right ? ["chat", "doc", "side"] : ["side", "chat", "doc"]).filter((p) => p !== "doc" || !right || (paths.length && !hidden));
    const to = order[order.indexOf(inside(".tdoc") ? "doc" : inside(".tside,.tlist") ? "side" : "chat") + (way === "left" ? -1 : 1)];
    if (to === "chat") toBox();
    else if (to === "side") {
      if (!getState().left) setLeft(lastLeft);
      later(".tside [data-row], .tlist input");
    } else if (to === "doc" && !paths.length) toast("No file is open beside this chat");
    else if (to === "doc") {
      if (hidden) toggleDoc();
      later(".tdoc .fvtext", ".tdoc .dtab [aria-current=true]");
    }
  }
}
const RUN: Record<Does, (n: number, way: Way) => void> = {
  tabs: () => show("tabs"),
  number: (n) => (onChats() ? goChat : goTab)(n),
  next: () => (onChats() ? stepChat : stepWindow)(1),
  previous: () => (onChats() ? stepChat : stepWindow)(-1),
  last: lastTab,
  move_left: () => moveThisTab(-1),
  move_right: () => moveThisTab(1),
  waiting: waitingOrSay,
  new: () => (onChats() || getState().screen === "terminal" ? newChat() : void newTab()),
  choose: () => show("newterm"),
  close: () => {
    const s = getState();
    if (!onChats()) return closeThisTab();
    const c = s.data[s.pc ?? ""]?.chats?.find((x) => x.id && x.id === s.chat);
    if (c) askToEnd({ kind: "chat", pid: c.pid, name: chatName(c) });
    else toast("This chat is not running");
  },
  swap: swapView,
  running: () => dispatchEvent(new Event("deskroost-running")),
  left: toggleLeft,
  other_side: otherSide,
  files: () => toLeft("files"),
  find_file: () => {
    if (getState().phone) showPart("files");
    else setLeft("files");
    later(".wfind input");
  },
  changes: () => toLeft("changes"),
  doc: showDoc,
  next_doc: () => stepDoc(1),
  previous_doc: () => stepDoc(-1),
  mention: () => {
    const { paths, at } = docsNow();
    const s = getState();
    const cwd = s.data[s.pc ?? ""]?.chats?.find((c) => c.id && c.id === s.chat)?.cwd ?? "";
    if (paths[at] === undefined) toast("No file is open beside this chat");
    else tellClaude(paths[at], cwd);
  },
  flip: flipDoc,
  // Among the tabs, from where the arrows go on.
  leave: () => {
    (document.activeElement as HTMLElement | null)?.blur();
    document.querySelector<HTMLElement>('.ptab[aria-selected="true"]')?.focus();
  },
  grow: () => (inDock() ? setDock({ large: !dockNow().large }) : growDoc()),
  close_doc: () => {
    if (!inDock()) {
      closeDoc();
      if (!docsNow().paths.length) toBox();
      return;
    }
    const now = shownIn(dockedNow(), dockNow());
    // The others are splits of the chat's own tab. They go on, only the panel closes.
    if (now?.own) void closeTab(now.window);
    else shutDock();
  },
  dock: () => (dockNow().open && inDock() ? shutDock() : intoDock()),
  dock_new: () => void addDocked().then((made) => made && (getState().phone ? showPart("terminal") : later(DOCK))),
  dock_next: () => {
    stepDocked(1);
    later(DOCK);
  },
  chats: () => {
    if (getState().phone) return go("chats");
    setLeft("chats");
    requestAnimationFrame(() => document.querySelector<HTMLElement>(".tlist input")?.focus());
  },
  write: toBox,
  side: (_, way) => (placeNow() === "terminal" ? toSplit(way) : onChats() ? toPart(way) : arrowFrom(from, way)),
  next_split: () => stepPane(1),
  zoom,
  close_split: closeThisSplit,
  split: () => void split(false),
  below: () => void split(true),
  mode: () => press(".tmode", "Claude shows a question. Answer it first"),
  model: () => press("[data-model]", "Claude shows a question. Answer it first"),
  speak: () => press(".tmic", "Speaking needs a running chat and a browser that turns speech into text on this computer, such as Chrome"),
  stop: () => press(".tstop", "Claude is not working, or your message is not sent yet"),
  find: () => dispatchEvent(new Event("deskroost-find")),
  commands: () => show("palette"),
  screens: () => show("goto"),
  labels: listKeys,
  help: () => show("cheat"),
};
export function runKey(does: Does, n = 0, way: Way = "left") {
  leavePrefix();
  focusBack();
  RUN[does](n, way);
}

// ------------------------------------------------------------ tmux keys

const PREFIX_WAITS = 4000;
let armed = 0;
let mark: HTMLElement | null = null;
function arm(chord: string | null) {
  clearTimeout(armed);
  mark?.remove();
  mark = null;
  armed = 0;
  if (!chord) return;
  armed = window.setTimeout(() => arm(null), PREFIX_WAITS);
  mark = document.createElement("div");
  mark.id = "prefix";
  mark.textContent = `${chordName(chord)} …  c new · z zoom · s v split · x close · n p tab · ? all`;
  document.body.append(mark);
}
function act(a: Act) {
  if (a.do === "tab") void newTab();
  else if (a.do === "split" || a.do === "below") void split(a.do === "below");
  else if (a.do === "zoom") zoom();
  else if (a.do === "close_split") closeThisSplit();
  else if (a.do === "close_tab") closeThisTab();
  else if (a.do === "next" || a.do === "previous") stepWindow(a.do === "next" ? 1 : -1);
  else if (a.do === "next_split") stepPane(1);
  else if (a.do === "number") goTab(a.n);
  else if (a.do === "list") show("tabs");
  else if (a.do === "help") show("cheat");
  else if (a.do === "send") document.activeElement?.dispatchEvent(new Event("deskroost-ctrl-a"));
  else if (a.do === "leave") (document.activeElement as HTMLElement | null)?.blur();
  else if (a.do === "last") lastTab();
  else if (a.do === "side") toSplit(a.way);
}
const PANEL_KEYS: Record<string, Act["do"]> = {
  "Ctrl+Shift+Enter": "split",
  "Ctrl+Shift+\\": "below",
  "Ctrl+Shift+Z": "zoom",
  "Ctrl+Shift+W": "close_split",
  "Ctrl+Shift+Q": "close_split",
  "Ctrl+O": "next_split",
  "Ctrl+Q": "previous",
};
/** The same keys with the keyboard in a terminal below a chat. The splits of the terminal screen are not in view there. */
function actBelow(what: Act["do"], n = 0, way: Way = "left") {
  from = document.activeElement as HTMLElement | null;
  if (what === "tab" || what === "split" || what === "below") RUN.dock_new(0, way);
  else if (what === "zoom") RUN.grow(0, way);
  else if (what === "close_split" || what === "close_tab") RUN.close_doc(0, way);
  else if (what === "next" || what === "next_split" || what === "previous") {
    stepDocked(what === "previous" ? -1 : 1);
    later(DOCK);
  } else if (what === "number") goChat(n);
  else if (what === "leave") toBox();
  else if (what === "side") toPart(way);
  else return false;
  return true;
}
const isBelow = (e: KeyboardEvent) => e.target instanceof Element && !!e.target.closest(".tdock");
function toSplit(way: Way) {
  const w = currentWindow();
  const from = w?.panes.find((p) => p.id === currentPane());
  const to = from && w && beside(from, w.panes, way);
  if (to) selectPane(to.id);
}
/** True when the key belongs to the prefix. Only terminals have one, and twice cancels it. */
function tmuxKey(e: KeyboardEvent): boolean {
  const inTerminal = e.target instanceof Element && e.target.matches(".xterm-helper-textarea");
  const prefix = !e.metaKey && getState().look.prefixes.includes(chordOf(e));
  if (!armed) {
    // A normal terminal has no tmux, so the keys are the shell's.
    if (!prefix || !inTerminal || e.repeat || (!isBelow(e) && isNormal(currentWindow()?.id))) return false;
    arm(chordOf(e));
    return true;
  }
  if (isModifier(e.key)) return false;
  // Still held down.
  if (prefix && e.repeat) return true;
  arm(null);
  if (prefix) return true;
  if (!inTerminal) return false;
  const a = actOf(e);
  if (a && !(isBelow(e) && actBelow(a.do, a.do === "number" ? a.n : 0, a.do === "side" ? a.way : "left"))) act(a);
  return true;
}

// ------------------------------------------------------------ choosing a key

let recording: ((chord: string | null) => void) | null = null;
/** The next key pressed. `null`: given up. Returns how to stop. */
export function recordKey(done: (chord: string | null) => void) {
  recording = done;
  return () => {
    if (recording === done) recording = null;
  };
}
function record(e: KeyboardEvent) {
  if (isModifier(e.key) || e.repeat) return;
  const end = (chord: string | null) => {
    const done = recording;
    recording = null;
    done?.(chord);
  };
  if (e.key === "Escape") return end(null);
  const used = SHORTCUTS.find((s) => s.test(e));
  const why = unfit(e) ?? (getState().look.prefixes.includes(chordOf(e)) ? `${chordName(chordOf(e))} is a tmux prefix` : used ? `${chordName(chordOf(e))} is taken: ${used.what}` : null);
  if (why) toast(why, "err");
  else end(chordOf(e));
}
/** Before anything else sees the key. True when the app used it. */
export function handleKey(e: KeyboardEvent): boolean {
  // These all belong to the other PC.
  if (e.target instanceof Element && e.target.matches(".rdkeys")) return false;
  if (recording) {
    e.preventDefault();
    e.stopImmediatePropagation();
    record(e);
    return true;
  }
  if (prefixKey(e) || tmuxKey(e)) {
    e.preventDefault();
    e.stopImmediatePropagation();
    return true;
  }
  if (hintsOpen()) {
    if (!e.ctrlKey && !e.altKey && !e.metaKey) {
      e.preventDefault();
      e.stopImmediatePropagation();
      if (!e.shiftKey && arrowInHints(e)) return true;
      hintKey(e);
      return true;
    }
    if (!escapes(e) && !["Control", "Shift", "Alt", "Meta"].includes(e.key)) closeHints();
  }
  const hit = SHORTCUTS.find((s) => s.test(e));
  if (!hit) return false;
  // Behind an open dialog only the keys that switch dialogs work.
  if (document.querySelector("dialog[open]") && !OVERLAYS.has(hit.keys)) return false;
  e.preventDefault();
  e.stopPropagation();
  const below = isBelow(e) ? PANEL_KEYS[hit.keys] : undefined;
  if (below) {
    if (!e.repeat) actBelow(below);
  } else hit.run(e);
  return true;
}
