// What a slip of the finger must not do: the first press only asks, and the second one does it.

import { useEffect, useState } from "react";

/** How long the question stands. */
export const ASKS_FOR = 3_000;
export type By = "tap" | "key";

/** With `goesOn`, each further press does it again while the question stands, as when one goes through a list. */
export function twice(show: (by: By | null) => void, goesOn = false) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const end = () => {
    clearTimeout(timer);
    timer = undefined;
    show(null);
  };
  const stand = (by: By) => {
    clearTimeout(timer);
    timer = setTimeout(end, ASKS_FOR);
    show(by);
  };
  return {
    press(by: By, run: () => void) {
      if (timer === undefined) return stand(by);
      if (goesOn) stand(by);
      else end();
      run();
    },
    end,
  };
}

/** `asks`: how it was pressed the first time. The question goes away when there is nothing left to do it to. */
export function useTwice(able: boolean, goesOn = false) {
  const [asks, setAsks] = useState<By | null>(null);
  const [it] = useState(() => twice(setAsks, goesOn));
  useEffect(() => {
    if (!able) it.end();
  }, [able, it]);
  useEffect(() => it.end, [it]);
  return { asks, press: it.press };
}
