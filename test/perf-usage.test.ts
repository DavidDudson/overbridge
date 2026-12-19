import { describe, expect, test } from "bun:test";
import { renderMachine, renderUsage, sparkline } from "../src/perf-usage";

const strip = (s: string) => Bun.stripANSI(s);

describe("usage view", () => {
  test("says why it is empty", () => {
    expect(renderUsage([], { selected: 0, offset: 0, height: 20, width: 100, windowLabel: "1d", windowMs: undefined, sort: undefined }).map(strip).join("\n")).toContain("no samples yet");
  });
});

describe("machine view", () => {
  test("says why it is empty", () => {
    expect(renderMachine(undefined, { height: 20, width: 100, windowLabel: "1d" }).map(strip).join("\n")).toContain("no machine samples yet");
  });

  test("sparkline scales, blanks a gap and averages down to the cells it has", () => {
    expect(sparkline([0, 50, 100, null], 100, 10)).toBe("▁▅█ ");
    expect(sparkline([0, 100, 0, 100], 100, 2)).toBe("▅▅");
    expect(sparkline([0, 0, 100, 100], 100, 2)).toBe("▁█");
    expect(sparkline([null, null, 100, 100], 100, 2)).toBe(" █");
  });
});
