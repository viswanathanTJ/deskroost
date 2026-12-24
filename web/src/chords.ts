// Keys that the user chooses, as text such as `Ctrl+Semicolon`.

type Pressed = Pick<KeyboardEvent, "code" | "ctrlKey" | "altKey" | "shiftKey" | "metaKey">;
export const isModifier = (key: string) => ["Control", "Shift", "Alt", "Meta", "CapsLock", "AltGraph"].includes(key);
/** A key with what is held down, such as `Ctrl+KeyA`. */
export const chordOf = (e: Pressed) => `${e.ctrlKey ? "Ctrl+" : ""}${e.altKey ? "Alt+" : ""}${e.shiftKey ? "Shift+" : ""}${e.code}`;
const SIGNS: Record<string, string> = { Semicolon: ";", Comma: ",", Period: ".", Slash: "/", Backslash: "\\", Quote: "'", Backquote: "`", BracketLeft: "[", BracketRight: "]", Minus: "-", Equal: "=" };
export const chordName = (chord: string) =>
  chord
    .split("+")
    .map((k) => SIGNS[k] ?? k.replace(/^(Key|Digit)(?=.$)/, ""))
    .join("+");
/** Why it cannot be the prefix. Keys that write or edit text would be lost. */
export function unfit(e: Pressed): string | null {
  if (e.metaKey) return "The Super key belongs to your desktop";
  if (/^(F\d+|Home|End|Insert|PageUp|PageDown|Pause|ScrollLock)$/.test(e.code)) return null;
  if (!e.code || /^(Escape|Enter|Tab|Backspace|Delete|Arrow.*|Numpad.*)$/.test(e.code)) return "This key is needed for other things";
  return e.ctrlKey || e.altKey ? null : "Hold Ctrl or Alt with it, or take a key such as Home or F2";
}
