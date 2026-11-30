import { describe, expect, it } from "vitest";
import { alignTo, blend, linePath, nearest, niceMax, smoothed, ticks } from "./chart";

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

  it("averages neighbors and leaves gaps alone", () => {
    expect(smoothed([2, 4, 6], 3)).toEqual([3, 4, 5]);
    expect(smoothed([10, 0, 10, 0, 10], 5)[2]).toBe(6);
    expect(smoothed([4, null, 8], 3)).toEqual([4, null, 8]);
    expect(smoothed([], 5)).toEqual([]);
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

describe("alignTo", () => {
  it("lets a new place start where the line ended", () => {
    expect(alignTo([1, 2], 4)).toEqual([1, 2, 2, 2]);
    expect(alignTo([1, 2, 3], 2)).toEqual([1, 2]);
    expect(alignTo<number>([], 0)).toEqual([]);
  });
});

describe("blend", () => {
  it("moves each value part of the way", () => {
    expect(blend([0, 10], [10, 20], 0.5)).toEqual([5, 15]);
    expect(blend([0, 10], [10, 20], 0)).toEqual([0, 10]);
    expect(blend([0, 10], [10, 20], 1)).toEqual([10, 20]);
  });

  it("leaves gaps as they are", () => {
    expect(blend([null, 4], [6, null], 0.5)).toEqual([6, null]);
  });
});
