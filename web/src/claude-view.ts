// Reads what Claude Code draws around its input line, so that the page can show it with its own parts.
// Its layout is not documented: what is not understood is left out or shown as text.

import { answers, type Key, plain, type Screen, type Task } from "./talk";

const columns = (l: string) => l.trim().split(/\s{2,}/);

export interface Working {
  what: string;
  /** Time, tokens and such. */
  facts: string[];
  tasks: { text: string; state: "open" | "now" | "done" }[];
  /** `works`: Claude itself. `waits`: for its background work. `over`: how the last turn ended. */
  state: "works" | "waits" | "over";
}
/** Claude writes notices at the right, such as an update that is ready. */
const isNotice = (l: string) => /^ {12,}\S/.test(l);
export const notices = (work: string[]) => work.map(plain).filter(isNotice).map((l) => l.trim());
export function working(work: string[]): Working | null {
  const [first = "", ...rest] = work.map(plain).filter((l) => !isNotice(l));
  const tasks = rest.flatMap((l): Working["tasks"] => {
    const t = /^[\s⎿]*([☐◻□◼■▪☒☑✔✓])\s+(.+)$/.exec(l);
    if (!t?.[1] || !t[2]) return [];
    return [{ text: t[2], state: "☐◻□".includes(t[1]) ? "open" : "◼■▪".includes(t[1]) ? "now" : "done" }];
  });
  const m = /^\S\s+(.+?…)\s*(?:\((.+)\))?/.exec(first);
  if (m?.[1]) return { what: m[1], facts: (m[2] ?? "").split(" · ").filter((f) => f && !/interrupt/.test(f)), tasks, state: "works" };
  const [what = "", ...facts] = first.replace(/^\S\s+/, "").split(" · ");
  return what ? { what, facts, tasks, state: /^Waiting\b/.test(what) ? "waits" : "over" } : null;
}

export type Mode = "ask" | "edits" | "plan" | "auto" | "all";
const MODES: [RegExp, Mode][] = [
  [/\bplan mode on/, "plan"],
  [/\baccept edits on/, "edits"],
  [/\bauto mode on/, "auto"],
  [/\bbypass permissions on/, "all"],
  [/\bmanual mode on/, "ask"],
];
/** What earlier versions show while Claude asks first, which has no name there. */
const ASKS = /^\s*(\? for shortcuts|esc to interrupt)/;
/** Claude Code writes the keys of its list over the line with the mode while the list has the keyboard. */
const COVERED = /↑\/↓ to select|\benter to view\b/;
const covers = (l: string) => COVERED.test(plain(l)) && !hasMode(l);
const hasMode = (l: string) => MODES.some(([m]) => m.test(plain(l)));
/** Puts back the line that was there before. */
export function uncovered(foot: string[], before: string[]): string[] {
  const line = before.findLast(hasMode);
  return line === undefined ? foot : foot.map((l) => (covers(l) ? line : l));
}

export interface Below {
  /** Not known while something else stands in its place, or a low terminal has no room for it. */
  mode: Mode | null;
  /** Such as `4 background tasks`. */
  background: string[];
  /** The first one is the chat itself. */
  agents: { name: string; what: string; facts: string; here: boolean; label: string }[];
  /** Such as `9 agents`: other chats that Claude Code knows of. */
  elsewhere: string | null;
  /** Agents out of sight before and after these. Claude Code shows five at a time. */
  above: number;
  more: number;
}
/** The user's own status line stands before the mode and is not shown. */
export function below(foot: string[]): Below {
  const lines = foot.map(plain);
  const at = lines.findLastIndex((l) => MODES.some(([m]) => m.test(l)));
  const line = lines[at] ?? "";
  const background = line.split(" · ").flatMap((p) => /^\s*(\d+ (?:background )?(?:shell|task|monitor|agent|workflow|teammate)s?)\s*$/.exec(p)?.[1] ?? []);
  const elsewhere = /← (\d+ agents?)/.exec(line)?.[1] ?? null;
  // The last lines, and only as long as they look like this: a status line may have dots too.
  const agents: Below["agents"] = [];
  const rows = lines.filter((l) => l.trim());
  const more = Number(/^\s*↓ (\d+) more\s*$/.exec(rows.at(-1) ?? "")?.[1] ?? 0);
  if (more) rows.pop();
  let above = 0;
  for (const line of rows.toReversed()) {
    // Behind the first row.
    const l = line.replace(/\s+↑ (\d+) more\s*$/, (_, n) => {
      above = Number(n);
      return "";
    });
    const m = /^\s*(?:❯\s*)?([●⏺◉○◯])\s+(.+)$/.exec(l);
    if (!m?.[2]) break;
    const [name = "", ...more] = columns(m[2]);
    const label = [name, ...more].slice(0, 2).join("  ");
    let facts = more.length > 1 ? (more.pop() ?? "") : "";
    let what = more.join(" ");
    // A long task leaves one space before the time.
    const tight = facts ? null : /^(.*…) ((?:\d+[hms] ?)+(?: · .*)?)$/.exec(what);
    if (tight) [what = "", facts = ""] = tight.slice(1);
    agents.unshift({ name, what, facts, here: !"○◯".includes(m[1] ?? ""), label: tight ? `${name}  ${what}` : label });
  }
  return { mode: MODES.find(([m]) => m.test(line))?.[1] ?? (lines.some((l) => ASKS.test(l)) && !foot.some(covers) ? "ask" : null), background, agents, elsewhere, above, more };
}

export interface Running {
  below: Below;
  tasks: Task[];
  /** Tasks that Claude Code counts and whose names are not known. */
  unnamed: number;
  /** All that runs. */
  count: number;
}
const NONE: Running = { below: below([]), tasks: [], unnamed: 0, count: 0 };
export function runningIn(screen: Screen | null): Running {
  if (!screen) return NONE;
  const b = below(screen.foot);
  if (b.agents.length < 2) b.agents = [];
  const tasks = screen.tasks ?? [];
  const agents = b.agents.length ? b.agents.length - 1 + b.above + b.more : 0;
  // Claude Code counts agents as tasks too, unless it says what they are, such as `2 shells`.
  const told = b.background.reduce((n, t) => n + Math.max(0, Number.parseInt(t, 10) - (/task|agent/.test(t) ? agents : 0)), 0);
  const unnamed = Math.max(0, told - tasks.length);
  return { below: b, tasks, unnamed, count: agents + tasks.length + unnamed };
}

/** Claude's own view of what runs in the background: one command, or all of them with a mark on one. */
export interface TaskView {
  /** The newest first. Without those that have ended. */
  rows: { name: string; at: boolean }[];
  list: boolean;
  /** The one that Stop is for now. `null`: it has ended, or none is marked. */
  at: number | null;
}
export function taskView(ask: string[]): TaskView | null {
  const lines = ask.map((l) => plain(l).trim());
  while (lines.length && !lines.at(-1)) lines.pop();
  while (lines.length && !lines[0]) lines.shift();
  const help = lines.pop() ?? "";
  if (!help.includes("esc to close")) return null;
  const stops = help.includes("x to stop");
  if (lines[0] === "Background" && help.includes("to navigate")) {
    const rows = lines.flatMap((l) => {
      const m = /^(❯)?\s*● (.+?)\s{2,}running$/.exec(l);
      return m?.[2] ? [{ name: m[2], at: !!m[1] }] : [];
    });
    const at = rows.findIndex((r) => r.at);
    return { rows, list: true, at: stops && at >= 0 ? at : null };
  }
  const facts = lines.findIndex((l) => l.startsWith("Status:"));
  const name = facts > 2 && !lines[facts - 1] ? lines.slice(0, facts - 2).join(" ") : "";
  return name ? { rows: [{ name, at: true }], list: false, at: stops ? 0 : null } : null;
}

export interface Question {
  /** Several questions at once. */
  steps: { name: string; done: boolean }[];
  title: string;
  /** What it is about, such as the command. */
  about: string[];
  /** `key` is `null` for a list without numbers, which only arrows move through. */
  choices: { key: number | null; text: string; about: string; checked: boolean | null; at: boolean; own: boolean }[];
  /** Such as `4 more lines`: the window is too low for all of it. */
  more: string | null;
  /** The row below choices with boxes. `Submit` sends a single question, `Next` goes to the next of several. */
  end: { submits: boolean; at: boolean } | null;
}
/** An arrow stands in front of the first or last one in sight when there are more. */
const CHOICE = /^[\s│]*(?:([❯>])|[↑↓])?\s*([1-9])\.\s+(?:\[(.)\]\s*)?(.+?)[\s│]*$/;
const END = /^\s*([❯>])?\s*(Next|Submit)\s*$/;
const KEY = "(?:esc|enter|space|tab|shift\\+tab|ctrl\\+\\S+(?: (?:ctrl\\+)?\\w\\b)?|[↑↓←→/]+)";
/** Help such as `enter to select · esc to cancel`. The page has buttons for that. */
const HINT = new RegExp(`^\\s*${KEY}(?: twice)? to \\w+`, "i");
const HINT_BESIDE = new RegExp(`\\s{2,}${KEY} to .+$`, "i");
/** The user's own words belong into the message box. */
const OWN = /^(Type something|Tell Claude what to change)/;

/** A starting Claude shows other things where a question would stand. */
export const hasAnswers = (ask: string[]) => question(ask).choices.length > 0;

/** The keys that go on from a question with boxes. */
export function onwards(q: Question): Key[] {
  // With a single one the arrow only leads to the last row, and stays there.
  if (q.end?.submits) return ["right", "enter"];
  // With several it goes to the next one, but not from the last row or out of words that are being typed.
  return q.end?.at || q.choices.some((c) => c.own && c.at && c.checked) ? ["enter"] : ["right"];
}

export function question(ask: Screen["ask"]): Question {
  const raw = ask.map(plain);
  // Hints may go on in the next line, up to the end of the screen.
  const help = raw.findLastIndex((l, i) => HINT.test(l) && !raw[i - 1]?.trim());
  const width = Math.max(0, ...raw.map((l) => l.length));
  let more: string | null = null;
  let lines = (help > 0 ? raw.slice(0, help) : raw).flatMap((l) => {
    const m = /^\s*[↑↓] (\d+ more(?: lines?)?)(?: · \+(\d+ more options?))?\s*$/.exec(l);
    if (m?.[1]) more = m[2] ?? m[1];
    if (m || HINT.test(l)) return [];
    // Lines across the screen part what is above and below.
    return [/^[\s─╌]*$/.test(l) ? "" : l.replace(HINT_BESIDE, "")];
  });
  let steps: Question["steps"] = [];
  let top = lines.findIndex((l) => l);
  /** The first empty line from there on. */
  const gap = (from: number) => lines.findIndex((l, i) => i > from && !l);
  // While it plans, the place of the plan stands above.
  if (/^\s*Planning: /.test(lines[top] ?? "") && /^\s*Ask( · |\s{2})/.test(lines[gap(top) + 1] ?? "")) top = gap(top) + 1;
  // Long names go on in the next line.
  const tabs = columns(lines.slice(top, Math.max(top + 1, gap(top))).join("  ").replace(/[←→]/g, " "));
  if (tabs.length > 1 && /^(✔\s*)?Submit$/.test(tabs.at(-1) ?? "")) {
    steps = tabs.filter((t) => t !== "Ask").map((t) => ({ name: t.replace(/[✔☒☐]/g, "").trim(), done: /[✔☒]/.test(t) }));
    lines = lines.slice(Math.max(top + 1, gap(top)));
  } else if (/^\s*Ask · /.test(lines[top] ?? "")) lines = lines.slice(top + 1);

  /** The line was full, so what follows is the rest of it. */
  const full = (before: string, next: string) => before.length + 1 + (next.trim().split(" ")[0]?.length ?? 0) > width - 2;
  const known = answers(lines.map((l) => l.replace(/\[.\]\s*/, "")));
  // Numbered text above the answers starts from 1 as well.
  let start = known.length ? lines.findLastIndex((l) => CHOICE.exec(l)?.[2] === "1") : lines.length;
  const choices: Question["choices"] = [];
  let before = "";
  let inAbout = false;
  for (const l of lines.slice(start)) {
    const m = CHOICE.exec(l);
    const last = choices.at(-1);
    if (m?.[4] && Number(m[2]) === choices.length + 1) {
      const [text = "", about = ""] = m[4].split(/\s{2,}| · (.*)/).filter(Boolean);
      choices.push({ key: Number(m[2]), text, about, checked: m[3] === undefined ? null : m[3] !== " ", at: !!m[1], own: OWN.test(m[4]) });
      inAbout = !!about;
    } else if (!l) before = "";
    else if (last && before && !END.test(l) && !/^\s*▸/.test(l)) {
      if (inAbout || !full(before, l)) {
        last.about = `${last.about} ${l.trim()}`.trim();
        inAbout = true;
      } else {
        const [text = "", about = ""] = l.trim().split(/ · (.*)/);
        last.text += ` ${text}`;
        last.about = about;
        inAbout = !!about;
      }
    }
    before = l;
  }
  if (!choices.length && !lines.some((l) => l.includes("⌕"))) {
    const at = lines.findLastIndex((l) => /^\s*❯ +\S/.test(l));
    const column = (l = "") => /^[\s❯]*/.exec(l)?.[0].length;
    let [a, b] = [at, at];
    while (a > 0 && lines[a - 1]) a--;
    while (b + 1 < lines.length && lines[b + 1]) b++;
    const all = lines.slice(a, b + 1);
    if (at >= 0 && all.length > 1 && all.length < 10 && all.every((l) => column(l) === column(lines[at]))) {
      start = a;
      choices.push(...all.map((l, i) => ({ key: null, text: l.replace(/^[\s❯]*/, ""), about: "", checked: null, at: a + i === at, own: false })));
    }
  }

  const row = choices.some((c) => c.checked !== null) ? END.exec(lines.findLast((l) => END.test(l)) ?? "") : null;
  const above = lines.slice(0, start).map((l) => l.replace(/^\s*│ ?/, ""));
  let end = above.findLastIndex((l) => l.trim().endsWith("?"));
  if (end < 0 || !choices.length) end = above.findIndex((l) => l.trim());
  let from = end;
  while (from > 0 && above[from - 1]?.trim() && above[end]?.trim().endsWith("?")) from--;
  const about = [...above.slice(0, Math.max(0, from)), ...above.slice(end + 1)].filter((l, i, all) => l.trim() || all[i - 1]?.trim());
  while (about.length && !about.at(-1)?.trim()) about.pop();
  while (about.length && !about[0]?.trim()) about.shift();
  return { steps, title: above.slice(Math.max(0, from), end + 1).map((l) => l.trim()).join(" "), about, choices, more, end: row && { submits: row[2] === "Submit", at: !!row[1] } };
}
