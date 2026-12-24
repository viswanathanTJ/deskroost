import { expect, test, vi } from "vitest";

vi.stubGlobal("localStorage", { getItem: () => '{"pc bad":7,"pc a":{"at":1,"left":"files","docs":{"paths":["/x"],"at":0}}}', setItem: () => {} });
vi.stubGlobal("addEventListener", () => {});
const state = {} as Record<string, unknown>;
vi.mock("./state", () => ({ getState: () => state, setState: (s: object) => Object.assign(state, s), onChange: () => {}, isPhone: () => true }));
const { merged } = await import("./around");

test("what was kept comes back, and nonsense does not", () => {
  expect(state).toEqual({ docs: { "pc a": { paths: ["/x"], at: 0, hidden: true } }, docks: {}, lefts: { "pc a": "files" } });
});

test("only changed chats are written, empty ones go, and old ones too", () => {
  const before = Object.fromEntries(Array.from({ length: 45 }, (_, i) => [`pc ${i}`, { at: i, left: "files" as const }]));
  const s = { docs: { "pc 44": { paths: [] } }, docks: { "pc new": { open: true } }, lefts: {} } as never;
  const all = merged(before, s, new Set(["pc new", "pc 44"]), 100);
  expect(Object.keys(all).length).toBe(40);
  expect(all["pc new"]).toEqual({ at: 100, dock: { open: true } });
  expect(["pc 44", "pc 0", "pc 43"].map((k) => k in all)).toEqual([false, false, true]);
});
