// Series as SVG paths. Time that was not recorded stays empty.

export interface Point {
  at: number;
  v: number | null;
}

/** A PC measures every 2 s while a page is open, else every 10 s. Going from one to the other is no hole. */
const NO_HOLE = 25_000;
/** Runs of points without a hole. A hole is a missing value or a pause of three usual steps. */
export function runs(points: Point[]): { at: number; v: number }[][] {
  const steps = points.slice(1).map((p, i) => p.at - (points[i]?.at ?? 0));
  const usual = steps.sort((a, b) => a - b)[Math.floor(steps.length / 2)] ?? 0;
  const out: { at: number; v: number }[][] = [];
  let run: { at: number; v: number }[] = [];
  let last = Number.NaN;
  for (const { at, v } of points) {
    if (v === null || at - last > Math.max(usual * 3, NO_HOLE)) {
      if (run.length) out.push(run);
      run = [];
    }
    if (v !== null) run.push({ at, v });
    last = at;
  }
  if (run.length) out.push(run);
  return out;
}

/** Line and area in a 100 by 100 box. */
export function paths(points: Point[], from: number, to: number, max: number): { line: string; area: string } {
  const x = (at: number) => (((at - from) / (to - from || 1)) * 100).toFixed(2);
  const y = (v: number) => (100 - Math.min(1, v / (max || 1)) * 100).toFixed(2);
  let line = "";
  let area = "";
  for (const run of runs(points)) {
    const first = run[0];
    const last = run.at(-1);
    if (!first || !last) continue;
    // A single point would draw nothing.
    const d = `M${run.map((p) => `${x(p.at)} ${y(p.v)}`).join("L")}${run.length === 1 ? "h.3" : ""}`;
    line += d;
    area += `${d}L${x(last.at)} 100L${x(first.at)} 100Z`;
  }
  return { line, area };
}

/** The next round number: 1, 2 or 5 with zeros. */
export function nice(v: number): number {
  if (v <= 0) return 1;
  const ten = 10 ** Math.floor(Math.log10(v));
  return ([1, 2, 5, 10].find((n) => n * ten >= v) ?? 10) * ten;
}

export interface Forecast {
  /** Hours. */
  passed: number;
  left: number;
  /** Percent per hour: average so far, and what would last until the reset. */
  rate: number;
  sustainable: number;
  /** Percent at the reset, may be over 100. */
  end: number;
  /** Hours until the limit, when that comes before the reset. */
  out: number | null;
  /** Too early to say anything. */
  early: boolean;
}
export function forecast(used: number, resetsAt: number, lengthHours: number, now: number): Forecast {
  const left = Math.max(0, (resetsAt - now) / 3_600_000);
  const passed = Math.max(0, lengthHours - left);
  const rate = passed > 0 ? used / passed : 0;
  const end = used + rate * left;
  const out = rate > 0 ? (100 - used) / rate : Number.POSITIVE_INFINITY;
  return {
    passed,
    left,
    rate,
    sustainable: left > 0 ? (100 - used) / left : 0,
    end,
    out: out < left ? Math.max(0, out) : null,
    early: passed < lengthHours * 0.05 || used < 1,
  };
}
