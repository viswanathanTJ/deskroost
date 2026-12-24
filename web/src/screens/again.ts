// Two habits that the parts around a chat share.

import { type FocusEvent, useEffect, useRef } from "react";

/** Runs `load` now and whenever `round` changes. One that still runs is not cut off but followed by another. */
export function useLoad(load: (stop: AbortSignal) => Promise<unknown>, what: readonly unknown[], round: unknown) {
  const latest = useRef(load);
  latest.current = load;
  const again = useRef(() => {});
  const seen = useRef(round);
  useEffect(() => {
    const stop = new AbortController();
    let busy = false;
    let more = false;
    const go = async () => {
      if (busy) return void (more = true);
      busy = true;
      do {
        more = false;
        await latest.current(stop.signal).catch(() => {});
      } while (more && !stop.signal.aborted);
      busy = false;
    };
    again.current = () => void go();
    void go();
    return () => stop.abort();
  }, what);
  useEffect(() => {
    if (seen.current === round) return;
    seen.current = round;
    again.current();
  }, [round]);
}

/** When `shown` changes and what had the keyboard went with it, `back` finds it a new place. For the box around it. */
export function useKept(shown: unknown, back: () => void) {
  const had = useRef(false);
  const then = useRef(back);
  then.current = back;
  useEffect(() => {
    if (had.current && (!document.activeElement || document.activeElement === document.body)) then.current();
  }, [shown]);
  return {
    onFocus: () => void (had.current = true),
    onBlur: (e: FocusEvent<HTMLElement>) => {
      if (e.relatedTarget) had.current = e.currentTarget.contains(e.relatedTarget);
    },
  };
}
