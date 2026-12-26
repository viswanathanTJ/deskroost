import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import { Markdown } from "./Markdown";
import { kindOf, resolve } from "./preview";

const links = { picture: (s: string) => (s.includes(":") ? null : `/raw/${s}`), open: () => {} };
const html = (text: string) => renderToStaticMarkup(<Markdown text={text} links={links} />).replace(/^<article class="md">|<\/article>$/g, "");

test("blocks", () => {
  expect(html("# A *b*\n\ntext\nmore\n\n---\n")).toBe('<h1 id="md-a-b">A <em>b</em></h1><p>text\nmore</p><hr/>');
  expect(html("Title\n===\n> q\n> - a")).toBe('<h1 id="md-title">Title</h1><blockquote><p>q</p><ul><li>a</li></ul></blockquote>');
  expect(html("```js\na < b\n\n# no\n```\nend")).toBe("<pre><code>a &lt; b\n\n# no</code></pre><p>end</p>");
  expect(html("| a | b |\n|---|--:|\n| 1 | `x\\|y` |")).toContain('<td style="text-align:right"><code>x|y</code></td>');
});
test("lists", () => {
  expect(html("- a\n  - b\n  - c\n- d")).toBe("<ul><li>a<ul><li>b</li><li>c</li></ul></li><li>d</li></ul>");
  expect(html("3. a\n4. b\n\ntext")).toBe('<ol start="3"><li>a</li><li>b</li></ol><p>text</p>');
  expect(html("- [x] done\n- [ ] open")).toContain('<li class="mdtask"><input type="checkbox" readOnly="" disabled="" checked=""/>done</li>');
  expect(html("- a\n\n  more\n- b")).toBe("<ul><li><p>a</p><p>more</p></li><li><p>b</p></li></ul>");
});
test("inline", () => {
  expect(html("**b _i_** ~~x~~ snake_case_name 2 * 3 * 4 \\*no\\*")).toBe("<p><strong>b <em>i</em></strong> <del>x</del> snake_case_name 2 * 3 * 4 *no*</p>");
  expect(html("tap **⋯** and **Move** __a__ or __b c__")).toBe("<p>tap <strong>⋯</strong> and <strong>Move</strong> <strong>a</strong> or <strong>b c</strong></p>");
  expect(html("[a](b.md) [c][d] ![p](x.png)\n\n[d]: https://e.org")).toBe('<p><a href="b.md">a</a> <a href="https://e.org" target="_blank" rel="noopener noreferrer">c</a> <img src="/raw/x.png" alt="p" loading="lazy"/></p>');
  expect(html("see https://e.org/a_b_c.")).toContain('href="https://e.org/a_b_c"');
});
test("nothing in a file becomes a script", () => {
  const out = html('<script>alert(1)</script> [x](javascript:alert(1)) <img src=x onerror=alert(1)> ![y](https://spy.org/p.png) <a href="javascript:1">z</a>');
  expect(out).not.toMatch(/<script|javascript:|onerror|<img[^>]+spy/);
});
test("odd files end", () => {
  for (const s of ["", "-", "- ", "```", "|", "|\n-", ">", "---", "[", "**", "* * a\n -\n+ ", "1.\n\n\n2."]) html(s);
  const start = Date.now();
  html(`${"*a ".repeat(4000)}\n\n${"[".repeat(4000)}\n\n${"`a ``".repeat(2000)}`);
  html("- a\n\n".repeat(3000));
  expect(Date.now() - start).toBeLessThan(3000);
});
test("links between files", () => {
  expect(resolve("/x/y", "../a%20b.png#top")).toBe("/x/a b.png");
  expect(resolve("/x", "/etc/../z.md?q")).toBe("/z.md");
  expect(resolve("/", "../../a")).toBe("/a");
  expect([kindOf("/a.d/README.MD"), kindOf("/b.d/Makefile"), kindOf("/x.html"), kindOf("/.pdf")]).toEqual(["markdown", "text", "page", "pdf"]);
});
test("a path in code opens, but not inside a link", () => {
  const more = { ...links, path: (c: string) => (c.includes("/") ? () => {} : null), box: (t: string, b: React.ReactNode) => <div title={t}>{b}</div> };
  const out = renderToStaticMarkup(<Markdown text={"`a/b.md` `npm test` [`c/d.md`](c/d.md)\n\n```sh\nls\n```"} links={more} />);
  expect(out).toContain('<a class="mdpath" href="a/b.md" title="Open (with Ctrl in a new tab)"><code>a/b.md</code></a> <code>npm test</code> <a href="c/d.md"><code>c/d.md</code></a>');
  expect(out).toContain('<div title="ls"><pre><code>ls</code></pre></div>');
});
