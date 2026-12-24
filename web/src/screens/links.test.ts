import { Terminal } from "@xterm/xterm";
import { expect, it } from "vitest";
import { linksAt } from "./links";

async function urls(cols: number, text: string): Promise<string[][]> {
  const t = new Terminal({ cols, rows: 6, allowProposedApi: true });
  await new Promise<void>((done) => t.write(text.replaceAll("\n", "\r\n"), done));
  return [0, 1, 2].map((y) => linksAt(t, y).map((l) => l.url));
}

it("finds a link and leaves the sentence around it", async () => {
  expect((await urls(60, "see (https://a.example/x?y=1#z). Then https://b.example, ok"))[0]).toEqual(["https://a.example/x?y=1#z", "https://b.example"]);
});
it("joins a link that a program or the terminal broke at the edge", async () => {
  const whole = "https://a.example/one/two/three-four";
  expect(await urls(26, `  https://a.example/one/t\n  wo/three-four now`)).toEqual([["https://a.example/one/two/three-four"], [whole], []]);
  expect(await urls(20, whole)).toEqual([[whole], [whole], []]);
});
it("does not take the next line along", async () => {
  expect((await urls(24, "  https://a.example/one\n  and more text"))[0]).toEqual(["https://a.example/one"]);
  expect((await urls(60, "https://a.example/one\nab/cd"))[0]).toEqual(["https://a.example/one"]);
});
