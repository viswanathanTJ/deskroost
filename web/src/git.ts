// Mirror of crates/proto/src/git.rs, and what the screens need to show it.

export type Req = { do: "state"; folder: string } | { do: "diff"; folder: string; path: string; from: string | null };
export type Reply = { is: "state"; data: State } | { is: "none" | "missing" } | { is: "diff"; data: Diff };
export interface State {
  root: string;
  branch: string | null;
  ahead: number;
  behind: number;
  commits: boolean;
  changes: Change[];
  cut: boolean;
}
export type What = "changed" | "added" | "deleted" | "renamed" | "new" | "conflict";
export interface Change {
  path: string;
  what: What;
  from: string | null;
  staged: boolean;
  added: number | null;
  removed: number | null;
  /** A repository of its own. git names only the folder. */
  folder?: boolean;
}
export interface Diff {
  text: string;
  binary: boolean;
  cut: boolean;
}
export const MARK: Record<What, { letter: string; name: string; colour: string }> = {
  changed: { letter: "M", name: "changed", colour: "c-amber" },
  added: { letter: "A", name: "added", colour: "c-green" },
  deleted: { letter: "D", name: "deleted", colour: "c-red" },
  renamed: { letter: "R", name: "renamed", colour: "c-blue" },
  new: { letter: "N", name: "new", colour: "c-green" },
  conflict: { letter: "!", name: "in conflict", colour: "c-red" },
};

export interface Line {
  kind: "add" | "del" | "same" | "part";
  /** Line numbers before and now. */
  old: number | null;
  now: number | null;
  text: string;
}
/** What `git diff` writes for one file. Everything before the first part only repeats names. */
export function linesOf(diff: string): Line[] {
  const out: Line[] = [];
  let old = 0;
  let now = 0;
  // Lines of the part that are still to come. A removed line `-- a` looks like a heading.
  let left = 0;
  let right = 0;
  const all = diff.split("\n");
  // Every line ends with a line break, so after the last one there is none.
  if (all.at(-1) === "") all.pop();
  for (const l of all) {
    const text = l.slice(1);
    if (left > 0 || right > 0) {
      if (l[0] === "+") {
        out.push({ kind: "add", old: null, now: now++, text });
        right--;
      } else if (l[0] === "-") {
        out.push({ kind: "del", old: old++, now: null, text });
        left--;
      } else if (l[0] !== "\\") {
        out.push({ kind: "same", old: old++, now: now++, text });
        left--;
        right--;
      }
      continue;
    }
    const part = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@ ?(.*)$/.exec(l);
    if (!part) continue;
    [old, now] = [Number(part[1]), Number(part[3])];
    [left, right] = [Number(part[2] ?? 1), Number(part[4] ?? 1)];
    out.push({ kind: "part", old: null, now: null, text: part[5] ?? "" });
  }
  return out;
}
