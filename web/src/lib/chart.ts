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
 * Each value averaged with its neighbors, `window` in all, fewer at the
 * ends. Where nothing was measured there is still nothing.
 */
export function smoothed(values: (number | null)[], window = 5): (number | null)[] {
  const reach = Math.floor(window / 2);
  return values.map((value, i) => {
    if (value === null) return null;
    let sum = 0;
    let count = 0;
    for (const near of values.slice(Math.max(0, i - reach), i + reach + 1)) {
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
 * A smooth curve through the points that never swings past them: between
 * two neighbors it stays between their values (Fritsch and Carlson's
 * monotone cubic).
 */
function curve(points: Point[]): string {
  const first = points[0]!;
  if (points.length === 1) return `M${at(first)} h0.1`;
  const slopes = points.slice(1).map(([x, y], i) => {
    const [px, py] = points[i]!;
    return x === px ? 0 : (y - py) / (x - px);
  });
  const tangents = points.map((_, i) => {
    const before = slopes[i - 1];
    const after = slopes[i];
    if (before === undefined) return after!;
    if (after === undefined) return before;
    // Level at a peak or a trough; else the harmonic mean, which keeps the
    // curve from overshooting.
    return before * after <= 0 ? 0 : (2 * before * after) / (before + after);
  });
  const parts = [`M${at(first)}`];
  for (let i = 1; i < points.length; i++) {
    const [x0, y0] = points[i - 1]!;
    const [x1, y1] = points[i]!;
    const third = (x1 - x0) / 3;
    parts.push(
      `C${at([x0 + third, y0 + tangents[i - 1]! * third])} ` +
        `${at([x1 - third, y1 - tangents[i]! * third])} ${at([x1, y1])}`,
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
 * `values` cut or stretched to `length` places. A place that is new repeats
 * the last value there was, so a point that has just arrived starts out on
 * the end of the line and grows from it.
 */
export function alignTo<T>(values: T[], length: number): T[] {
  if (values.length >= length) return values.slice(0, length);
  const last = values.at(-1);
  return [...values, ...Array.from({ length: length - values.length }, () => last as T)];
}

/** Each value `t` of the way, from 0 to 1, from one list to the other. A gap on either side stays as `to` has it. */
export function blend(
  from: (number | null)[],
  to: (number | null)[],
  t: number,
): (number | null)[] {
  return to.map((value, i) => {
    const before = from[i];
    return value === null || before === null || before === undefined
      ? value
      : before + (value - before) * t;
  });
}
