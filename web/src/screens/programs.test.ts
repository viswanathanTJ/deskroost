import { describe, expect, it } from "vitest";
import type { Chat, Process, TmuxPane, TmuxTree } from "../proto";
import { appFinder, lastIn, lossOf, neighbour, refusal, runningIn } from "./programs";

const p = (pid: number, ppid: number, name: string, app = name, user = "me"): Process => ({
  pid, ppid, start_ticks: pid, name, app, user, cpu_percent: 0, rss_bytes: 1, read_bps: null, write_bps: null,
});
const chat = (pid: number, pane: string | null = null): Chat => ({
  id: null, name: null, profile: "work", pid, pane, cwd: "/home/me/web-shop", state: "idle", state_since: null, model: null, rss_bytes: 1,
});
const pane = (id: string, pid: number, command: string): TmuxPane => ({
  id, pid, command, active: true, left: 0, top: 0, cols: 80, rows: 24, cwd: "/home/me", title: "",
});
const all = [
  p(1, 0, "systemd"),
  p(9, 1, "tmux: server", "tmux"),
  p(10, 9, "bash"),
  p(11, 10, "claude"),
  p(12, 11, "node"),
  p(20, 9, "fish"),
  p(30, 9, "vim"),
  p(40, 9, "bash"),
  p(41, 40, "server"),
  p(42, 40, "less"),
];

describe("closing", () => {
  it("asks only when something besides an idle shell runs", () => {
    expect(runningIn(pane("%1", 20, "fish"), all, [])).toBe(null);
    expect(runningIn(pane("%1", 30, "vim"), all, [])).toBe("vim");
    // tmux still says "bash", but the list is newer.
    expect(runningIn(pane("%1", 10, "bash"), all, [])).toBe("Claude");
    expect(runningIn(pane("%1", 40, "less"), all, [])).toBe("less and 1 more");
    expect(runningIn(pane("%1", 20, "fish"), all, [chat(999, "%1")])).toBe(null);
    expect(runningIn(pane("%1", 77, "bash"), all, [])).toBe(null);
  });
  it("goes to the next one, or back from the end", () => {
    const yes = () => true;
    expect(neighbour(["a", "b", "c"], "b", yes)).toBe("c");
    expect(neighbour(["a", "b", "c"], "c", yes)).toBe("b");
    expect(neighbour(["a", "b", "c"], "b", (x) => x === "a")).toBe("a");
    expect(neighbour(["a"], "a", yes)).toBe(null);
    expect(neighbour(["a", "a"], "a", yes)).toBe(null);
  });
  it("knows the last tab of a session", () => {
    const session = (name: string, other_clients: number, ids: string[]) => ({
      id: name, name, other_clients,
      windows: ids.map((id, index) => ({ id, index, name: id, active: true, cols: 80, rows: 24, panes: [] })),
    });
    const tree: TmuxTree = { sessions: [session("main", 2, ["@1"]), session("side", 0, ["@2", "@3"])] };
    expect(lastIn(tree, "@1")).toEqual({ sessions: ["main"], terminals: 2, all: false });
    expect(lastIn(tree, "@2")).toBe(null);
    expect(lastIn({ sessions: [session("a", 1, ["@1"]), session("b", 1, ["@1"])] }, "@1")).toEqual({ sessions: ["a", "b"], terminals: 2, all: true });
  });
});

describe("ending", () => {
  it("counts what a chat started to the chat", () => {
    const appOf = appFinder(all, [chat(11)]);
    expect(all.filter((x) => appOf(x) === "chat 11").map((x) => x.pid)).toEqual([11, 12]);
    expect(appOf(p(10, 9, "bash"))).toBe("bash");
  });
  it("tells what ends along", () => {
    const loss = lossOf([p(10, 9, "bash")], all, [chat(11)]);
    expect(loss.chats.map((c) => c.pid)).toEqual([11]);
    expect(loss.below).toEqual([]);
    expect(loss.claude).toBe(false);
    expect(lossOf([p(10, 9, "bash")], all, []).claude).toBe(true);
    expect(lossOf([p(40, 9, "bash")], all, []).below.map((x) => x.name)).toEqual(["server", "less"]);
    expect(lossOf([p(50, 1, "gnome-shell")], all, []).session).toBe(true);
    expect(lossOf([p(41, 40, "server")], all, []).session).toBe(false);
  });
  it("knows what cannot be ended", () => {
    for (const x of [p(1, 0, "systemd"), p(5, 2, "kworker", "kernel"), p(9, 1, "tmux: server"), p(8, 1, "cron", "cron", "root")]) {
      expect(refusal(x, "me")).toBeTruthy();
    }
    expect(refusal(p(41, 40, "server"), "me")).toBe(null);
  });
});
