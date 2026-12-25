// What the top bar shows only when it is a problem: parts that get too hot and drives that are nearly full.

import type { DriveSample, SensorSample } from "./proto";

export interface Hot extends SensorSample {
  /** So hot that it slows down or may take damage. */
  crit: boolean;
}

/** Each part has its own idea of hot: a processor at 70 °C is fine, a battery is not. In °C: too hot, and dangerous. The first can be chosen for the processor. */
const HEAT: [RegExp, number, number][] = [
  [/^Processor/, 80, 95],
  [/^Graphics( memory|, hottest)/, 95, 105],
  [/^Graphics/, 85, 95],
  [/^Drive \(NVMe\)/, 70, 80],
  [/^Drive/, 60, 70],
  [/^Battery/, 50, 60],
  [/^Memory/, 80, 90],
  [/^Wi-Fi/, 85, 95],
];
/** It has to cool down by this much, or the sign would come and go all the time. */
const COOLER = 5;

/** The worst first. `before` has the names that were too hot the last time, `processor` is from when that one is too hot. */
export function tooHot(temps: SensorSample[], before: ReadonlySet<string>, processor?: number): Hot[] {
  return temps
    .flatMap((t) => {
      const [, usual, crit] = HEAT.find(([name]) => name.test(t.name)) ?? [null, 85, 95];
      const warn = (/^Processor/.test(t.name) && processor) || usual;
      const over = t.value - warn;
      return over >= (before.has(t.name) ? -COOLER : 0) ? [{ ...t, crit: t.value >= crit, over }] : [];
    })
    .sort((a, b) => b.over - a.over)
    .map(({ over: _, ...t }) => t);
}

const FULL = 90;
/** Boot partitions are small, and often nearly full for good. */
const SMALL = 2 * 2 ** 30;
export const fullPercent = (d: DriveSample) => (d.total ? ((d.total - d.available) / d.total) * 100 : 0);
/** The fullest first. */
export const tooFull = (drives: DriveSample[], from = FULL): DriveSample[] =>
  drives.filter((d) => d.total > SMALL && fullPercent(d) >= from).sort((a, b) => fullPercent(b) - fullPercent(a));
