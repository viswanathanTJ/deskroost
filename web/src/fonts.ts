// The text of terminals: its size and font, for every PC or for one.

import type { PcId } from "./proto";

export interface TermText {
  /** px */
  term: number;
  /** Empty for the built-in choice. */
  font: string;
}
export interface TermLook extends TermText {
  /** PCs with their own text. */
  own: Record<PcId, TermText>;
}

export const termText = (look: TermLook, pc: PcId | null): TermText => look.own[pc ?? ""] ?? look;
/** The change goes to the PC when it has its own text, and to all others together otherwise. */
export function changeText<L extends TermLook>(look: L, pc: PcId | null, change: Partial<TermText>): Partial<TermLook> {
  const own = pc ? look.own[pc] : undefined;
  return pc && own ? { own: { ...look.own, [pc]: { ...own, ...change } } } : change;
}
/** Gives a PC its own text, which starts as the common one, or takes it away. */
export function ownText(look: TermLook, pc: PcId, on: boolean): Partial<TermLook> {
  const { [pc]: _, ...others } = look.own;
  return { own: on ? { ...others, [pc]: { term: look.term, font: look.font } } : others };
}

/** In front of the built-in fonts, which draw what it does not have. */
export function fontStack(font: string, builtIn: string): string {
  const name = font.replace(/["'\\;{}<>\n]/g, "").trim();
  return name ? `"${name}", ${builtIn}` : builtIn;
}

const KNOWN = [
  "FiraCode Nerd Font Mono",
  "FiraCode Nerd Font",
  "Fira Code",
  "JetBrainsMono Nerd Font Mono",
  "JetBrains Mono",
  "CaskaydiaCove Nerd Font Mono",
  "Cascadia Code",
  "Cascadia Mono",
  "Hack Nerd Font Mono",
  "Hack",
  "MesloLGS NF",
  "Source Code Pro",
  "IBM Plex Mono",
  "Iosevka",
  "Inconsolata",
  "Geist Mono",
  "Roboto Mono",
  "Adwaita Mono",
  "Ubuntu Sans Mono",
  "Ubuntu Mono",
  "DejaVu Sans Mono",
  "Noto Sans Mono",
  "Liberation Mono",
  "SF Mono",
  "Menlo",
  "Consolas",
  "Courier New",
];
/** A browser does not list fonts, but text in a missing font gets the width of the fallback. */
export function hasFont(name: string): boolean {
  const c = document.createElement("canvas").getContext("2d");
  if (!c) return false;
  const width = (font: string) => {
    c.font = `72px ${font}`;
    return c.measureText("mmmmWWWiiil0O@#").width;
  };
  return ["serif", "sans-serif", "monospace"].some((other) => width(fontStack(name, other)) !== width(other));
}
export const fontsHere = () => KNOWN.filter(hasFont);
