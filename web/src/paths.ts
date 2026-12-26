// Which words in a message are the path of a file or folder.

/** A name without a folder is only a file with one of these endings: `links.open` is not. */
const ALONE =
  /^(?:[\w@+-][\w.@+-]*\.(?:md|txt|json|jsonc|tsx?|jsx|[cm]?js|css|scss|html?|vue|svelte|py|rs|go|java|kt|cs|cpp|hpp|c|h|rb|php|swift|lua|sh|fish|ps1|toml|ya?ml|xml|sql|csv|lock|conf|ini|service|pdf|png|jpe?g|svg|webp|docx?|xlsx?|pptx?)|Dockerfile|Makefile|LICENSE)$/i;

/** The path in the text of a code mark, without a line number behind it, or `null` when it is something else. */
export function pathOf(code: string): string | null {
  const t = code.trim().replace(/(?::\d+(?:-\d+)?){1,2}$|#L\d+(?:-L?\d+)?$/, "");
  // Patterns, code and addresses of the web.
  if (!t || t.length > 400 || /[\n*?<>|"'`$;{}=\\,:]|\.\.\.|\/\//.test(t)) return null;
  if (/^~?\//.test(t)) {
    // `/clear` is a command of Claude, and what follows ` -` is an option of a program.
    return /^\/[^/.]*$| [-/~&]/.test(t) ? null : t;
  }
  if (/\s/.test(t) || /^[@-]/.test(t) || /^[\d/.-]+$/.test(t)) return null;
  const parts = t.split("/");
  if (parts.length === 1) return ALONE.test(t) ? t : null;
  if (/^[\w-]+\.(?:com|org|net|io|dev)$/i.test(parts[0] ?? "")) return null;
  const last = parts.at(-1) ?? "";
  // `and/or` and `origin/main` are no paths.
  return !last || /\.\w{1,10}$/.test(last) || /^\.{1,2}$/.test(parts[0] ?? "") || parts.length > 2 ? t : null;
}

/** The path a link leads to, without the line behind it. */
export function pathBehind(href: string): string {
  const path = href.replace(/[:#].*$/, "");
  try {
    return decodeURI(path);
  } catch {
    // A name with a bare percent sign.
    return path;
  }
}

/** What a box with code gives to the clipboard: commands without the `$` in front of them. */
export function toCopy(code: string): string {
  const lines = code.split("\n").filter((l) => l.trim());
  return lines.length && lines.every((l) => /^\s*\$ /.test(l)) ? code.replace(/^(\s*)\$ /gm, "$1") : code;
}

/** Folders full of files that nobody wrote. */
const MADE = /(?:^|\/)(?:node_modules|target|dist|build|vendor|__pycache__)\//;
/** The names found below a folder that fit `text`, which may hold folders too: best first. */
export function fitting<E extends { name: string }>(hits: E[], text: string): E[] {
  const want = text.toLowerCase();
  const last = want.slice(want.lastIndexOf("/") + 1);
  const rank = ({ name }: E) => (MADE.test(name) ? 2 : 0) + (name.slice(name.lastIndexOf("/") + 1).toLowerCase().startsWith(last) ? 0 : 1);
  return hits.filter((e) => e.name.toLowerCase().includes(want)).sort((a, b) => rank(a) - rank(b));
}
/** Those that end in the whole path `tail`. Made ones only when there is no other. */
export function endingIn<E extends { name: string }>(hits: E[], tail: string): E[] {
  const all = hits.filter((e) => `/${e.name}`.endsWith(`/${tail}`));
  const own = all.filter((e) => !MADE.test(e.name));
  return own.length ? own : all;
}
