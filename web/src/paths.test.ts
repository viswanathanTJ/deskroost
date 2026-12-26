import { expect, test } from "vitest";
import { endingIn, fitting, pathOf, toCopy, pathBehind } from "./paths";

test("paths in a message", () => {
  for (const p of ["docs/superpowers/specs/2026-12-25-portfolio-design.md", "~/Documents/Bank Statements/Investments/history/", "/etc/fstab", "/opt/my app/x.conf", "web/src/screens", "web/", "./run.sh", "../other", "README.md", "Dockerfile", "~/.ssh/config", ".claude/settings.json"])
    expect(pathOf(p)).toBe(p);
  expect([pathOf("web/src/Chat.tsx:42"), pathOf("Chat.tsx:42:7"), pathOf("src/a.rs:10-20"), pathOf("src/a.rs#L5-L9")]).toEqual(["web/src/Chat.tsx", "Chat.tsx", "src/a.rs", "src/a.rs"]);
});
test("what is no path", () => {
  for (const t of ["", "/", "/clear", "and/or", "origin/main", "text/html", "links.open", "process.env", "npm run build", "cat docs/x.md", "/usr/bin/env -S node", "src/**/*.ts", "https://e.org/a.md", "github.com/a/b", "@scope/pkg/x.js", "2026/12/25", "a = b/c.ts", "// note", "--flag/x.y", "$HOME/x.md"])
    expect([t, pathOf(t)]).toEqual([t, null]);
});
test("commands are copied without the prompt", () => {
  expect(toCopy("$ npm ci\n$ npm test")).toBe("npm ci\nnpm test");
  expect(toCopy("$ npm test\n145 passed")).toBe("$ npm test\n145 passed");
  expect(toCopy("echo $HOME")).toBe("echo $HOME");
});

const of = (...names: string[]) => names.map((name) => ({ name }));
test("found names", () => {
  const hits = of("node_modules/x/chat.js", "src/OldChat.tsx", "src/Chat.tsx", "docs/chat");
  expect(fitting(hits, "chat").map((e) => e.name)).toEqual(["src/Chat.tsx", "docs/chat", "src/OldChat.tsx", "node_modules/x/chat.js"]);
  expect(fitting(hits, "src/chat").map((e) => e.name)).toEqual(["src/Chat.tsx"]);
  expect(endingIn(of("web/src/a.ts", "web/src/ba.ts", "node_modules/p/src/a.ts"), "src/a.ts")).toEqual(of("web/src/a.ts"));
  expect(endingIn(of("node_modules/p/a.ts"), "a.ts")).toEqual(of("node_modules/p/a.ts"));
});

test("the path behind a link", () => {
  expect(["src/a%20b.ts#L4", "src/a.ts:12", "100%.md", "#top"].map(pathBehind)).toEqual(["src/a b.ts", "src/a.ts", "100%.md", ""]);
});
