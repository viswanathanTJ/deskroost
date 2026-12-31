// What one key does after the prefix (Ctrl+;). The list on the screen and the shortcut sheet come from this table.

import type { Way } from "./prefix";

export type Place = "terminal" | "chat" | "other";
export type Group = "Tabs" | "Go to" | "Splits" | "File" | "Chat" | "More";
export type Does =
  | "tabs"
  | "number"
  | "next"
  | "previous"
  | "last"
  | "waiting"
  | "new"
  | "choose"
  | "close"
  | "swap"
  | "running"
  | "left"
  | "other_side"
  | "move_left"
  | "move_right"
  | "files"
  | "find_file"
  | "changes"
  | "doc"
  | "next_doc"
  | "previous_doc"
  | "mention"
  | "grow"
  | "flip"
  | "leave"
  | "dock"
  | "dock_new"
  | "dock_next"
  | "close_doc"
  | "chats"
  | "write"
  | "speak"
  | "side"
  | "next_split"
  | "zoom"
  | "close_split"
  | "split"
  | "below"
  | "mode"
  | "model"
  | "stop"
  | "find"
  | "commands"
  | "screens"
  | "labels"
  | "help";
export interface KeyRow {
  keys: string[];
  /** For people, when the keys themselves would be too many. */
  shown?: string;
  group: Group;
  does: Does;
  /** Without a text the key does nothing there. */
  what: Partial<Record<Place, string>>;
}
const all = (text: string) => ({ terminal: text, chat: text, other: text });
const ARROWS: Record<string, Way> = { ArrowLeft: "left", ArrowDown: "down", ArrowUp: "up", ArrowRight: "right" };

// A letter alone is on a label and is the same on every screen. T C R D M U A P are the screens at the left (SCREENS in
// state.ts) and must not be used here. What has no button takes Shift or a sign.
export const TABLE: KeyRow[] = [
  { keys: ["0"], group: "Tabs", does: "tabs", what: all("Search tabs") },
  { keys: [..."123456789"], shown: "1 … 9", group: "Tabs", does: "number", what: { terminal: "Tab by number", chat: "Chat by number", other: "Tab by number" } },
  { keys: ["N"], group: "Tabs", does: "next", what: { terminal: "Next tab", chat: "Next chat", other: "Next tab" } },
  { keys: ["P"], group: "Tabs", does: "previous", what: { terminal: "Previous tab", chat: "Previous chat", other: "Previous tab" } },
  { keys: ["Tab"], group: "Tabs", does: "last", what: all("The tab before") },
  { keys: ["<"], group: "Tabs", does: "move_left", what: { terminal: "Move this tab to the left", chat: "Move this tab to the left" } },
  { keys: [">"], group: "Tabs", does: "move_right", what: { terminal: "Move this tab to the right", chat: "Move this tab to the right" } },
  { keys: ["+"], group: "Tabs", does: "new", what: { terminal: "Chat or terminal in any folder", chat: "New chat", other: "New tab" } },
  { keys: ["n"], group: "Tabs", does: "choose", what: all("Choose what to open") },
  { keys: ["Q"], group: "Tabs", does: "close", what: { terminal: "Close this tab", chat: "End this chat" } },
  { keys: ["w"], group: "Go to", does: "swap", what: { terminal: "Show as chat", chat: "Show as terminal", other: "Chats" } },
  { keys: ["!"], group: "Go to", does: "waiting", what: all("Next chat that waits for you") },
  { keys: ["i"], group: "Go to", does: "write", what: { chat: "Message box" } },
  { keys: ["f"], group: "Go to", does: "files", what: { chat: "Files" } },
  { keys: ["F"], group: "Go to", does: "find_file", what: { chat: "Find a file" } },
  { keys: ["g"], group: "Go to", does: "changes", what: { chat: "Changes in git" } },
  { keys: ["e"], group: "Go to", does: "running", what: { chat: "Running agents" } },
  { keys: ["h"], group: "Go to", does: "dock", what: { chat: "Terminal below. In it: closes the panel" } },
  { keys: ["s"], group: "Go to", does: "dock_new", what: { chat: "New terminal below" } },
  { keys: ["O"], group: "Go to", does: "dock_next", what: { chat: "Next terminal below" } },
  { keys: ["l"], group: "Go to", does: "chats", what: { chat: "All chats" } },
  { keys: ["b"], group: "Go to", does: "left", what: { chat: "Side bar" } },
  { keys: ["B"], group: "Go to", does: "other_side", what: { chat: "Side bar to the other side" } },
  { keys: ["G"], group: "Go to", does: "screens", what: all("Another screen or PC") },
  { keys: ["ArrowLeft", "ArrowDown", "ArrowUp", "ArrowRight"], shown: "Arrows", group: "Splits", does: "side", what: { terminal: "Split on that side" } },
  { keys: ["ArrowLeft", "ArrowDown", "ArrowUp", "ArrowRight"], shown: "Arrows", group: "Go to", does: "side", what: { chat: "Part on that side" } },
  { keys: ["ArrowLeft", "ArrowDown", "ArrowUp", "ArrowRight"], shown: "Arrows", group: "Go to", does: "side", what: { other: "Nearest button on that side" } },
  { keys: ["O"], group: "Splits", does: "next_split", what: { terminal: "Next split" } },
  { keys: ["Z"], group: "Splits", does: "zoom", what: { terminal: "Zoom this split" } },
  { keys: ["X"], group: "Splits", does: "close_split", what: { terminal: "Close this split" } },
  { keys: ["S"], group: "Splits", does: "split", what: { terminal: "Split side by side" } },
  { keys: ["V"], group: "Splits", does: "below", what: { terminal: "Split below" } },
  { keys: ["D"], group: "Go to", does: "leave", what: { terminal: "Out of the terminal, to the tabs" } },
  { keys: ["v"], group: "File", does: "doc", what: { chat: "Show or hide it" } },
  { keys: [","], group: "File", does: "previous_doc", what: { chat: "Previous open file" } },
  { keys: ["."], group: "File", does: "next_doc", what: { chat: "Next open file" } },
  { keys: ["V"], group: "File", does: "flip", what: { chat: "Changes, or the whole file" } },
  { keys: ["@"], group: "File", does: "mention", what: { chat: "Mention it to Claude" } },
  { keys: ["z"], group: "File", does: "grow", what: { chat: "Larger, and back. Also the terminal" } },
  { keys: ["x"], group: "File", does: "close_doc", what: { chat: "Close it. Also the terminal" } },
  { keys: ["A"], group: "Chat", does: "mode", what: { chat: "What Claude may do by itself" } },
  { keys: ["M"], group: "Chat", does: "model", what: { chat: "Model and effort" } },
  { keys: ["T"], group: "Chat", does: "speak", what: { chat: "Speak, and stop listening" } },
  { keys: ["q"], group: "Chat", does: "stop", what: { chat: "Stop Claude" } },
  { keys: ["/"], group: "More", does: "find", what: { terminal: "Find in the terminal", chat: "Find in the messages" } },
  { keys: [":"], group: "More", does: "commands", what: all("Commands") },
  { keys: ["Space"], group: "More", does: "labels", what: all("List of these keys") },
  { keys: ["?"], group: "More", does: "help", what: all("All shortcuts") },
];
/** For the labels on the screen: the key of each command, and the letters that no other label may begin with. Those with Shift are apart. */
export function keysOf(place: Place) {
  const rows = rowsFor(place);
  return {
    of: new Map(rows.filter((r) => !r.shown).map((r) => [r.does as string, r.keys[0] as string])),
    taken: new Set(rows.flatMap((r) => r.keys).filter((k) => /^[a-z]$/.test(k)).map((k) => k.toUpperCase())),
  };
}
export const GROUPS: Group[] = ["Tabs", "Go to", "Splits", "File", "Chat", "More"];
export const rowsFor = (place: Place) => TABLE.filter((r) => r.what[place]);
/** As on the labels: F is the key alone, ⇧F the one with Shift. */
export const shownKey = (k: string) => (/^[A-Z]$/.test(k) ? `⇧${k}` : /^[a-z]$/.test(k) ? k.toUpperCase() : k);
export const shownKeys = (r: KeyRow) => r.shown ?? r.keys.map(shownKey).join(" ");

type Pressed = Pick<KeyboardEvent, "key" | "code" | "ctrlKey" | "altKey" | "metaKey" | "shiftKey">;
/** The letter of the key, as Shift and not Caps Lock has it. X closes more than x. Also where the keyboard writes none of ours, such as a Cyrillic one. */
function nameOf(e: Pressed): string {
  if (e.key === " ") return "Space";
  const letter = /^Key([A-Z])$/.exec(e.code)?.[1];
  if (letter && e.key.length === 1 && e.key > "\x7f") return e.shiftKey ? letter : letter.toLowerCase();
  return /^[a-z]$/i.test(e.key) ? (e.shiftKey ? e.key.toUpperCase() : e.key.toLowerCase()) : e.key;
}
/** With Ctrl a key is the browser's or one of our own shortcuts, such as Ctrl+L. */
export function doesOf(e: Pressed, place: Place): { does: Does; n?: number; way?: Way } | null {
  if (e.ctrlKey || e.altKey || e.metaKey) return null;
  const key = nameOf(e);
  const row = rowsFor(place).find((r) => r.keys.includes(key));
  if (!row) return null;
  if (row.does === "number") return { does: "number", n: Number(key) };
  const way = row.does === "side" ? ARROWS[key] : undefined;
  return way ? { does: "side", way } : { does: row.does };
}
