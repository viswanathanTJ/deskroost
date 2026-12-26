// Markdown as page elements. HTML inside it is never put on the page: only its text is shown.

import { Fragment, type MouseEvent, type ReactNode } from "react";
import { inTab } from "../../new-tab";

export interface Links {
  /** The address of a picture, or `null` when it may not be loaded. */
  picture(src: string): string | null;
  /** Follows a link to another file. */
  open(href: string, tab: boolean): void;
  /** What a press on this code does, when it is a path. */
  path?(code: string): ((tab: boolean) => void) | null;
  /** The address of such a file, for the menu of the browser. */
  address?(to: string): string;
  /** Puts something around a box of code. */
  box?(text: string, box: ReactNode): ReactNode;
}

const ITEM = /^( *)([-*+]|\d{1,9}[.)])(?: +|$)/;
const RULE = /^ {0,3}([-*_])( *\1){2,} *$/;
const HEADING = /^ {0,3}(#{1,6})(?: +(.*?))?(?: +#+)? *$/;
const FENCE = /^ {0,3}(`{3,}|~{3,}) *([^`]*)$/;
const COLUMNS = /^ *\|? *:?-+:? *(\| *:?-+:? *)*\|? *$/;
const DEFINED = /^ {0,3}\[([^\]]+)\]: *<?([^\s>]+)>?/;
const indent = (s: string) => s.length - s.trimStart().length;

export function Markdown({ text, links }: { text: string; links: Links }) {
  const lines = text.replace(/\r\n?/g, "\n").replace(/\t/g, "    ").split("\n");
  const defined = new Map<string, string>();
  let fence = "";
  const rest = lines.filter((l) => {
    const f = FENCE.exec(l)?.[1];
    if (f && (!fence || l.trim().startsWith(fence))) fence = fence ? "" : f;
    const d = fence ? null : DEFINED.exec(l);
    if (d?.[1] && d[2]) defined.set(d[1].toLowerCase(), d[2]);
    return !d;
  });
  const used = new Map<string, number>();
  const id = (words: string) => {
    const slug = words.toLowerCase().replace(/[^\p{L}\p{N}\s_-]/gu, "").trim().replace(/\s/g, "-");
    const n = used.get(slug) ?? 0;
    used.set(slug, n + 1);
    return `md-${slug}${n ? `-${n}` : ""}`;
  };
  const say = (s: string) => inline(s, links, defined);
  const boxed = (text: string, box: ReactNode) => links.box?.(text, box) ?? box;

  function blocks(lines: string[], top = false): ReactNode[] {
    const out: ReactNode[] = [];
    const add = (node: ReactNode) => out.push(<Fragment key={out.length}>{node}</Fragment>);
    let i = 0;
    if (top && lines[0] === "---") {
      const end = lines.indexOf("---", 1);
      if (end > 0) {
        add(<pre>{lines.slice(1, end).join("\n")}</pre>);
        i = end + 1;
      }
    }
    while (i < lines.length) {
      const line = lines[i] ?? "";
      if (!line.trim()) {
        i++;
        continue;
      }
      const fence = FENCE.exec(line);
      if (fence?.[1]) {
        const close = new RegExp(`^ {0,3}\\${fence[1][0]}{${fence[1].length},} *$`);
        const from = ++i;
        while (i < lines.length && !close.test(lines[i] ?? "")) i++;
        const cut = indent(line);
        const code = lines.slice(from, i++).map((l) => l.slice(Math.min(cut, indent(l)))).join("\n");
        add(boxed(code, <pre><code>{code}</code></pre>));
        continue;
      }
      const heading = HEADING.exec(line);
      if (heading?.[1]) {
        add(title(heading[1].length, heading[2] ?? ""));
        i++;
        continue;
      }
      if (RULE.test(line)) {
        add(<hr />);
        i++;
        continue;
      }
      if (/^ {0,3}>/.test(line)) {
        const inner: string[] = [];
        while (i < lines.length && lines[i]?.trim() && (/^ {0,3}>/.test(lines[i] ?? "") || !starts(lines[i] ?? ""))) inner.push((lines[i++] ?? "").replace(/^ {0,3}> ?/, ""));
        add(<blockquote>{blocks(inner)}</blockquote>);
        continue;
      }
      if (ITEM.test(line)) {
        i = list(lines, i, add);
        continue;
      }
      if (/^ {4}/.test(line)) {
        const from = i;
        while (i < lines.length && (/^ {4}/.test(lines[i] ?? "") || !lines[i]?.trim())) i++;
        const code = lines.slice(from, i).map((l) => l.slice(4)).join("\n").trimEnd();
        add(boxed(code, <pre>{code}</pre>));
        continue;
      }
      if (line.includes("|") && lines[i + 1]?.includes("-") && COLUMNS.test(lines[i + 1] ?? "")) {
        const side = cells(lines[i + 1] ?? "").map((c) => (/^:-+:$/.test(c) ? "center" : c.endsWith(":") ? "right" : undefined));
        const head = cells(line);
        const rows: string[][] = [];
        for (i += 2; i < lines.length && lines[i]?.trim() && lines[i]?.includes("|"); i++) rows.push(cells(lines[i] ?? ""));
        add(
          <div className="mdtable">
            <table>
              <thead>
                <tr>{head.map((c, n) => <th key={n} style={{ textAlign: side[n] }}>{say(c)}</th>)}</tr>
              </thead>
              <tbody>{rows.map((r, k) => <tr key={k}>{head.map((_, n) => <td key={n} style={{ textAlign: side[n] }}>{say(r[n] ?? "")}</td>)}</tr>)}</tbody>
            </table>
          </div>,
        );
        continue;
      }
      if (line.trimStart().startsWith("<!--")) {
        while (i < lines.length && !lines[i]?.includes("-->")) i++;
        i++;
        continue;
      }
      const from = i++;
      let under = "";
      while (i < lines.length && lines[i]?.trim()) {
        under = /^ {0,3}(=+|-+) *$/.exec(lines[i] ?? "")?.[1]?.[0] ?? "";
        if (under || starts(lines[i] ?? "")) break;
        i++;
      }
      const words = lines.slice(from, i).map((l) => l.trimStart()).join("\n");
      if (under) i++;
      add(under ? title(under === "=" ? 1 : 2, words) : <p>{say(words)}</p>);
    }
    return out;
  }

  function title(level: number, words: string) {
    const H = `h${level}` as "h1";
    return <H id={id(words.replace(/\]\([^)]*\)/g, ""))}>{say(words)}</H>;
  }

  function list(lines: string[], from: number, add: (n: ReactNode) => void): number {
    const first = ITEM.exec(lines[from] ?? "");
    const mark = first?.[2] ?? "-";
    const ordered = /\d/.test(mark);
    const own = first?.[1]?.length ?? 0;
    const all: string[][] = [];
    let loose = false;
    let i = from;
    while (i < lines.length) {
      const m = ITEM.exec(lines[i] ?? "");
      if (!m || RULE.test(lines[i] ?? "") || m[2]?.at(-1) !== mark.at(-1) || (m[1]?.length ?? 0) > own + 3 || (m[1]?.length ?? 0) < own) break;
      const wide = m[0].length;
      const item = [(lines[i++] ?? "").slice(wide)];
      while (i < lines.length) {
        const l = lines[i] ?? "";
        if (!l.trim()) {
          // A blank line belongs to the item when more of it follows.
          const next = lines.slice(i).findIndex((x) => x.trim());
          const after = lines[i + next] ?? "";
          if (next < 0 || indent(after) < Math.min(wide, own + 2)) break;
          item.push("");
          loose = true;
        } else if (indent(l) >= Math.min(wide, own + 2)) item.push(l.slice(Math.min(wide, indent(l))));
        else if (starts(l) || !item.at(-1)?.trim()) break;
        else item.push(l.trimStart());
        i++;
      }
      all.push(item);
      const next = lines.slice(i).findIndex((x) => x.trim());
      if (next > 0 && ITEM.test(lines[i + next] ?? "")) {
        loose = true;
        i += next;
      }
    }
    const rows = all.map((item, n) => {
      const task = /^\[([ xX])\] +/.exec(item[0] ?? "");
      if (task) item[0] = item[0]?.slice(task[0].length) ?? "";
      // The words of a tight item stand without a paragraph around them.
      let words = 0;
      while (!loose && words < item.length && item[words]?.trim() && !starts(item[words] ?? "")) words++;
      return (
        <li key={n} className={task ? "mdtask" : undefined}>
          {task && <input type="checkbox" checked={task[1] !== " "} readOnly disabled />}
          {words > 0 && say(item.slice(0, words).join("\n"))}
          {blocks(item.slice(words))}
        </li>
      );
    });
    add(ordered ? <ol start={Number.parseInt(mark, 10)}>{rows}</ol> : <ul>{rows}</ul>);
    return i;
  }

  return <article className="md">{blocks(rest, true)}</article>;
}

/** Whether a line ends the paragraph before it. */
const starts = (l: string) => HEADING.test(l) || FENCE.test(l) || RULE.test(l) || ITEM.test(l) || /^ {0,3}>/.test(l);
const cells = (row: string) =>
  row
    .trim()
    .replace(/^\||(?<!\\)\|$/g, "")
    .split(/(?<!\\)\|/)
    .map((c) => c.trim().replace(/\\\|/g, "|"));

const INLINE = new RegExp(
  [
    "(?<tick>`+)(?<code>[^`]|[^`][\\s\\S]*?[^`])\\k<tick>(?!`)",
    "\\\\(?<plain>[!-/:-@[-`{-~])",
    "!\\[(?<alt>[^\\]]*)\\]\\( *<?(?<src>[^\\s)>]+)>?[^)]*\\)",
    "\\[(?<label>(?:!\\[[^\\]]*\\]\\([^)]*\\)|`[^`]*`|[^\\[\\]])+)\\](?:\\( *<?(?<href>[^\\s)>]+)>?[^)]*\\)|\\[(?<ref>[^\\]]*)\\])",
    "<(?<auto>https?://[^>\\s]+)>",
    "(?<bare>https?://[^\\s<>()]*[^\\s<>().,;:!?'\"*_])",
    "\\*\\*(?<bold>[^\\s*](?:[\\s\\S]*?[^\\s])??)\\*\\*",
    "(?<![\\p{L}\\p{N}_])__(?<bold2>[^\\s_](?:[\\s\\S]*?[^\\s])??)__(?![\\p{L}\\p{N}])",
    "\\*(?<it>[^\\s*](?:[^*]*[^\\s*])?)\\*",
    "(?<![\\p{L}\\p{N}_])_(?<it2>[^\\s_](?:[^_]*[^\\s_])?)_(?![\\p{L}\\p{N}])",
    "~~(?<gone>[^~]+)~~",
    "(?<br><br */?>| {2,}\\n|\\\\\\n)",
    "<img\\b(?<img>[^>]*)>",
    "(?<tag><!--[\\s\\S]*?-->|</?[a-zA-Z][^<>]*>)",
  ].join("|"),
  "gu",
);
const ENTITY: Record<string, string> = { amp: "&", lt: "<", gt: ">", quot: '"', nbsp: "\u00a0", copy: "©", mdash: "—", ndash: "–", hellip: "…" };
const plain = (s: string) => s.replace(/&(\w+);/g, (all, name: string) => ENTITY[name] ?? all);

/** With Ctrl, Cmd or the middle button in a new tab, as everywhere else. */
const follow = (go: (tab: boolean) => void) => ({
  onClick: (e: MouseEvent) => {
    e.preventDefault();
    go(e.ctrlKey || e.metaKey || e.shiftKey);
  },
  onAuxClick: (e: MouseEvent) => {
    if (e.button !== 1) return;
    e.preventDefault();
    go(true);
  },
});

function inline(text: string, links: Links, defined: Map<string, string>): ReactNode[] {
  const out: ReactNode[] = [];
  const say = (s: string) => inline(s, links, defined);
  const link = (href: string, words: ReactNode, n: number) => {
    if (/^(https?|mailto):/i.test(href)) {
      return (
        <a key={n} href={href} target="_blank" rel="noopener noreferrer" onClick={inTab}>
          {words}
        </a>
      );
    }
    // Any other scheme, such as `javascript:`, stays text.
    if (/^[a-z][a-z0-9+.-]*:|^\/\//i.test(href)) return <Fragment key={n}>{words}</Fragment>;
    return (
      <a key={n} href={links.address?.(href) ?? href} {...follow((tab) => links.open(href, tab))}>
        {words}
      </a>
    );
  };
  const picture = (src: string, alt: string, width: string | undefined, n: number) => {
    const from = links.picture(src);
    return from ? <img key={n} src={from} alt={alt} width={width} loading="lazy" /> : link(src, alt || "picture", n);
  };
  let at = 0;
  for (const m of text.matchAll(INLINE)) {
    const g = m.groups ?? {};
    const n = m.index + 1;
    if (m.index > at) out.push(plain(text.slice(at, m.index)));
    at = m.index + m[0].length;
    const attribute = (name: string) => new RegExp(`\\b${name} *= *["']?([^"'\\s>]+(?:[^"'>]*(?=["']))?)`, "i").exec(g.img ?? "")?.[1];
    const to = g.href ?? (g.ref === undefined ? undefined : defined.get((g.ref || g.label || "").toLowerCase()));
    if (g.code !== undefined) {
      const code = g.code.replace(/\n/g, " ").replace(/^ (.*\S.*) $/, "$1");
      const go = links.path?.(code);
      const shown = <code key={n}>{code}</code>;
      out.push(go ? <a key={n} className="mdpath" href={links.address?.(code) ?? code} title="Open (with Ctrl in a new tab)" {...follow(go)}>{shown}</a> : shown);
    }
    else if (g.plain) out.push(g.plain);
    else if (g.src) out.push(picture(g.src, g.alt ?? "", undefined, n));
    else if (g.label) out.push(to ? link(to, inline(g.label, { ...links, path: () => null }, defined), n) : m[0]);
    else if (g.auto ?? g.bare) out.push(link(g.auto ?? g.bare ?? "", g.auto ?? g.bare, n));
    else if (g.bold ?? g.bold2) out.push(<strong key={n}>{say(g.bold ?? g.bold2 ?? "")}</strong>);
    else if (g.it ?? g.it2) out.push(<em key={n}>{say(g.it ?? g.it2 ?? "")}</em>);
    else if (g.gone) out.push(<del key={n}>{say(g.gone)}</del>);
    else if (g.br) out.push(<br key={n} />);
    else if (g.img !== undefined) {
      const src = attribute("src");
      if (src) out.push(picture(src, attribute("alt") ?? "", attribute("width"), n));
    }
  }
  if (at < text.length) out.push(plain(text.slice(at)));
  return out;
}
