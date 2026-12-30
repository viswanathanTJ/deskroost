import { afterEach, beforeEach, expect, test, vi } from "vitest";

class Socket {
  static all: Socket[] = [];
  readonly protocol = "";
  binaryType = "";
  sent: { type: string; id?: number; pc?: string; req?: { op: string; do?: string } }[] = [];
  onopen?: () => void;
  onmessage?: (m: { data: string }) => void;
  onclose?: (e: { code: number }) => void;
  closed = false;
  constructor() {
    Socket.all.push(this);
  }
  send(data: string) {
    this.sent.push(JSON.parse(data));
  }
  close() {
    this.closed = true;
  }
  /** Requests of the page, without its own question whether the hub is there. */
  get asked() {
    return this.sent.filter((m) => m.type === "request" && m.pc !== "-").map((m) => m.req?.do ?? m.req?.op);
  }
  answer(what: string, data: unknown = null) {
    const m = this.sent.find((m) => m.type === "request" && (m.pc === "-" ? "alive" : (m.req?.do ?? m.req?.op)) === what);
    this.sent = this.sent.filter((x) => x !== m);
    this.onmessage?.({ data: JSON.stringify({ type: "reply", id: m?.id, result: what === "alive" ? { Err: { code: "not_found" } } : { Ok: { op: "", data } } }) });
  }
}
const newest = () => Socket.all.at(-1) as Socket;

const page = new EventTarget() as EventTarget & { hidden: boolean; visibilityState: string };
const show = (visible: boolean) => {
  page.hidden = !visible;
  page.visibilityState = visible ? "visible" : "hidden";
  page.dispatchEvent(new Event("visibilitychange"));
};
vi.stubGlobal("document", page);
vi.stubGlobal("window", globalThis);
vi.stubGlobal("location", { origin: "http://hub.test" });
vi.stubGlobal("addEventListener", () => {});
vi.stubGlobal("WebSocket", Socket);
let session = "ready";
vi.stubGlobal("fetch", async () => ({ ok: true, json: async () => ({ state: session }) }));
vi.mock("./unpack", () => ({ BROWSER: "", canUnpack: () => false, Unpacker: class {} }));
const { Hub } = await import("./hub");

const seat = { pane: "%1", pid: 1 };
let links: string[] = [];
let hub: InstanceType<typeof Hub>;
let loggedOut = 0;
beforeEach(() => {
  vi.useFakeTimers();
  Socket.all = [];
  links = [];
  loggedOut = 0;
  session = "ready";
  page.hidden = false;
  page.visibilityState = "visible";
  hub = new Hub({ link: (l) => links.at(-1) !== l && links.push(l), pcs: () => {}, event: () => {}, loggedOut: () => void loggedOut++ });
  hub.start();
  newest().onopen?.();
});
afterEach(() => {
  hub.stop();
  vi.useRealTimers();
});
const outcome = (p: Promise<unknown>) => {
  const seen = { is: "open" };
  p.then(
    () => (seen.is = "done"),
    (e: Error) => (seen.is = e.message),
  );
  return seen;
};

test("a short break is not told, and what was asked is asked again", async () => {
  const chats = outcome(hub.request("a", { op: "chats" }));
  const said = outcome(hub.request("a", { op: "talk", do: "say", at: seat, text: "x", pictures: [] }));
  newest().onclose?.({ code: 1006 });
  await vi.advanceTimersByTimeAsync(0);
  expect(Socket.all.length).toBe(2);
  // The message may have arrived, so it is not sent twice.
  expect(said.is).toBe("offline");
  const later = outcome(hub.request("a", { op: "tmux" }));
  newest().onopen?.();
  expect(newest().asked).toEqual(["chats", "tmux"]);
  newest().answer("chats");
  newest().answer("tmux");
  await vi.advanceTimersByTimeAsync(0);
  expect([chats.is, later.is]).toEqual(["done", "done"]);
  expect(links).toEqual(["connecting", "online", "connecting", "online"]);
});

test("a long break is told, and nothing waits any longer", async () => {
  newest().onclose?.({ code: 1006 });
  const waits = outcome(hub.request("a", { op: "chats" }));
  await vi.advanceTimersByTimeAsync(2_900);
  expect([links.at(-1), waits.is]).toEqual(["connecting", "open"]);
  await vi.advanceTimersByTimeAsync(200);
  expect([links.at(-1), waits.is]).toEqual(["offline", "offline"]);
  const next = outcome(hub.request("a", { op: "chats" }));
  await vi.advanceTimersByTimeAsync(0);
  expect(next.is).toBe("offline");
});

test("an answer to a question on the screen never waits: another may stand there by then", async () => {
  newest().onclose?.({ code: 1006 });
  const pressed = outcome(hub.request("a", { op: "talk", do: "press", at: seat, key: "enter" as never }));
  await vi.advanceTimersByTimeAsync(0);
  expect(pressed.is).toBe("offline");
});

test("coming back drops an attempt that hangs and connects at once", async () => {
  show(false);
  newest().onclose?.({ code: 1006 });
  await vi.advanceTimersByTimeAsync(5_000);
  const hangs = newest();
  const before = Socket.all.length;
  // Nobody sees it, so it is not told either.
  expect(links.at(-1)).toBe("connecting");
  show(true);
  expect([hangs.closed, Socket.all.length]).toEqual([true, before + 1]);
  // A second sign of the same return starts nothing new.
  show(true);
  expect(Socket.all.length).toBe(before + 1);
  newest().onopen?.();
  expect(links.at(-1)).toBe("online");
});

test("an attempt that hangs while the page is seen is given up", async () => {
  newest().onclose?.({ code: 1006 });
  await vi.advanceTimersByTimeAsync(0);
  const hangs = newest();
  await vi.advanceTimersByTimeAsync(12_000);
  expect(hangs.closed).toBe(true);
  expect(newest()).not.toBe(hangs);
});

test("after a while away the old connection has to prove itself before anything is sent", async () => {
  show(false);
  await vi.advanceTimersByTimeAsync(60);
  vi.setSystemTime(Date.now() + 60_000);
  show(true);
  const old = newest();
  const said = outcome(hub.request("a", { op: "talk", do: "say", at: seat, text: "x", pictures: [] }));
  expect(old.asked).toEqual([]);
  await vi.advanceTimersByTimeAsync(1_600);
  expect([old.closed, Socket.all.length]).toEqual([true, 2]);
  newest().onopen?.();
  expect(newest().asked).toEqual(["say"]);
  newest().answer("say");
  await vi.advanceTimersByTimeAsync(0);
  expect(said.is).toBe("done");
});

test("a connection that still works is kept", async () => {
  show(false);
  vi.setSystemTime(Date.now() + 60_000);
  show(true);
  const chats = outcome(hub.request("a", { op: "chats" }));
  newest().answer("alive");
  await vi.advanceTimersByTimeAsync(0);
  expect(newest().asked).toEqual(["chats"]);
  newest().answer("chats");
  await vi.advanceTimersByTimeAsync(5_000);
  expect([chats.is, Socket.all.length, links]).toEqual(["done", 1, ["connecting", "online"]]);
});

test("a hub that closes every connection at once is not asked without pause", async () => {
  for (let i = 0; i < 40; i++) {
    if (!newest().closed) {
      newest().onopen?.();
      newest().onclose?.({ code: 1008 });
      newest().closed = true;
    }
    await vi.advanceTimersByTimeAsync(100);
  }
  expect(Socket.all.length).toBeLessThan(8);
});

test("the time for an answer does not run while the page sleeps", async () => {
  const more = outcome(hub.request("a", { op: "chats" }));
  // Frozen for ten minutes: the clock went on, the timers did not.
  vi.setSystemTime(Date.now() + 600_000);
  await vi.advanceTimersByTimeAsync(20_100);
  expect(more.is).toBe("open");
});

test("the end of the login is told once, and then nothing is tried any more", async () => {
  session = "login";
  newest().onclose?.({ code: 1006 });
  // Two attempts are refused before the first answer is here.
  vi.advanceTimersByTime(0);
  newest().onclose?.({ code: 1006 });
  vi.advanceTimersByTime(700);
  newest().onclose?.({ code: 1006 });
  await vi.advanceTimersByTimeAsync(30_000);
  expect([loggedOut, Socket.all.length]).toEqual([1, 3]);
});
