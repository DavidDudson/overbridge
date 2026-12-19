import { expect, test } from "bun:test";
import { alternate, compare, cpuPercent, parseFirstFrame, parseRenderStats, percentile, withinCeiling } from "../tools/gui-bench-lib";

const GATE = { relative: 0.1, floor: 20 };

test("the first frame is read from the line the window prints", () => {
  expect(parseFirstFrame("noise\nfirst_frame_ms=211.4\nmore")).toBe(211.4);
  expect(parseFirstFrame("first_frame_ms=oops")).toBeUndefined();
  expect(parseFirstFrame("")).toBeUndefined();
});

test.each([
  { values: [], p: 50, want: 0 },
  { values: [5], p: 95, want: 5 },
  { values: [4, 1, 3, 2], p: 50, want: 2.5 },
  { values: [10, 20, 30, 40, 50], p: 25, want: 20 },
])("percentile $p of $values is $want", ({ values, p, want }) => {
  expect(percentile(values, p)).toBe(want);
});

test.each([
  { name: "same build", base: [200, 202, 198], head: [201, 199, 203], regressed: false },
  { name: "within the floor", base: [100, 100, 100], head: [118, 118, 118], regressed: false },
  { name: "over the floor and the share", base: [200, 200, 200], head: [260, 260, 260], regressed: true },
  { name: "noisy base widens the gate", base: [100, 200, 300], head: [260, 260, 260], regressed: false },
  { name: "faster is never a regression", base: [300, 300, 300], head: [100, 100, 100], regressed: false },
])("$name", ({ base, head, regressed }) => {
  expect(compare("first frame", base, head, GATE).regressed).toBe(regressed);
});

test("the render counts are read from the lines the window prints", () => {
  expect(parseRenderStats("x\nidle_renders=3\nrender_p95_us=420\n")).toEqual({ idleRenders: 3, renderP95Us: 420 });
  expect(parseRenderStats("idle_renders=3")).toBeUndefined();
  expect(parseRenderStats("idle_renders=a\nrender_p95_us=1")).toBeUndefined();
});

test.each([
  { head: 0, regressed: false },
  { head: 30, regressed: false },
  { head: 31, regressed: true },
])("$head idle renders against a ceiling of 30 regressed: $regressed", ({ head, regressed }) => {
  expect(withinCeiling("idle renders", head, 30).regressed).toBe(regressed);
});

test("arms alternate and the first arm leads", () => {
  expect(alternate(2, "a", "b")).toEqual(["a", "b", "a", "b"]);
});

test("cpu percent is ticks over time", () => {
  expect(cpuPercent(100, 108, 100, 80)).toBeCloseTo(0.1, 5);
  expect(cpuPercent(0, 5, 100, 0)).toBe(0);
});
