import { expect, test } from "vitest";
import { type News, newsOf } from "./news";
import type { Chat, ChatState } from "./proto";

const chat = (pid: number, state: ChatState) => ({ pid, state, id: `c${pid}`, pane: `%${pid}` }) as Chat;
const told = (all: News[]) => all.map((n) => `${n.pc} ${n.chat.pid} ${n.chat.state}`);

test("tells of chats that finished or ask", () => {
  const before = [chat(1, "running"), chat(2, "running"), chat(3, "idle"), chat(4, "waiting"), chat(5, "unknown")];
  const now = [chat(1, "idle"), chat(2, "waiting"), chat(3, "idle"), chat(4, "idle"), chat(5, "idle"), chat(6, "waiting")];
  expect(told(newsOf([], "a", before, now))).toEqual(["a 1 idle", "a 2 waiting"]);
});

test("a card goes when the chat goes on", () => {
  const shown = newsOf([], "a", [chat(1, "running"), chat(2, "running")], [chat(1, "idle"), chat(2, "waiting")]);
  const other = newsOf(shown, "b", [chat(1, "running")], [chat(1, "idle")]);
  expect(told(other)).toEqual(["a 1 idle", "a 2 waiting", "b 1 idle"]);
  const waits = [chat(1, "idle"), chat(2, "waiting")];
  expect(told(newsOf(other, "a", waits, [chat(1, "running"), chat(2, "unknown")]))).toEqual(["a 2 waiting", "b 1 idle"]);
  expect(told(newsOf(other, "a", waits, [chat(2, "waiting")]))).toEqual(["a 2 waiting", "b 1 idle"]);
});
