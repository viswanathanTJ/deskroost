// The files that are open beside a chat. Every chat keeps its own until the page closes.

import { getState, setState } from "./state";
import { toast } from "./ui";

export interface Docs {
  paths: string[];
  at: number;
  /** Hidden for now, but not closed. */
  hidden: boolean;
  /** Over the messages. */
  large: boolean;
  /** Paths that show the whole file and not what changed in it, and the other way round. */
  as: Record<string, "file" | "changes">;
}
export const NONE: Docs = { paths: [], at: 0, hidden: false, large: false, as: {} };

export function opened(d: Docs, path: string, as?: "file" | "changes"): Docs {
  const at = d.paths.indexOf(path);
  const paths = at < 0 ? [...d.paths, path] : d.paths;
  return { ...d, paths, at: at < 0 ? paths.length - 1 : at, hidden: false, as: as ? { ...d.as, [path]: as } : d.as };
}
/** The one after it is shown then, or the last. */
export function closed(d: Docs, path: string): Docs {
  const i = d.paths.indexOf(path);
  if (i < 0) return d;
  const paths = d.paths.filter((p) => p !== path);
  const at = Math.max(0, Math.min(paths.length - 1, i < d.at ? d.at - 1 : d.at));
  return { ...d, paths, at, large: d.large && paths.length > 0 };
}
export const stepped = (d: Docs, by: number): Docs => (d.paths.length ? { ...d, at: (d.at + by + d.paths.length) % d.paths.length, hidden: false } : d);

const keyNow = () => `${getState().pc} ${getState().chat}`;
export const docsNow = () => getState().docs[keyNow()] ?? NONE;
function change(by: (d: Docs) => Docs) {
  const s = getState();
  setState({ docs: { ...s.docs, [keyNow()]: by(docsNow()) } });
}
/** Says so when nothing is open. */
const withOne = (by: (d: Docs, path: string) => Docs) => {
  const d = docsNow();
  const path = d.paths[d.at];
  if (path === undefined) toast("No file is open beside this chat");
  else change(() => by(d, path));
};
export const openDoc = (path: string, as?: "file" | "changes") => change((d) => opened(d, path, as));
export const closeDoc = (path?: string) => withOne((d, now) => closed(d, path ?? now));
export const stepDoc = (by: number) => withOne((d) => stepped(d, by));
/** Without a word when nothing is open. */
export const hideDoc = () => change((d) => ({ ...d, hidden: true }));
export const toggleDoc = () => withOne((d) => ({ ...d, hidden: !d.hidden }));
/** Between the whole file and what changed in it. */
export const flipDoc = () => withOne((d, path) => opened(d, path, d.as[path] === "file" ? "changes" : "file"));
export const growDoc = () => withOne((d) => ({ ...d, hidden: false, large: !d.large }));

/** Puts the path into the message box, as Claude Code expects it. */
export function mention(path: string, cwd: string): boolean {
  const text = path.startsWith(`${cwd}/`) ? path.slice(cwd.length + 1) : path;
  if (/[\0\s]/.test(text)) {
    toast("Claude cannot take a path with spaces or unreadable letters this way");
    return false;
  }
  dispatchEvent(new CustomEvent("deskroost-mention", { detail: `@${text} ` }));
  return true;
}
