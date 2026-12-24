// App shortcuts. Every other key belongs to the terminal that has focus.

import { listAll } from "./files-api";
import { arrowInHints } from "./nav";
import {
  chatHere,
  chatsInOrder,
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
  seenAsChat,
  setAsChat,
  setLook,
  setText,
  setState,
  showChat,
  showPane,
  stepChat,
  stepPane,
  stepPc,
  stepWindow,
  tmuxSessions,
  windowsOf,
} from "./state";
import { closeSplit, closeTab } from "./screens/ending";
import { closeHints, hintKey, hintsOpen, toggleHints } from "./hints";
import { chordName, chordOf, isModifier, unfit } from "./chords";
import { type Act, actOf, beside } from "./prefix";
import { toast } from "./ui";

export type Overlay = "palette" | "goto" | "cheat" | "newchat" | "newterm" | null;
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
      const from = where === null ? (currentWindow()?.panes.find((p) => p.id === currentPane())?.cwd ?? null) : where || null;
      const pane = await runInTab(from, "claude", revealSoon);
      if (pane) asChatSoon(pc, pane);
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
function asChatSoon(pc: string, pane: string) {
  let done = false;
  const until = Date.now() + 60_000;
  const look = () => {
    if (done || Date.now() > until) return;
    if (!getState().data[pc]?.chats?.some((c) => c.pane === pane && c.id)) return;
    done = true;
    // Later, not inside the change that is going on. Only while this tab is in view.
    setTimeout(() => getState().pc === pc && currentPane() === pane && setAsChat(true));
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
  const icons = look.rail === "icons" || (look.rail === "auto" && (narrow || screen === "resources"));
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
  const w = windowsOf(s.data[s.pc ?? ""]?.tmux)[n - 1];
  if (!w) return toast(`There is no tab ${n}`);
  selectWindow(w.id);
  go("terminal");
  // The tab in view may have lost the keyboard. On a phone this would open its keyboard.
  if (!s.phone) (document.querySelector<HTMLElement>(".tbox textarea") ?? document.querySelector<HTMLElement>(".pane.foc .xterm-helper-textarea") ?? document.querySelector<HTMLElement>(".pane .xterm-helper-textarea"))?.focus();
}

const onChats = () => getState().screen === "chats";
export function goChat(n: number) {
  const s = getState();
  const c = chatsInOrder(s.data[s.pc ?? ""])[n - 1];
  if (c) showChat(c);
  else toast(`There is no chat ${n}`);
}
/** Starts Claude in a new tab and opens its chat when it is known. */
export const inShell = (s: string) => `'${s.replace(/'/g, `'\\''`)}'`;
export async function startChat(folder: string | null, command = "claude", says = "Starting Claude in a new tab…") {
  toast(says);
  const pc = getState().pc;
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
/** The same chat, as text or in its terminal. */
export function swapView() {
  const s = getState();
  if (onChats()) {
    const pane = s.data[s.pc ?? ""]?.chats?.find((c) => c.id && c.id === s.chat)?.pane;
    if (pane) showPane(pane);
    else go("terminal");
    return;
  }
  const chat = s.screen === "terminal" ? chatHere() : null;
  if (chat) setAsChat(!seenAsChat());
  else if (s.screen === "terminal") toast("No Claude chat runs in this tab");
  else go("chats");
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
    what: "Leave the terminal or text field, and label everything to press it by key. Twice: back to typing",
    test: escapes,
    run: (e) => !e.repeat && toggleHints(),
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
const OVERLAYS = new Set(["Ctrl+;", "Ctrl+Shift+P", "Ctrl+Shift+G", "Ctrl+Shift+/"]);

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
/** Where the prefix, then Tab goes back to. */
let [here, before]: (string | null)[] = [null, null];
onChange(() => {
  const w = currentWindow()?.id ?? null;
  if (w && w !== here) [here, before] = [w, here];
});
function act(a: Act) {
  const w = currentWindow();
  if (a.do === "tab") void newTab();
  else if (a.do === "split" || a.do === "below") void split(a.do === "below");
  else if (a.do === "zoom") zoom();
  else if (a.do === "close_split") closeThisSplit();
  else if (a.do === "close_tab") closeThisTab();
  else if (a.do === "next" || a.do === "previous") stepWindow(a.do === "next" ? 1 : -1);
  else if (a.do === "next_split") stepPane(1);
  else if (a.do === "number") goTab(a.n);
  else if (a.do === "list") show("palette");
  else if (a.do === "help") show("cheat");
  else if (a.do === "send") document.activeElement?.dispatchEvent(new Event("deskroost-ctrl-a"));
  else if (a.do === "leave") (document.activeElement as HTMLElement | null)?.blur();
  else if (a.do === "last") {
    const s = getState();
    if (before && windowsOf(s.data[s.pc ?? ""]?.tmux).some((x) => x.id === before)) selectWindow(before);
  } else if (a.do === "side") {
    const from = w?.panes.find((p) => p.id === currentPane());
    const to = from && w && beside(from, w.panes, a.way);
    if (to) selectPane(to.id);
  }
}
/** True when the key belongs to the prefix. Only terminals have one, and twice cancels it. */
function tmuxKey(e: KeyboardEvent): boolean {
  const inTerminal = e.target instanceof Element && e.target.matches(".xterm-helper-textarea");
  const prefix = !e.metaKey && getState().look.prefixes.includes(chordOf(e));
  if (!armed) {
    // A normal terminal has no tmux, so the keys are the shell's.
    if (!prefix || !inTerminal || e.repeat || isNormal(currentWindow()?.id)) return false;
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
  if (a) act(a);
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
  if (tmuxKey(e)) {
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
  hit.run(e);
  return true;
}
