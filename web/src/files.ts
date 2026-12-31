// Mirror of crates/proto/src/files.rs, and what the screens need to handle its paths.

export type OnClash = "ask" | "replace" | "keep_both" | "skip";
export type Req =
  | { do: "state" }
  | { do: "places" }
  | { do: "list"; folder: string | null }
  | { do: "more"; id: number; from: number }
  | { do: "measure"; paths: string[] }
  | { do: "search"; folder: string; text: string; hidden: boolean }
  | { do: "found"; id: number; from: number }
  | { do: "stop_search"; id: number }
  | { do: "new_folder"; folder: string; name: string }
  | { do: "rename"; path: string; name: string }
  | { do: "copy" | "move"; paths: string[]; to: string }
  | { do: "delete"; paths: string[]; permanent: boolean }
  | { do: "answer"; job: number; clash: OnClash; all: boolean }
  | { do: "cancel"; job: number }
  | { do: "upload"; folder: string; name: string; size: number }
  | { do: "finish"; id: number; clash: OnClash }
  | { do: "stop_upload"; id: number };
/** `open`, `read` and `write` are only sent by the hub, for downloads and uploads. */
export interface Answers {
  state: State;
  done: undefined;
  id: number;
  path: string;
  places: Places;
  folder: Folder;
  more: Entry[];
  sizes: Sizes;
  found: Found;
  upload: { id: number; exists: boolean };
  exists: undefined;
}
export type Reply = { [K in keyof Answers]: Answers[K] extends undefined ? { is: K } : { is: K; data: Answers[K] } }[keyof Answers];

export interface Places {
  home: string;
  trash: string[];
}
export interface Folder {
  path: string;
  id: number;
  total: number;
  cut: boolean;
  writable: boolean;
  trash: boolean;
  entries: Entry[];
}
export interface Entry {
  name: string;
  kind: "folder" | "file" | "broken" | "other";
  size: number;
  modified: number;
  link?: string;
  writable: boolean;
}
export interface Sizes {
  each: (number | null)[];
  complete: boolean;
}
export interface Found {
  hits: Entry[];
  looked_at: number;
  done: boolean;
  cut: boolean;
}
export interface State {
  jobs: Job[];
}
export interface Job {
  id: number;
  kind: "copy" | "move" | "trash" | "delete";
  first: string;
  items: number;
  from: string;
  to: string | null;
  bytes: boolean;
  done: number;
  total: number | null;
  status:
    | { is: "counting" | "running" | "done" | "cancelled" }
    | { is: "asking"; name: string; folder: boolean; only_beside: boolean };
  problems: string[];
  failed: number;
}

// ------------------------------------------------------------ paths

/**
 * A path or name as people read it. Bytes that are not text come as NUL and two hex digits.
 * Characters that move or hide the ones around them would let a name pose as another one.
 */
export const shown = (path: string) =>
  path.replace(/\0[0-9a-f]{2}|[\x01-\x1f\x7f-\x9f\u200e\u200f\u2028-\u202e\u2066-\u2069]/g, "\ufffd");
export const join = (folder: string, name: string) => (folder === "/" ? `/${name}` : `${folder}/${name}`);
export const parentOf = (path: string) => path.slice(0, path.lastIndexOf("/")) || "/";
export const nameOf = (path: string) => path.slice(path.lastIndexOf("/") + 1);
/** Without `.`, `..` and slashes that say nothing. */
export function tidy(path: string): string {
  const parts: string[] = [];
  for (const p of path.split("/")) {
    if (p === "..") parts.pop();
    else if (p && p !== ".") parts.push(p);
  }
  return `/${parts.join("/")}`;
}
/** The path in a typed or pasted text, or `null` when it is only a name. `~` is the home folder, and others start in `folder`. */
export function pathIn(text: string, folder: string, home: string | null): string | null {
  const t = text.trim().replace(/^(["'])(.*)\1$/, "$2");
  if (/^file:\/\/\//i.test(t)) {
    try {
      return tidy(decodeURIComponent(t.slice(7)));
    } catch {
      return tidy(t.slice(7));
    }
  }
  if (/^~(\/|$)/.test(t)) return home && tidy(home + t.slice(1));
  return t.includes("/") ? tidy(t.startsWith("/") ? t : `${folder}/${t}`) : null;
}
export const isIn = (path: string, folder: string) =>
  path === folder || path.startsWith(folder === "/" ? "/" : `${folder}/`);
export const isHidden = (name: string) => nameOf(name).startsWith(".");
/** Without the ending, which a rename usually keeps. */
export function stemLength(name: string, folder: boolean): number {
  const dot = folder ? -1 : name.lastIndexOf(".");
  return dot > 0 ? dot : name.length;
}

/** From the top: `Home` or `/`, then each folder. */
export function crumbs(path: string, home: string | null): { name: string; path: string }[] {
  const top = home && isIn(path, home) ? { name: "Home", path: home } : { name: "/", path: "/" };
  const all = [top];
  for (const part of path.slice(top.path.length).split("/").filter(Boolean)) {
    all.push({ name: shown(part), path: join(all.at(-1)?.path ?? "/", part) });
  }
  return all;
}

// ------------------------------------------------------------ order

export type SortKey = "name" | "size" | "modified";
export interface Sort {
  key: SortKey;
  down: boolean;
}
const names = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
/** Folders first, except by time. */
export function sorted(entries: Entry[], { key, down }: Sort): Entry[] {
  const way = down ? -1 : 1;
  const group = (e: Entry) => (e.kind === "folder" ? 0 : 1);
  return [...entries].sort(
    (a, b) =>
      (key === "modified" ? 0 : group(a) - group(b)) ||
      (key === "name" ? 0 : (a[key] - b[key]) * way) ||
      names.compare(a.name, b.name) * (key === "name" ? way : 1),
  );
}

const time = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" });
const day = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short", year: "numeric" });
export function when(ms: number): string {
  const d = new Date(ms);
  return d.toDateString() === new Date().toDateString() ? `today ${time.format(d)}` : day.format(d);
}

/** `~/a/b` as a real path, split at the last slash: the folder to list and the start of a name in it. */
export function typedPath(text: string, home: string): { folder: string; start: string } | null {
  if (!/^(\/|~$|~\/)/.test(text)) return null;
  const full = text === "~" ? `${home}/` : text.replace(/^~/, home);
  const cut = full.lastIndexOf("/");
  return { folder: full.slice(0, cut).replace(/\/+/g, "/").replace(/\/$/, "") || "/", start: full.slice(cut + 1) };
}

export const items = (n: number) => `${n.toLocaleString("en")} ${n === 1 ? "item" : "items"}`;

/** Text that comes along, as from a word processor, is what was meant. */
export function picturesIn(data: DataTransfer | null): File[] {
  if (!data || data.types.includes("text/plain")) return [];
  return [...data.files].filter((f) => f.type.startsWith("image/"));
}
