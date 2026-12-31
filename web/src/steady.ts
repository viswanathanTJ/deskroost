// Sends something until it arrives: a phone drops the connection whenever the page is not in view.

import type { ApiError } from "./proto";

export const KEEP_TRYING = 10 * 60_000;
const PAUSE = 1_500;

/** The connection broke, or the PC is away. What was asked may still have been done, so it needs a name to ask again. */
export const passing = (e: unknown) => {
  const error = (e as { error?: ApiError } | null)?.error;
  return error?.code === "offline" || (error?.code === "unavailable" && /answer in time$/.test(error.message ?? ""));
};

/** `waits` is called at the first failure, `ready` before each further try. */
export async function steady<T>(ask: () => Promise<T>, o: { waits(): void; ready(): Promise<void>; within?: number }): Promise<T> {
  const until = Date.now() + (o.within ?? KEEP_TRYING);
  for (let first = true; ; first = false) {
    try {
      return await ask();
    } catch (e) {
      if (!passing(e) || Date.now() >= until) throw e;
      if (first) o.waits();
    }
    await Promise.race([Promise.all([o.ready(), new Promise((r) => setTimeout(r, PAUSE))]), new Promise((r) => setTimeout(r, until - Date.now()))]);
  }
}
