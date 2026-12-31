// xterm.js made to show a tmux pane: it draws and types, and never answers for the terminal.

import { fontStack } from "../fonts";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { WebglAddon } from "@xterm/addon-webgl";
import { type ITheme, Terminal } from "@xterm/xterm";
import type { PaneLink } from "../hub";
import { picturesIn } from "../files";
import { linkProvider, openLink } from "./links";
import type { Picking } from "./pick";

export const SCROLLBACK = 10_000;
export const LINE_HEIGHT = 1.15;

/** The programs asked tmux, and tmux has answered. A second answer would arrive as typed keys. */
export function muteAnswers(t: Terminal) {
  const p = t.parser;
  const swallow = () => true;
  for (const prefix of [undefined, ">", "="]) p.registerCsiHandler({ prefix, final: "c" }, swallow);
  for (const prefix of [undefined, "?"]) {
    p.registerCsiHandler({ prefix, final: "n" }, swallow);
    p.registerCsiHandler({ prefix, intermediates: "$", final: "p" }, swallow);
  }
  p.registerCsiHandler({ prefix: ">", final: "q" }, swallow);
  p.registerCsiHandler({ prefix: "?", final: "u" }, swallow);
  p.registerCsiHandler({ final: "t" }, swallow);
  p.registerDcsHandler({ intermediates: "$", final: "q" }, swallow);
  p.registerDcsHandler({ intermediates: "+", final: "q" }, swallow);
  for (const colour of [4, 10, 11, 12]) p.registerOscHandler(colour, (data) => data.split(";").includes("?"));
}

/** What xterm.js answers by itself. */
export const isAnswer = (data: string) => /^\x1b(\[[\d;?>$]*[cnRyt]|\[\?\d*u|[P\]])/.test(data);

export function themeFromPage(font: string): { theme: ITheme; light: boolean; font: string } {
  const css = getComputedStyle(document.documentElement);
  const v = (name: string) => css.getPropertyValue(name).trim();
  const light = v("color-scheme") === "light" || css.colorScheme === "light";
  return {
    light,
    font: fontStack(font, v("--mono")),
    theme: {
      background: v("--bg"),
      foreground: v("--fg"),
      cursor: v("--fg"),
      cursorAccent: v("--bg"),
      selectionBackground: `${v("--blue")}59`,
      black: light ? v("--fg") : v("--s3"),
      red: v("--red"),
      green: v("--green"),
      yellow: v("--amber"),
      blue: v("--blue"),
      magenta: v("--purple"),
      cyan: v("--cyan"),
      white: light ? v("--mut") : v("--fg2"),
      brightBlack: v("--ctl"),
      brightRed: v("--red"),
      brightGreen: v("--green"),
      brightYellow: v("--amber"),
      brightBlue: v("--blue"),
      brightMagenta: v("--purple"),
      brightCyan: v("--cyan"),
      brightWhite: light ? v("--s3") : v("--fg"),
    },
  };
}

/** Size of one character as xterm.js will draw it: whole device pixels. */
export function cellSize(font: string, px: number): { w: number; h: number } {
  const c = document.createElement("canvas").getContext("2d");
  if (!c) return { w: px * 0.6, h: px * LINE_HEIGHT * 1.2 };
  c.font = `${px}px ${font}`;
  const m = c.measureText("W");
  const dpr = devicePixelRatio || 1;
  const high = Math.ceil((m.fontBoundingBoxAscent + m.fontBoundingBoxDescent) * dpr);
  return { w: Math.max(1, Math.floor(m.width * dpr)) / dpr, h: Math.floor(high * LINE_HEIGHT) / dpr };
}

/** The largest text, at most `max`, with which every box holds its rows and columns. */
export function fitText(
  boxes: { w: number; h: number; cols: number; rows: number }[],
  max: number,
  min: number,
  size: (px: number) => { w: number; h: number },
): number {
  for (let px = max; px > min; px -= 0.5) {
    const cell = size(px);
    if (boxes.every((b) => cell.w * b.cols <= b.w && cell.h * b.rows <= b.h)) return px;
  }
  return min;
}

// ------------------------------------------------------------ keys of the phone's key row

export type Mod = "ctrl" | "alt" | "shift";
const ARROWS: Record<string, string> = { ArrowUp: "A", ArrowDown: "B", ArrowRight: "C", ArrowLeft: "D", Home: "H", End: "F" };
const TILDE: Record<string, number> = { PageUp: 5, PageDown: 6 };
const PLAIN: Record<string, string> = { Escape: "\x1b", Tab: "\t", Enter: "\r" };

/** What a key sends, with the modifiers armed on the key row. */
export function keyBytes(key: string, mods: ReadonlySet<Mod>, appCursor: boolean): string {
  const m = 1 + (mods.has("shift") ? 1 : 0) + (mods.has("alt") ? 2 : 0) + (mods.has("ctrl") ? 4 : 0);
  const arrow = ARROWS[key];
  if (arrow) return m > 1 ? `\x1b[1;${m}${arrow}` : `\x1b${appCursor ? "O" : "["}${arrow}`;
  const tilde = TILDE[key];
  if (tilde) return m > 1 ? `\x1b[${tilde};${m}~` : `\x1b[${tilde}~`;
  if (key === "Tab" && mods.has("shift")) return "\x1b[Z";
  let s = PLAIN[key] ?? key;
  if (s.length === 1 && s !== "\x1b") {
    if (mods.has("shift")) s = s.toUpperCase();
    // Ctrl keeps the low five bits of @ A–Z [ \ ] ^ _, and of the space.
    if (mods.has("ctrl") && /^[@-_a-z ]$/.test(s)) s = String.fromCharCode(s.toUpperCase().charCodeAt(0) & 31);
  }
  return mods.has("alt") ? `\x1b${s}` : s;
}

// ------------------------------------------------------------ typing while tabs move

/** Longer than the pause between two keys of somebody who types without looking. */
const PAUSE = 500;
let held = false;
let quietUntil = 0;
let onLost: () => void = () => {};

/** Drops keys while it is still open which terminal they will be meant for. */
export const holdKeys = (on: boolean) => {
  held = on;
};
/** Another terminal took the place of one that went away by itself: drop keys until a pause. */
export function waitForPause(lost: () => void) {
  quietUntil = performance.now() + PAUSE;
  onLost = lost;
}
/** The user pointed at a terminal, so the next keys are meant for it. */
export const trustKeys = () => {
  quietUntil = 0;
};
function mayType(data: string): boolean {
  if (held) return false;
  const now = performance.now();
  if (now >= quietUntil) return true;
  // Reports of the mouse and of focus are no typing.
  if (!/^\x1b\[[<MIO]/.test(data)) {
    quietUntil = now + PAUSE;
    onLost();
    onLost = () => {};
  }
  return false;
}

// ------------------------------------------------------------ one terminal

/** Bytes of output that wait while somebody selects text. */
const MOST_HELD = 4 << 20;

export interface PaneTerm {
  term: Terminal;
  write(data: Uint8Array): void;
  /** Old output: its questions were answered long ago. */
  replay(data: Uint8Array): void;
  /** While it is on, new output waits. */
  still(on: boolean): void;
  /** All of it is drawn anew. */
  fresh(): void;
  /** Selecting with a finger, on a phone. */
  pick: Picking | null;
  dispose(): void;
}

/** `press` tells what a key sends, and `pictures` gets those that are pasted or dropped. */
export function createTerm(host: HTMLElement, px: number, font: string, link: () => PaneLink | null, press: (data: string) => string, pictures: (files: File[]) => void, copied: (trouble?: string) => void, answers = false): PaneTerm {
  const look = themeFromPage(font);
  const term = new Terminal({
    allowProposedApi: true,
    fontFamily: look.font,
    fontSize: px,
    lineHeight: LINE_HEIGHT,
    theme: look.theme,
    // Programs pick colours for a dark terminal.
    minimumContrastRatio: look.light ? 4.5 : 1,
    scrollback: SCROLLBACK,
    cursorBlink: true,
    cursorInactiveStyle: "outline",
    // Links with a name of their own. Only http and https get here.
    linkHandler: { activate: (_, url) => openLink(url) },
  });
  // Without tmux in between this is the terminal the programs ask.
  if (!answers) muteAnswers(term);
  term.loadAddon(new Unicode11Addon());
  // tmux counts cells the modern way, too.
  term.unicode.activeVersion = "11";
  term.registerLinkProvider(linkProvider(term));
  term.open(host);
  try {
    const gl = new WebglAddon();
    gl.onContextLoss(() => gl.dispose());
    term.loadAddon(gl);
  } catch {
    // No WebGL: the slower DOM renderer stays.
  }

  const text = new TextEncoder();
  let replaying = 0;
  term.onData((data) => !(replaying && isAnswer(data)) && mayType(data) && link()?.type(text.encode(press(data))));
  // Old mouse reports are bytes, not text.
  term.onBinary((data) => mayType(data) && link()?.type(Uint8Array.from(data, (c) => c.charCodeAt(0))));
  // The prefix keeps Ctrl+A for itself, so this is how the program gets one.
  term.textarea?.addEventListener("deskroost-ctrl-a", () => term.input("\x01"));
  term.attachCustomKeyEventHandler((e) => {
    if (e.code === "Backspace" && e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey) {
      // Toshy sends this for Ctrl+W in browsers, and other editors erase a word with it too.
      if (e.type === "keydown") {
        e.preventDefault();
        term.input("\x17");
      }
      return false;
    }
    if (e.code === "KeyV" && e.ctrlKey && !e.shiftKey && !e.metaKey) {
      // The browser answers with a paste event. With Alt it is the key itself, for vim and the like.
      if (e.altKey && e.type === "keydown") {
        e.preventDefault();
        term.input("\x16");
      }
      return false;
    }
    if (!e.ctrlKey || !e.shiftKey || e.altKey || e.metaKey) return true;
    if (e.code === "KeyC") {
      if (e.type === "keydown") {
        e.preventDefault();
        copy(term);
      }
      return false;
    }
    // The browser answers with a paste event.
    return e.code !== "KeyV";
  });

  // Programs that take the mouse, such as Claude, select by themselves and send the text (OSC 52).
  term.parser.registerOscHandler(52, (data) => {
    const s = clipboardText(data);
    if (s) toClipboard(s, copied);
    return true;
  });
  // Everything else is selected here. The mouse may be let go outside of the terminal.
  const onDown = (e: PointerEvent) => {
    if (e.button !== 0 || e.pointerType === "touch") return;
    const before = term.getSelection();
    const done = () => {
      // xterm finishes the selection after this event.
      setTimeout(() => {
        const s = term.getSelection();
        if (s.trim() && s !== before && copy(term)) copied();
      });
    };
    addEventListener("pointerup", done, { once: true });
  };
  host.addEventListener("pointerdown", onDown, true);

  // Only tmux knows whether the program wants paste markers, so pasted text is sent apart from keys.
  const paste = (e: Event, data: DataTransfer | null) => {
    e.preventDefault();
    e.stopImmediatePropagation();
    const s = data?.getData("text/plain");
    const found = picturesIn(data);
    if (s && mayType(s)) link()?.paste(s);
    else if (found.length) mayType("picture") && pictures(found);
    // The browser has nothing that it can give. Claude may find it in the clipboard of its own PC when it gets the key.
    else if (!s && e.type === "paste") term.input("\x16");
  };
  const onPaste = (e: ClipboardEvent) => paste(e, e.clipboardData);
  const onDrop = (e: DragEvent) => paste(e, e.dataTransfer);
  const onInput = (e: InputEvent) => {
    if (e.inputType !== "insertFromPaste" && e.inputType !== "insertFromDrop") return;
    e.preventDefault();
    e.stopImmediatePropagation();
    const s = e.data ?? e.dataTransfer?.getData("text/plain");
    if (s && mayType(s)) link()?.paste(s);
  };
  host.addEventListener("paste", onPaste, true);
  host.addEventListener("drop", onDrop, true);
  host.addEventListener("beforeinput", onInput, true);
  let held: Uint8Array[] | null = null;
  let size = 0;
  return {
    term,
    pick: null,
    write(data) {
      if (!held) return term.write(data);
      held.push(data);
      size += data.length;
      if (size > MOST_HELD) this.pick?.stop();
    },
    still(on) {
      const waiting = held ?? [];
      held = on ? waiting : null;
      if (on) return;
      size = 0;
      for (const data of waiting) term.write(data);
    },
    fresh() {
      held = null;
      size = 0;
      this.pick?.stop();
    },
    replay(data) {
      replaying++;
      term.write(data, () => {
        replaying--;
      });
    },
    dispose() {
      host.removeEventListener("pointerdown", onDown, true);
      host.removeEventListener("paste", onPaste, true);
      host.removeEventListener("drop", onDrop, true);
      host.removeEventListener("beforeinput", onInput, true);
      term.dispose();
    },
  };
}

let later: AbortController | null = null;
/** Browsers may refuse this without a click or key just before, so then it is done with the next one. */
function toClipboard(s: string, done: (trouble?: string) => void) {
  later?.abort();
  navigator.clipboard?.writeText(s).then(() => done(), () => {
    done("The browser held the copy back. Click or press a key once to finish it.");
    later = new AbortController();
    const again = () => {
      later?.abort();
      navigator.clipboard.writeText(s).then(() => done(), () => done("The browser does not allow copying here"));
    };
    for (const type of ["pointerup", "keydown"]) addEventListener(type, again, { capture: true, signal: later.signal });
  });
}

export function copy(term: Terminal): boolean {
  const s = term.getSelection();
  if (!s) return false;
  void navigator.clipboard?.writeText(s).catch(() => {});
  return true;
}

/** The text a program wants in the clipboard: `c;BASE64`. A question for its content (`?`) gets no answer. */
export function clipboardText(data: string): string | null {
  const packed = data.slice(data.indexOf(";") + 1);
  if (!packed || packed === "?") return null;
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(Uint8Array.from(atob(packed), (c) => c.charCodeAt(0)));
  } catch {
    return null;
  }
}
