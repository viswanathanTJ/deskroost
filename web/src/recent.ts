// The order in which tabs were used, for the tab search, and finding chats by name.

/** `list` with `id` at the front. */
export const visited = (list: string[], id: string): string[] => (list[0] === id ? list : [id, ...list.filter((x) => x !== id)].slice(0, 50));

/** Last used first, then the others as they stand. The one in view comes last: nobody searches for it. */
export function inOrder<T extends { id: string }>(tabs: T[], used: string[], here: string | null): T[] {
  const at = (t: T) => (t.id === here ? Infinity : used.includes(t.id) ? used.indexOf(t.id) : used.length);
  return [...tabs].sort((a, b) => (at(a) === at(b) ? 0 : at(a) - at(b)));
}

/** Every word of `query` occurs. */
export function matches(text: string, query: string): boolean {
  const all = text.toLowerCase();
  return query.toLowerCase().split(/\s+/).every((w) => all.includes(w));
}

/** Chats with every word of `query` in their name. Those that begin with it come first. */
export function named<T extends { title: string }>(chats: T[], query: string): T[] {
  const start = query.trim().toLowerCase();
  if (!start) return [];
  const found = chats.filter((c) => matches(c.title, start));
  const first = (c: T) => c.title.toLowerCase().startsWith(start);
  return [...found.filter(first), ...found.filter((c) => !first(c))];
}

/** What to show for a text. `c:` in front asks for chats alone, and then those without a name come too, last. */
export function chatsFor<T extends { title: string; unnamed?: boolean }>(chats: T[], text: string): { only: boolean; found: T[]; more: number } {
  const only = /^\s*c:/i.test(text);
  const query = only ? text.replace(/^\s*c:/i, "").trim() : text;
  const all = only && !query ? chats : named(chats, query);
  const own = all.filter((c) => !c.unnamed);
  const found = only ? [...own, ...all.filter((c) => c.unnamed)].slice(0, 100) : own.slice(0, 3);
  return { only, found, more: all.length - found.length };
}

/** Recent folders with every word in their path. `near`: a word is in the name of the folder itself, and not only of one above it. */
export function foldersFor<T extends { path: string }>(folders: T[], text: string): { near: T[]; far: T[] } {
  const words = text.toLowerCase().split(/\s+/).filter(Boolean);
  const all = folders.filter((f) => words.every((w) => f.path.toLowerCase().includes(w)));
  const isNear = (f: T) => words.some((w) => f.path.toLowerCase().slice(f.path.lastIndexOf("/") + 1).includes(w));
  const near = words.length ? all.filter(isNear) : all;
  return near.length ? { near, far: all.filter((f) => !near.includes(f)) } : { near: all, far: [] };
}
