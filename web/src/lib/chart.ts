// The arithmetic of the load test's line charts.

/** The top of an axis that holds `max`, a round number. */
export function niceMax(max: number): number {
  if (!Number.isFinite(max) || max <= 0) return 1;
  const power = 10 ** Math.floor(Math.log10(max));
  const step =
    [1, 1.2, 1.6, 2, 2.4, 3, 4, 5, 6, 8, 10].find((s) => s * power >= max - power * 1e-9) ?? 10;
  return Number((step * power).toPrecision(12));
}

/** `count` equal steps from 0 to `top`. */
export function ticks(top: number, count = 4): number[] {
  return Array.from({ length: count + 1 }, (_, i) => Number(((top * i) / count).toPrecision(12)));
}

/**
 * Each value averaged with the ones before it, `window` in all, fewer at
 * the start. Only looking back means a point never changes once it is
 * there, which a line drawn while the figures still come in needs. Where
 * nothing was measured there is still nothing.
 */
export function smoothed(values: (number | null)[], window = 5): (number | null)[] {
  return values.map((value, i) => {
    if (value === null) return null;
    let sum = 0;
    let count = 0;
    for (const near of values.slice(Math.max(0, i - window + 1), i + 1)) {
      if (near === null) continue;
      sum += near;
      count++;
    }
    return sum / count;
  });
}

type Point = [number, number];

/** The stretches of values with no gap, as points on the chart. */
function runs(
  values: (number | null)[],
  x: (index: number) => number,
  y: (value: number) => number,
): Point[][] {
  const found: Point[][] = [];
  let run: Point[] = [];
  values.forEach((value, i) => {
    if (value !== null) {
      run.push([x(i), y(value)]);
    } else if (run.length) {
      found.push(run);
      run = [];
    }
  });
  if (run.length) found.push(run);
  return found;
}

const at = ([x, y]: Point) => `${x.toFixed(1)} ${y.toFixed(1)}`;

/**
 * The slope of the curve at each point: level at a peak or a trough, else
 * the harmonic mean of the slopes either side, which keeps the curve from
 * overshooting (Fritsch and Carlson's monotone cubic).
 */
function tangents(points: Point[]): number[] {
  const slopes = points.slice(1).map(([x, y], i) => {
    const [px, py] = points[i]!;
    return x === px ? 0 : (y - py) / (x - px);
  });
  return points.map((_, i) => {
    const before = slopes[i - 1];
    const after = slopes[i];
    if (before === undefined) return after ?? 0;
    if (after === undefined) return before;
    return before * after <= 0 ? 0 : (2 * before * after) / (before + after);
  });
}

/** A smooth curve through the points that never swings past them. */
function curve(points: Point[]): string {
  const first = points[0]!;
  if (points.length === 1) return `M${at(first)} h0.1`;
  const m = tangents(points);
  const parts = [`M${at(first)}`];
  for (let i = 1; i < points.length; i++) {
    const [x0, y0] = points[i - 1]!;
    const [x1, y1] = points[i]!;
    const third = (x1 - x0) / 3;
    parts.push(
      `C${at([x0 + third, y0 + m[i - 1]! * third])} ` +
        `${at([x1 - third, y1 - m[i]! * third])} ${at([x1, y1])}`,
    );
  }
  return parts.join(" ");
}

/** The path of a line through the values, broken where there is none. */
export function linePath(
  values: (number | null)[],
  x: (index: number) => number,
  y: (value: number) => number,
): string {
  return runs(values, x, y).map(curve).join(" ");
}

/** The index of the position nearest to `x`; -1 when there are none. */
export function nearest(positions: number[], x: number): number {
  let found = -1;
  let distance = Infinity;
  positions.forEach((position, i) => {
    const d = Math.abs(position - x);
    if (d < distance) {
      found = i;
      distance = d;
    }
  });
  return found;
}

/**
 * Where the curve `linePath` draws through the values is at the second
 * `at`; null where the line has a gap there, or has not got that far.
 */
export function valueAt(values: (number | null)[], seconds: number[], at: number): number | null {
  const found = runs(
    values,
    (i) => seconds[i] ?? 0,
    (v) => v,
  ).find((run) => at >= run[0]![0] && at <= run.at(-1)![0]);
  if (!found) return null;
  const m = tangents(found);
  const next = found.findIndex(([x]) => x >= at);
  if (next <= 0) return found[0]![1];
  const [x0, y0] = found[next - 1]!;
  const [x1, y1] = found[next]!;
  const width = x1 - x0;
  if (width === 0) return y1;
  // A cubic through the two points with the slopes there (Hermite).
  const t = (at - x0) / width;
  const t2 = t * t;
  const t3 = t2 * t;
  return (
    (2 * t3 - 3 * t2 + 1) * y0 +
    (t3 - 2 * t2 + t) * width * m[next - 1]! +
    (-2 * t3 + 3 * t2) * y1 +
    (t3 - t2) * width * m[next]!
  );
}
