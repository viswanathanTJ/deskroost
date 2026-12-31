// A Claude chat as text: the messages of crates/proto/src/talk.rs and what the page makes of them.

import type { Millis, PaneId } from "./proto";

export type Key = "escape" | "enter" | "tab" | "shift_tab" | "space" | "up" | "down" | "left" | "right" | number;
export interface Seat {
  pane: PaneId;
  pid: number;
}
export interface Place {
  at: number;
  last: string | null;
}
export type Req =
  | { do: "page"; chat: string; before: number | null }
  | { do: "more"; chat: string; after: Place; at: Seat | null; seen: number | null }
  | { do: "commands"; chat: string; cwd: string }
  | { do: "folders" }
  /** An empty folder stands for all of them. */
  | { do: "earlier"; folder: string }
  | { do: "typed"; chat: string; cwd: string }
  /** What waits until Claude has time for it: all of it, or `only` this one. `sent` tells how to send those with pictures again. */
  | { do: "take_back"; chat: string; at: Seat; only: string | null; sent: { waits: string; text: string; pictures: string[] }[] }
  | { do: "pictures" }
  | { do: "say"; at: Seat; text: string; pictures: string[]; once?: string }
  | { do: "press"; at: Seat; key: Key }
  | { do: "agent"; at: Seat; act: AgentAct; row: number; label: string; total: number }
  | { do: "stop_task"; at: Seat; name: string; newer: number; of: number };
export type Reply = { is: "page"; data: Page } | { is: "more"; data: More } | { is: "commands"; data: Command[] } | { is: "folders"; data: Recent[] } | { is: "earlier"; data: Earlier[] } | { is: "typed"; data: string[] } | { is: "taken"; data: string[] } | { is: "pictures"; data: string } | { is: "done" };
export interface Earlier {
  id: string;
  title: string;
  at: Millis;
  /** Where it was started. */
  folder: string;
  /** Nobody named it: the title is only the last message. An older PC does not say so. */
  unnamed?: boolean;
}
export interface Recent {
  path: string;
  at: Millis;
}
export interface Page {
  items: Item[];
  older: number | null;
  next: Place;
}
export interface More {
  items: Item[];
  next: Place;
  again: boolean;
  screen: Screen | null;
}
/** Lines keep the colour codes of the terminal. */
export type AgentAct = "view" | "stop" | "mark" | "leave";
export interface Screen {
  mark: number;
  work: string[];
  foot: string[];
  ask: string[];
  status?: Status;
  /** The agent that the terminal shows instead of the chat, and that gets what is typed. */
  viewing?: string;
  /** Commands that run in the background, the oldest first. */
  tasks?: Task[];
  /** The PC can stop them. An older one cannot. */
  stops?: boolean;
  /** Written and not read by Claude yet, the oldest first. An older PC does not tell, and cannot take them back. */
  waits?: string[];
}
export interface Task {
  id: string;
  name: string;
  /** As in Claude's own list. Older PCs do not tell. */
  command?: string;
  since: Millis;
}
export interface Status {
  context_used: number | null;
  context_tokens: number | null;
  context_size: number | null;
  effort: string | null;
  fast: boolean;
  added: number;
  removed: number;
  branch: string | null;
}
export interface Command {
  name: string;
  about: string;
  from: "user" | "project" | "plugin" | "claude";
}
export type Item = { id: string; at: Millis } & (
  | { kind: "user"; text: string; pictures: number }
  | { kind: "text" | "note" | "summary"; text: string }
  | { kind: "thinking"; text: string }
  | { kind: "tool"; call: string; name: string; input: unknown }
  | { kind: "result"; call: string; text: string; error: boolean }
);

// ------------------------------------------------------------ steps

export interface Step {
  id: string;
  /** Empty for a thought. */
  name: string;
  input: Record<string, unknown>;
  at: Millis;
  /** `null` while it runs. */
  result: { text: string; error: boolean } | null;
}
export type Row = { id: string; at: Millis } & (
  | { kind: "user"; text: string; pictures: number }
  | { kind: "text" | "note" | "summary"; text: string }
  | { kind: "work"; steps: Step[] }
);

/** Puts results to their calls, and calls that follow each other together. `before` keeps rows that did not change. */
export function rowsOf(items: Item[], before: Row[] = []): Row[] {
  const rows: Row[] = [];
  const open = new Map<string, Step>();
  const seen = new Set<string>();
  for (const i of items) {
    if (seen.has(i.id)) continue;
    seen.add(i.id);
    if (i.kind === "result") {
      const step = open.get(i.call);
      if (step) step.result = { text: i.text, error: i.error };
      continue;
    }
    if (i.kind !== "tool" && i.kind !== "thinking") {
      rows.push(i);
      continue;
    }
    const step: Step =
      i.kind === "tool"
        ? { id: i.id, at: i.at, name: i.name, input: (typeof i.input === "object" && i.input ? i.input : {}) as Record<string, unknown>, result: null }
        : { id: i.id, at: i.at, name: "", input: {}, result: { text: i.text, error: false } };
    if (i.kind === "tool") open.set(i.call, step);
    const last = rows.at(-1);
    if (last?.kind === "work") last.steps.push(step);
    else rows.push({ id: i.id, at: i.at, kind: "work", steps: [step] });
  }
  const old = new Map(before.map((r) => [r.id, r]));
  return rows.map((r) => {
    const was = old.get(r.id);
    return was && same(was, r) ? was : r;
  });
}
function same(a: Row, b: Row): boolean {
  if (a.kind !== b.kind) return false;
  if (a.kind !== "work" || b.kind !== "work") return true;
  return a.steps.length === b.steps.length && a.steps.every((s, i) => s.id === b.steps[i]?.id && !s.result === !b.steps[i]?.result);
}

/** Claude Code puts these where a picture was pasted. */
export const withoutMarks = (s: string) => s.replace(/\[Image #\d+\] ?/g, "").trim();
/** Shorter ones can be a part of another message by chance. */
const LONG = 20;
/** Which of the sent messages this one is. Claude Code joins some that wait, in any order. */
export function arrived(sent: string[], message: string): number[] {
  const bare = (s: string) => withoutMarks(s).replace(/\s+/g, "");
  const texts = sent.map(bare);
  const whole = bare(message);
  let rest = whole;
  const one = texts.indexOf(rest);
  if (one >= 0) return [one];
  const found: number[] = [];
  while (rest) {
    const n = texts.findIndex((t, i) => t && !found.includes(i) && (rest.startsWith(t) || rest.endsWith(t)));
    const t = texts[n];
    // Claude Code may put something around them. Else they would wait here for ever.
    if (!t) return texts.flatMap((s, i) => (s.length >= LONG && whole.includes(s) ? [i] : []));
    found.push(n);
    rest = rest.startsWith(t) ? rest.slice(t.length) : rest.slice(0, -t.length);
  }
  return found;
}

export interface Wait<S> {
  text: string;
  /** As the PC knows it. `null`: it was only sent from here so far. */
  waits: string | null;
  /** The message that was sent from here. `null`: from elsewhere, or before the page was opened. */
  mine: S | null;
}
/** What waits, the oldest first: as the PC tells it, then what is still on its way there. */
export function waiting<S extends { text: string }>(sent: S[], waits: string[] = []): Wait<S>[] {
  const left = [...sent];
  const known = waits.map((w) => {
    const at = left.findIndex((s) => arrived([s.text], w).length);
    const mine = at < 0 ? null : (left.splice(at, 1)[0] ?? null);
    return { text: mine?.text ?? withoutMarks(w), waits: w, mine };
  });
  return [...known, ...left.map((s) => ({ text: s.text, waits: null, mine: s }))];
}

const text = (v: unknown) => (typeof v === "string" ? v : "");
const short = (path: string) => path.split("/").slice(-2).join("/");
/** What a step does, in a word and its object. */
export function stepText(s: Step): [string, string] {
  const i = s.input;
  const file = text(i.file_path ?? i.notebook_path);
  switch (s.name) {
    case "":
      return ["Thought", (s.result?.text ?? "").split("\n")[0] ?? ""];
    case "Bash":
      return ["Run", text(i.description) || text(i.command)];
    case "Read":
      return ["Read", short(file)];
    case "Edit":
    case "MultiEdit":
    case "NotebookEdit":
      return ["Edit", short(file)];
    case "Write":
      return ["Write", short(file)];
    case "Grep":
    case "Glob":
      return ["Find", text(i.pattern)];
    case "Agent":
    case "Task":
      return ["Agent", text(i.description)];
    case "WebSearch":
      return ["Search", text(i.query)];
    case "WebFetch":
      return ["Open", text(i.url)];
    case "Skill":
      return ["Skill", text(i.skill)];
    case "AskUserQuestion":
      return ["Question", text((i.questions as { question?: unknown }[] | undefined)?.[0]?.question)];
    default: {
      const first = Object.values(i).find((v) => typeof v === "string");
      return [s.name.replace(/^mcp__(.+)__/, "$1 · ").replace(/_/g, " "), text(first)];
    }
  }
}
const MANY: [string, (n: number) => string][] = [
  ["Run", (n) => `ran ${n} command${n > 1 ? "s" : ""}`],
  ["Read", (n) => `read ${n} file${n > 1 ? "s" : ""}`],
  ["Edit", (n) => `made ${n} edit${n > 1 ? "s" : ""}`],
  ["Write", (n) => `wrote ${n} file${n > 1 ? "s" : ""}`],
  ["Find", (n) => `searched ${n === 1 ? "once" : `${n} times`}`],
  ["Agent", (n) => `started ${n} agent${n > 1 ? "s" : ""}`],
];
export function workText(steps: Step[]): string {
  const words = steps.map((s) => stepText(s)[0]);
  const parts = MANY.flatMap(([word, say]) => {
    const n = words.filter((w) => w === word).length;
    return n ? [say(n)] : [];
  });
  const known = new Set([...MANY.map(([w]) => w), "Thought"]);
  const others = words.filter((w) => !known.has(w)).length;
  if (others) parts.push(`${parts.length ? "" : "took "}${others} ${parts.length ? "other " : ""}step${others > 1 ? "s" : ""}`);
  const all = parts.join(", ") || "thought about it";
  return all.charAt(0).toUpperCase() + all.slice(1);
}

export interface DiffLine {
  sign: " " | "+" | "-";
  text: string;
}
/** The lines that differ, with what stays the same around them. */
export function diffOf(before: string, after: string): DiffLine[] {
  const a = before === "" ? [] : before.split("\n");
  const b = after === "" ? [] : after.split("\n");
  // Every pair of lines is compared, so a very long change is shown as a whole.
  if (a.length * b.length > 250_000) return [...a.map((t) => ({ sign: "-" as const, text: t })), ...b.map((t) => ({ sign: "+" as const, text: t }))];
  const common = Array.from({ length: a.length + 1 }, () => new Uint32Array(b.length + 1));
  const at = (i: number, j: number) => common[i]?.[j] ?? 0;
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--) (common[i] as Uint32Array)[j] = a[i] === b[j] ? at(i + 1, j + 1) + 1 : Math.max(at(i + 1, j), at(i, j + 1));
  const out: DiffLine[] = [];
  let [i, j] = [0, 0];
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && a[i] === b[j]) {
      out.push({ sign: " ", text: a[i++] ?? "" });
      j++;
    } else if (i < a.length && (j >= b.length || at(i + 1, j) >= at(i, j + 1))) out.push({ sign: "-", text: a[i++] ?? "" });
    else out.push({ sign: "+", text: b[j++] ?? "" });
  }
  return out;
}

// ------------------------------------------------------------ screen

/** A line of Claude's screen without its colours. */
export const plain = (line: string) =>
  // biome-ignore lint/suspicious/noControlCharactersInRegex: escape codes are the point
  line.replace(/\x1b\[[0-9;:?]*[a-zA-Z]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g, "").trimEnd();
/** The numbered answers of a question. */
export function answers(ask: string[]): { key: number; text: string }[] {
  const all = ask.flatMap((l) => {
    const m = /^[\s│]*[❯>↑↓]?\s*([1-9])\.\s+(.+?)[\s│]*$/.exec(plain(l));
    return m?.[1] && m[2] ? [{ key: Number(m[1]), text: m[2] }] : [];
  });
  // Numbered text above the answers starts from 1 as well.
  const start = all.map((a) => a.key).lastIndexOf(1);
  return start < 0 ? [] : all.slice(start).filter((a, i) => a.key === i + 1);
}

/** Built into Claude Code; the PC tells its own commands and skills. */
export const BUILT_IN: Command[] = (
  [
    ["clear", "Start over in the same folder"],
    ["compact", "Shorten the chat to free space"],
    ["context", "What fills the context"],
    ["resume", "Go on with an earlier chat"],
    ["rewind", "Go back to an earlier message"],
    ["branch", "Go on in a copy of this chat"],
    ["rename", "Give this chat a name"],
    ["export", "Save or copy the chat"],
    ["copy", "Copy the last answer"],
    ["model", "Choose the model"],
    ["effort", "How hard Claude thinks"],
    ["fast", "Fast mode on or off"],
    ["plan", "Plan before changing anything"],
    ["permissions", "What Claude may do without asking"],
    ["memory", "Edit the memory files"],
    ["tasks", "What runs in the background"],
    ["agents", "Manage agents"],
    ["skills", "List the skills"],
    ["mcp", "Connected servers"],
    ["plugin", "Manage plugins"],
    ["hooks", "Show the hooks"],
    ["config", "Settings"],
    ["usage", "Limits and use"],
    ["status", "Version, account and model"],
    ["init", "Write a CLAUDE.md for this project"],
    ["add-dir", "Allow another folder"],
    ["reload-plugins", "Use changed plugins now"],
    ["reload-skills", "Find new and changed skills"],
    ["btw", "Ask something aside, without stopping Claude"],
    ["subtask", "Give a subagent a task with all that is known here"],
    ["fork", "Copy this chat into the background and go on here"],
    ["background", "Move this chat to the background"],
    ["batch", "Large change: background agents each open a PR"],
    ["loop", "Repeat a prompt, such as /loop 5m /foo"],
    ["workflows", "Running and finished workflows"],
    ["list-agents", "Agents and other chats to write to"],
    ["diff", "Changes that are not committed"],
    ["code-review", "Look for bugs in the changes or a PR"],
    ["security-review", "Look for security problems in the changes"],
    ["simplify", "Clean up changed code"],
    ["verify", "Try the change and tell if it works"],
    ["run", "Start the app of this project"],
    ["debug", "Log more and look into problems"],
    ["autofix-pr", "Watch this PR and fix what comes up"],
    ["cd", "Go on in another folder"],
    ["advisor", "Let Claude ask a stronger model"],
    ["doctor", "Check the setup"],
    ["skill-doctor", "Skills that are loaded but not used"],
    ["insights", "Report about your chats"],
    ["keybindings", "Edit Claude's own keys"],
    ["statusline", "Set up the status line"],
    ["sandbox", "Settings of the sandbox"],
    ["theme", "Colours in the terminal"],
    ["color", "Colour of this chat in the terminal"],
    ["focus", "Show only prompt, summary and answer"],
    ["tui", "How the terminal is drawn"],
    ["ide", "Connected editors"],
    ["chrome", "Claude in Chrome"],
    ["artifacts", "Pages Claude made"],
    ["teleport", "Go on with a cloud chat here"],
    ["remote-env", "Where cloud agents run"],
    ["install-github-app", "Claude in GitHub Actions"],
    ["changelog", "What is new in Claude Code"],
    ["bug", "Report a problem to Anthropic"],
    ["login", "Sign in"],
    ["logout", "Sign out"],
    ["upgrade", "Change the plan"],
    ["exit", "End this chat"],
    ["help", "Help and all commands"],
  ] as const
).map(([name, about]) => ({ name, about, from: "claude" }));

/** The command that is being typed at the cursor: where its `/` is, and the letters up to the cursor. A path such as `/etc/fstab` is none. */
export function commandAt(text: string, caret: number): { from: number; typed: string } | null {
  const typed = /(?:^|\s)\/([^\s/]*)$/.exec(text.slice(0, caret))?.[1];
  return typed === undefined ? null : { from: caret - typed.length - 1, typed };
}
/** The text with the whole name there, and where the cursor goes. What was written around it stays. */
export function withCommand(text: string, caret: number, name: string): { text: string; at: number } {
  const now = commandAt(text, caret);
  if (!now) return { text, at: caret };
  const rest = text.slice(caret);
  // The cursor was in the middle of this very name.
  const more = /^\S*/.exec(rest)?.[0] ?? "";
  const after = more && name.startsWith(now.typed + more) ? rest.slice(more.length) : rest;
  return { text: `${text.slice(0, now.from)}/${name}${/^\s/.test(after) ? "" : " "}${after}`, at: now.from + name.length + 2 };
}
/** A `/` at the cursor, as a word of its own. */
export function withSlash(text: string, caret: number): { text: string; at: number } {
  if (commandAt(text, caret)) return { text, at: caret };
  const [before, after] = [text.slice(0, caret), text.slice(caret)];
  const start = before + (before && !/\s$/.test(before) ? " /" : "/");
  return { text: start + (/^\S/.test(after) ? " " : "") + after, at: start.length };
}

/** Names that start with the words come first. */
export function matching(all: Command[], typed: string): Command[] {
  const t = typed.toLowerCase();
  const rank = (c: Command) => {
    const name = c.name.toLowerCase();
    return name === t ? -1 : name.startsWith(t) ? 0 : (name.split(/[:-]/) as string[]).some((p) => p.startsWith(t)) ? 1 : name.includes(t) ? 2 : t.length > 2 && c.about.toLowerCase().includes(t) ? 3 : 4;
  };
  return all
    .map((c) => [rank(c), c] as const)
    .filter(([r]) => r < 4)
    .sort((a, b) => a[0] - b[0])
    .map(([, c]) => c);
}
