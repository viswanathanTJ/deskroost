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
  | "files"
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

export const TABLE: KeyRow[] = [
  { keys: ["0"], group: "Tabs", does: "tabs", what: all("Search tabs") },
  { keys: [..."123456789"], shown: "1 … 9", group: "Tabs", does: "number", what: { terminal: "Tab by number", chat: "Chat by number", other: "Tab by number" } },
  { keys: ["n"], group: "Tabs", does: "next", what: { terminal: "Next tab", chat: "Next chat", other: "Next tab" } },
  { keys: ["p"], group: "Tabs", does: "previous", what: { terminal: "Previous tab", chat: "Previous chat", other: "Previous tab" } },
  { keys: ["Tab"], group: "Tabs", does: "last", what: all("The tab before") },
  { keys: ["c"], group: "Tabs", does: "new", what: { terminal: "New tab, same folder", chat: "New chat", other: "New tab" } },
  { keys: ["C"], group: "Tabs", does: "choose", what: all("Choose what to open") },
  { keys: ["X"], group: "Tabs", does: "close", what: { terminal: "Close this tab", chat: "End this chat" } },
  { keys: ["e"], group: "Go to", does: "swap", what: { terminal: "Show as chat", chat: "Show as terminal", other: "Chats" } },
  { keys: ["u"], group: "Go to", does: "waiting", what: all("Next chat that waits for you") },
  { keys: ["m"], group: "Go to", does: "write", what: { chat: "Message box" } },
  { keys: ["f"], group: "Go to", does: "files", what: { chat: "Files" } },
  { keys: ["g"], group: "Go to", does: "changes", what: { chat: "Changes in git" } },
  { keys: ["r"], group: "Go to", does: "running", what: { chat: "Running agents" } },
  { keys: ["t"], group: "Go to", does: "dock", what: { chat: "Terminal below. In it: closes the panel" } },
  { keys: ["s"], group: "Go to", does: "dock_new", what: { chat: "New terminal below" } },
  { keys: ["o"], group: "Go to", does: "dock_next", what: { chat: "Next terminal below" } },
  { keys: ["a"], group: "Go to", does: "chats", what: { chat: "All chats" } },
  { keys: ["b"], group: "Go to", does: "left", what: { chat: "Side bar" } },
  { keys: ["B"], group: "Go to", does: "other_side", what: { chat: "Side bar to the other side" } },
  { keys: ["G"], group: "Go to", does: "screens", what: all("Another screen or PC") },
  { keys: ["ArrowLeft", "ArrowDown", "ArrowUp", "ArrowRight"], shown: "Arrows", group: "Splits", does: "side", what: { terminal: "Split on that side" } },
  { keys: ["ArrowLeft", "ArrowDown", "ArrowUp", "ArrowRight"], shown: "Arrows", group: "Go to", does: "side", what: { chat: "Part on that side" } },
  { keys: ["ArrowLeft", "ArrowDown", "ArrowUp", "ArrowRight"], shown: "Arrows", group: "Go to", does: "side", what: { other: "Nearest button on that side" } },
  { keys: ["o"], group: "Splits", does: "next_split", what: { terminal: "Next split" } },
  { keys: ["z"], group: "Splits", does: "zoom", what: { terminal: "Zoom this split" } },
  { keys: ["x"], group: "Splits", does: "close_split", what: { terminal: "Close this split" } },
  { keys: ["s"], group: "Splits", does: "split", what: { terminal: "Split side by side" } },
  { keys: ["v"], group: "Splits", does: "below", what: { terminal: "Split below" } },
  { keys: ["d"], group: "Go to", does: "leave", what: { terminal: "Out of the terminal, to the tabs" } },
  { keys: ["d"], group: "File", does: "doc", what: { chat: "Show or hide it" } },
  { keys: [","], group: "File", does: "previous_doc", what: { chat: "Previous open file" } },
  { keys: ["."], group: "File", does: "next_doc", what: { chat: "Next open file" } },
  { keys: ["v"], group: "File", does: "flip", what: { chat: "Changes, or the whole file" } },
  { keys: ["i"], group: "File", does: "mention", what: { chat: "Mention it to Claude" } },
  { keys: ["z"], group: "File", does: "grow", what: { chat: "Larger, and back. Also the terminal" } },
  { keys: ["x"], group: "File", does: "close_doc", what: { chat: "Close it. Also the terminal" } },
  { keys: ["P"], group: "Chat", does: "mode", what: { chat: "What Claude may do by itself" } },
  { keys: ["M"], group: "Chat", does: "model", what: { chat: "Model and effort" } },
  { keys: ["q"], group: "Chat", does: "stop", what: { chat: "Stop Claude" } },
  { keys: ["/"], group: "More", does: "find", what: { terminal: "Find in the terminal", chat: "Find in the messages" } },
  { keys: [":"], group: "More", does: "commands", what: all("Commands") },
  { keys: ["Space"], group: "More", does: "labels", what: all("List of these keys") },
  { keys: ["?"], group: "More", does: "help", what: all("All shortcuts") },
];
/** For the labels on the screen: the key of each command, and the letters that are used. */
export function keysOf(place: Place) {
  const rows = rowsFor(place);
  return {
    of: new Map(rows.filter((r) => !r.shown).map((r) => [r.does as string, r.keys[0] as string])),
    taken: new Set(rows.flatMap((r) => r.keys).filter((k) => k.length === 1).map((k) => k.toUpperCase())),
  };
}
export const GROUPS: Group[] = ["Tabs", "Go to", "Splits", "File", "Chat", "More"];
export const rowsFor = (place: Place) => TABLE.filter((r) => r.what[place]);
export const shownKeys = (r: KeyRow) => r.shown ?? r.keys.join(" ");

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
