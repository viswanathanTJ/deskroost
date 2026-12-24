import { expect, test, vi } from "vitest";

const state = { lefts: { "pc old": "files" }, docks: { "pc old": { open: true } }, docs: { "pc old": { paths: ["/a"] }, "pc other": { paths: ["/b"] } } };
vi.mock("./state", () => ({
  getState: () => state,
  setState: (s: object) => Object.assign(state, s),
  hub: {},
  windowsOf: (t: { sessions: { windows: unknown[] }[] } | null) => t?.sessions.flatMap((s) => s.windows) ?? [],
}));
vi.mock("./ui", () => ({ toast: () => {} }));
let kept = JSON.stringify({ "pc old": [{ id: "%3", pid: 103 }] });
vi.stubGlobal("localStorage", { getItem: () => kept, setItem: (_: string, s: string) => (kept = s) });
vi.stubGlobal("innerHeight", 900);
const { dockedIn, followChat, madeFor, dockOf } = await import("./docks");

const window = (id: string, ...panes: string[]) => ({ id, panes: panes.map((p) => ({ id: p, pid: 100 + Number(p.slice(1)), command: `run${p}` })) });
const made = (...ids: string[]) => ids.map((id) => ({ id, pid: 100 + Number(id.slice(1)) }));
const tree = (...windows: unknown[]) => ({ sessions: [{ id: "$0", name: "a", windows }] }) as never;

test("splits beside Claude first, never its own screen, and only own tabs may be resized", () => {
  const t = tree(window("@1", "%1", "%2"), window("@2", "%3"), window("@3", "%4", "%5"));
  const got = dockedIn(t, "%1", made("%3", "%4", "%9", "%2"));
  expect(got.map((d) => [d.pane, d.own])).toEqual([
    ["%2", false],
    ["%3", true],
    ["%4", false],
  ]);
  // A Claude that was started in it would shrink, too.
  expect(dockedIn(t, "%1", made("%3"), new Set(["%3"])).find((d) => d.pane === "%3")?.own).toBe(false);
  expect(dockedIn(t, null, made("%3")).map((d) => d.pane)).toEqual(["%3"]);
  expect(dockedIn(null, "%1", [])).toEqual([]);
});

test("after tmux started again the same number is somebody else", () => {
  const t = tree(window("@1", "%1"), window("@2", "%3"));
  expect(dockedIn(t, "%1", [{ id: "%3", pid: 7 }])).toEqual([]);
  // As an older page kept them.
  expect(dockedIn(t, "%1", ["%3"] as never)).toEqual([]);
});

test("after /clear the files and terminals go along", () => {
  followChat("pc", "old", "new");
  expect(state).toEqual({ lefts: { "pc new": "files" }, docks: { "pc new": { open: true } }, docs: { "pc new": { paths: ["/a"] }, "pc other": { paths: ["/b"] } } });
  expect([madeFor("pc old"), madeFor("pc new")]).toEqual([[], [{ id: "%3", pid: 103 }]]);
  expect(JSON.parse(kept)).toEqual({ "pc new": [{ id: "%3", pid: 103 }] });
});

test("open by itself only when a terminal runs there, and never without one", () => {
  const all = dockedIn(tree(window("@1", "%1", "%2")), "%1", []);
  expect([dockOf(undefined, all).open, dockOf(undefined, all, false).open, dockOf(undefined, []).open]).toEqual([true, false, false]);
  const chosen = { open: true, large: true, pane: "%2" };
  expect(dockOf(chosen, all)).toEqual(chosen);
  expect(dockOf(chosen, [])).toEqual({ open: false, large: false, pane: "%2" });
});
