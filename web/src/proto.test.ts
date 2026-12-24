import { describe, expect, it } from "vitest";
import written from "../../crates/proto/samples.json";
import { decodeFrame, type HubToViewer, inputFrame, pasteFrame, resyncFrame, sizeFrame, type ViewerToHub } from "./proto";

// Written by the tests of crates/proto, so this is what the hub really sends.
const samples = written as unknown as {
  messages: HubToViewer[];
  requests: ViewerToHub[];
  frames: number[][];
};
const raw = (i: number) => new Uint8Array(samples.frames[i] ?? []);
const data = new Uint8Array([0x1b, 0x5b, 0x33, 0x31, 0x6d, 0xff]);

describe("messages of the hub", () => {
  it("have the fields the screens read", () => {
    const replies = new Map<string, unknown>();
    const events = new Map<string, unknown>();
    for (const m of samples.messages) {
      if (m.type === "reply" && "Ok" in m.result) replies.set(m.result.Ok.op, m.result.Ok.data);
      if (m.type === "event") events.set(m.event.event, m.event.data);
    }
    expect([...replies.keys()].sort()).toEqual(
      ["chats", "created", "done", "files", "history", "limits", "processes", "processes_at", "sample", "tmux", "usage"].sort(),
    );
    expect(replies.get("created")).toBe("%1");
    expect(replies.get("tmux")).toMatchObject({ sessions: [{ id: "$0", windows: [{ id: "@0", panes: [{ id: "%1" }] }] }] });
    expect(replies.get("chats")).toMatchObject([{ id: null, state: "unknown", state_since: null }]);
    expect(replies.get("limits")).toMatchObject([{ five_hour: { used_percent: 12.5, resets_at: 9 }, seven_day: null }]);
    expect(replies.get("sample")).toMatchObject({ gpu_percent: null, nets: [{ kind: "wifi", tx_bps: null }] });
    expect(replies.get("history")).toMatchObject({ resolution: "quarter" });
    expect(replies.get("processes_at")).toMatchObject({ at: 1, processes: [{ app: "Node" }] });
    expect(events.get("tmux")).toEqual(replies.get("tmux"));
    expect([...events.keys()].sort()).toEqual(["chats", "limits", "power", "sample", "tmux"]);
  });
  it("carry errors as a code", () => {
    expect(samples.messages).toContainEqual({ type: "reply", id: 2, result: { Err: { code: "not_found", message: "pane %9" } } });
    expect(samples.messages).toContainEqual({ type: "opened", stream: 3, result: { Ok: null } });
  });
});

it("requests are written the way the hub reads them", () => {
  const all: ViewerToHub[] = [
    { type: "request", id: 1, pc: "a", req: { op: "tmux" } },
    { type: "request", id: 1, pc: "a", req: { op: "usage", from: 1, to: 2 } },
    { type: "request", id: 1, pc: "a", req: { op: "processes_at", at: 1 } },
    { type: "request", id: 1, pc: "a", req: { op: "new_window", session: "$0", beside: "%1", folder: null } },
    { type: "request", id: 1, pc: "a", req: { op: "new_session", beside: "%1", folder: null } },
    { type: "request", id: 1, pc: "a", req: { op: "new_shell", beside: null, folder: "/home" } },
    { type: "request", id: 1, pc: "a", req: { op: "split_pane", pane: "%1", below: true } },
    { type: "request", id: 1, pc: "a", req: { op: "move_window", window: "@0", beside: "@1", after: true } },
    { type: "request", id: 1, pc: "a", req: { op: "close_window", window: "@0" } },
    { type: "request", id: 1, pc: "a", req: { op: "close_pane", pane: "%1" } },
    { type: "request", id: 1, pc: "a", req: { op: "end_process", pid: 1, start_ticks: 2, force: false } },
    { type: "request", id: 1, pc: "a", req: { op: "files", do: "state" } },
    { type: "request", id: 1, pc: "a", req: { op: "git", do: "diff", folder: "/home", path: "a/b", from: null } },
  ];
  expect(all).toEqual(samples.requests);
});

describe("frames", () => {
  it("are written like the hub's", () => {
    expect(inputFrame(70_000, data)).toEqual(raw(0));
    expect(pasteFrame(70_000, data, true)).toEqual(raw(1));
    expect(resyncFrame(70_000)).toEqual(raw(2));
    expect(sizeFrame(70_000, { cols: 157, rows: 44 })).toEqual(raw(6));
    expect(sizeFrame(70_000, null)).toEqual(raw(7));
  });
  it("are read", () => {
    const read = (i: number) => decodeFrame(raw(i).buffer);
    expect(read(3)).toEqual({ stream: 70_000, body: { kind: "output", data } });
    expect(read(4)).toEqual({ stream: 70_000, body: { kind: "snapshot", cols: 157, rows: 44, data } });
    expect(read(5)).toEqual({ stream: 70_000, body: { kind: "closed" } });
    expect(decodeFrame(new ArrayBuffer(3))).toBeNull();
  });
});
