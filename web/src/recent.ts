// The order in which tabs were used, for the tab search.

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
