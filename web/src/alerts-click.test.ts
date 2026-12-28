import { expect, test, vi } from "vitest";

const went: unknown[] = [];
const items = [
  { id: 1, title: "a", lines: [], rule: "waiting", pc: "lark", pane: "%3" },
  // As an older hub sends it.
  { id: 2, title: "b", lines: [] },
];
vi.mock("./hub", () => ({ api: async () => ({ status: 200, body: { last: 2, items } }) }));
vi.mock("./state", () => ({ getState: () => ({ auth: "ready" }), go: (screen: string) => went.push(screen), onChange: () => {} }));
vi.mock("./push", () => ({ open: (about: unknown) => went.push(about), pushOn: () => false }));
vi.mock("./ui", () => ({ toast: () => {} }));

const shown: { onclick?: () => void }[] = [];
class Shown {
  static permission = "granted";
  onclick?: () => void;
  constructor() {
    shown.push(this);
  }
  close() {}
}
vi.stubGlobal("Notification", Shown);
vi.stubGlobal("window", { Notification: Shown });
vi.stubGlobal("focus", () => {});
vi.stubGlobal("localStorage", { getItem: () => "0", setItem: () => {} });
vi.useFakeTimers();
const { notify } = await import("./alerts");

test("a click on a notification opens what it is about", async () => {
  await vi.advanceTimersByTimeAsync(15_000);
  notify("deskroost-test", "test", "");
  for (const n of shown) n.onclick?.();
  expect(went).toEqual([{ rule: "waiting", pc: "lark", pane: "%3" }, { rule: null, pc: null, pane: null }, "alerts"]);
});
