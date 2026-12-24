// The arithmetic of a phone that works as a touchpad: a pointer that the finger pushes, and a view that goes with it.

const within = (v: number, low: number, high: number) => Math.min(high, Math.max(low, v));

/** `at` is how far the picture is moved from the middle. Its edges stop at those of the space. */
export function hold(at: number, picture: number, space: number): number {
  const most = Math.max(0, (picture - space) / 2);
  // `+ 0`: never a negative zero.
  return within(at, -most, most) + 0;
}
const edge = (space: number) => Math.min(56, space / 4);
/** Moves the picture so that the pointer keeps away from the edge of the space. `spot` is 0 to 1 across the picture. */
export function follow(at: number, spot: number, picture: number, space: number): number {
  const x = space / 2 + at + (spot - 0.5) * picture;
  return hold(at + within(x, edge(space), space - edge(space)) - x, picture, space);
}
/** The nearest place to `spot` that can be seen. */
export function inView(spot: number, at: number, picture: number, space: number): number {
  if (picture <= space) return within(spot, 0, 1);
  const x = within(space / 2 + at + (spot - 0.5) * picture, 0, space);
  return within((x - space / 2 - at) / picture + 0.5, 0, 1);
}
/** How far the pointer goes for each pixel of the finger, which moves `v` pixels in a millisecond: slow is exact, fast crosses the screen. */
export const gain = (v: number) => within(0.35 + v * 1.5, 0.35, 3);
