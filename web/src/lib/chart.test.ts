import { describe, expect, it } from "vitest";
import { linePath, nearest, niceMax, smoothed, ticks, valueAt } from "./chart";

const same = (v: number) => v;

describe("chart", () => {
  it("rounds an axis up", () => {
    expect(niceMax(0)).toBe(1);
    expect(niceMax(0.43)).toBe(0.5);
    expect(niceMax(1)).toBe(1);
    expect(niceMax(172)).toBe(200);
    expect(niceMax(201)).toBe(240);
    expect(niceMax(269)).toBe(300);
    expect(niceMax(9800)).toBe(10000);
    expect(ticks(200)).toEqual([0, 50, 100, 150, 200]);
    expect(ticks(0.5, 2)).toEqual([0, 0.25, 0.5]);
  });

  it("averages the values before and leaves gaps alone", () => {
    expect(smoothed([2, 4, 6], 3)).toEqual([2, 3, 4]);
    expect(smoothed([10, 0, 10, 0, 10], 5)[4]).toBe(6);
    expect(smoothed([4, null, null, null, 8], 3)).toEqual([4, null, null, null, 8]);
    expect(smoothed([], 5)).toEqual([]);
  });

  it("never changes a value once it is there", () => {
    const values = [5, 1, 9, 3, 7, 2, 8];
    const early = smoothed(values.slice(0, 5));
    expect(smoothed(values).slice(0, 5)).toEqual(early);
  });

  it("draws a curve broken where nothing was measured", () => {
    const path = linePath([0, 3, null, 3, null, 4, 4], same, same);
    expect(path).toBe(
      "M0.0 0.0 C0.3 1.0 0.7 2.0 1.0 3.0 M3.0 3.0 h0.1 M5.0 4.0 C5.3 4.0 5.7 4.0 6.0 4.0",
    );
  });

  it("never swings past the values", () => {
    const path = linePath([0, 10, 10, 0], (i) => i * 30, same);
    const heights = [...path.matchAll(/[\d.-]+ ([\d.-]+)/g)].map((m) => Number(m[1]));
    expect(Math.min(...heights)).toBeGreaterThanOrEqual(0);
    expect(Math.max(...heights)).toBeLessThanOrEqual(10);
  });

  it("finds the nearest second", () => {
    expect(nearest([0, 10, 20], 14)).toBe(1);
    expect(nearest([0, 10, 20], 99)).toBe(2);
    expect(nearest([], 1)).toBe(-1);
  });
});

describe("valueAt", () => {
  const seconds = [0, 1, 2, 3];

  it("is on the curve linePath draws", () => {
    const values = [0, 10, 10, 0];
    expect(valueAt(values, seconds, 1)).toBeCloseTo(10);
    expect(valueAt(values, seconds, 0)).toBeCloseTo(0);
    // Halfway up the rise, which is level at the top and steep at the foot.
    const mid = valueAt(values, seconds, 0.5)!;
    expect(mid).toBeGreaterThan(0);
    expect(mid).toBeLessThan(10);
    // The same cubic the path is made of.
    const path = linePath(values, (i) => i * 100, same);
    expect(path.startsWith("M0.0 0.0 C")).toBe(true);
  });

  it("stays between neighbors, like the curve", () => {
    const values = [0, 10, 10, 0];
    for (let at = 0; at <= 3; at += 0.1) {
      const v = valueAt(values, seconds, at)!;
      expect(v).toBeGreaterThanOrEqual(-1e-9);
      expect(v).toBeLessThanOrEqual(10 + 1e-9);
    }
  });

  it("has nothing in a gap or past the end", () => {
    expect(valueAt([1, null, 3], [0, 1, 2], 1)).toBeNull();
    expect(valueAt([1, 2], [0, 1], 5)).toBeNull();
    expect(valueAt([], [], 0)).toBeNull();
  });
});
