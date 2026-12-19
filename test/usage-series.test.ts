import { describe, expect, test } from "bun:test";
import { foldUsage, statOf, type UsageSampleRecord } from "../src/usage-series";

const MIN = 60_000;
const GAP = 150_000;

const u = (at: number, rssKb: number, cpu = 0, procs = 1): UsageSampleRecord => ({ kind: "usage-sample", at, rssKb, cpu, procs });

describe("statOf", () => {
  test("weights by time", () => {
    const s = statOf([{ v: 10, w: 90 }, { v: 100, w: 10 }])!;

    expect(s.avg).toBeCloseTo(19);
    expect(s.max).toBe(100);
    expect(s.p95).toBe(100);
  });

  test("p95 ignores a spike under 5% of the time", () => {
    expect(statOf([{ v: 10, w: 97 }, { v: 100, w: 3 }])!.p95).toBe(10);
  });

  test("one instant weighs its points alike", () => {
    expect(statOf([{ v: 2, w: 0 }, { v: 4, w: 0 }])!.avg).toBe(3);
  });

  test("nothing in, nothing out", () => {
    expect(statOf([])).toBeUndefined();
  });
});

describe("foldUsage", () => {
  test("time-weighted memory over a steady series", () => {
    const rows = [u(0, 1000, 10), u(MIN, 1000, 10), u(2 * MIN, 4000, 40)];
    const s = foldUsage(rows, 0, 3 * MIN, GAP)!;

    expect(s.samples).toBe(3);
    expect(s.coveredMs).toBe(3 * MIN);
    expect(s.memKb.avg).toBeCloseTo(2000);
    expect(s.memKb.max).toBe(4000);
    expect(s.cpu.max).toBe(40);
    expect(s.last.rssKb).toBe(4000);
  });

  test("a gap is not filled in", () => {
    // server down for an hour between the two samples: the first counts for GAP only, so the average is not dragged to it
    const rows = [u(0, 1000), u(60 * MIN, 5000)];
    const s = foldUsage(rows, 0, 61 * MIN, GAP)!;

    expect(s.coveredMs).toBe(GAP + MIN);
    expect(s.memKb.avg).toBeCloseTo((1000 * GAP + 5000 * MIN) / (GAP + MIN));
  });

  test("samples outside the window are left out", () => {
    const s = foldUsage([u(0, 9000), u(10 * MIN, 1000), u(11 * MIN, 3000)], 5 * MIN, 12 * MIN, GAP)!;

    expect(s.samples).toBe(2);
    expect(s.memKb.max).toBe(3000);
  });

  test("an unsorted series folds the same", () => {
    const a = [u(0, 1000), u(MIN, 3000)];

    expect(foldUsage([...a].reverse(), 0, 2 * MIN, GAP)).toEqual(foldUsage(a, 0, 2 * MIN, GAP));
  });

  test("no samples is undefined", () => {
    expect(foldUsage([], 0, MIN, GAP)).toBeUndefined();
  });
});



