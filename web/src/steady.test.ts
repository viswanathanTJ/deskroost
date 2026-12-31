import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { KEEP_TRYING, steady } from "./steady";

const failed = (code: string, message?: string) => Object.assign(new Error(message ?? code), { error: { code, message } });
beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

test("tries until the connection is there, and says once that it waits", async () => {
  const ask = vi.fn<() => Promise<string>>();
  ask.mockRejectedValueOnce(failed("offline")).mockRejectedValueOnce(failed("unavailable", "no answer in time")).mockResolvedValue("sent");
  const waits = vi.fn();
  const done = steady(ask, { waits, ready: async () => {} });
  await vi.advanceTimersByTimeAsync(10_000);
  expect(await done).toBe("sent");
  expect([ask.mock.calls.length, waits.mock.calls.length]).toEqual([3, 1]);
});

test("goes on as soon as there is a connection", async () => {
  let online = () => {};
  const ready = () => new Promise<void>((r) => (online = r));
  const ask = vi.fn<() => Promise<string>>().mockRejectedValueOnce(failed("offline")).mockResolvedValue("sent");
  const done = steady(ask, { waits() {}, ready });
  await vi.advanceTimersByTimeAsync(120_000);
  expect(ask).toHaveBeenCalledTimes(1);
  online();
  expect(await done).toBe("sent");
});

test("gives up in the end, and at once when the PC says no", async () => {
  const never = steady(() => Promise.reject(failed("offline")), { waits() {}, ready: () => new Promise(() => {}) });
  const ends = expect(never).rejects.toThrow("offline");
  await vi.advanceTimersByTimeAsync(KEEP_TRYING + 1);
  await ends;
  const ask = vi.fn(() => Promise.reject(failed("unavailable", "Claude shows a question or menu")));
  await expect(steady(ask, { waits() {}, ready: async () => {} })).rejects.toThrow("question");
  expect(ask).toHaveBeenCalledTimes(1);
});
