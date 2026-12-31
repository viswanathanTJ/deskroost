// A small graph without numbers: a line with its area, or several.

import { paths, type Point } from "./chart";

export function Spark({ lines, from, to, max }: { lines: Point[][]; from: number; to: number; max: number }) {
  return (
    <svg className="mini" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
      {lines.map((points, i) => {
        const p = paths(points, from, to, max);
        return (
          <g key={i} className={i ? "second" : ""}>
            <path className="a" d={p.area} />
            <path className="l" d={p.line} />
          </g>
        );
      })}
    </svg>
  );
}
