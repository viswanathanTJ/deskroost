// Whether the messages stay at the newest line.

/** What an element that scrolls says about itself. */
export interface Place {
  top: number;
  height: number;
  view: number;
}
/** Coming down this near to the end counts as being there. */
const NEAR = 60;

/** `was`: before this scroll. The smallest move up lets go, or new lines would pull a slow finger back each time. */
export function sticks(was: { stuck: boolean; top: number }, now: Place): boolean {
  const left = now.height - now.top - now.view;
  // Also when the text got shorter and the browser moved it.
  if (left < 2) return true;
  if (now.top < was.top) return false;
  return was.stuck || (now.top > was.top && left < NEAR);
}
