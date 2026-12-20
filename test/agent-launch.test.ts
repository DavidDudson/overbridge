import { describe, expect, test } from "bun:test";
import { launchFault } from "../src/agent-launch";
import { ancestry } from "../src/agent-supervisor";

describe("launch settings", () => {
  test("launchFault checks the shape stored in state", () => {
    expect(launchFault({ env: { A: "1" }, args: ["x"] })).toBeUndefined();
    expect(launchFault({ env: { A: 1 }, args: [] })).toContain("env");
    expect(launchFault({ env: {}, args: "x" })).toContain("args");
    expect(launchFault("x")).toBeDefined();
    expect(launchFault({ env: { OVERBRIDGE_NAME: "x" }, args: [] })).toContain("env");
  });
});

describe("process ancestry", () => {
  const parents = new Map([
    [50, 40],
    [40, 30],
    [30, 1],
    [7, 8],
    [8, 7],
  ]);

  const parentOf = (pid: number) => parents.get(pid);

  test("walks to pid 1 and stops on a loop", () => {
    expect(ancestry(50, parentOf)).toEqual([50, 40, 30]);
    expect(ancestry(7, parentOf)).toEqual([7, 8]);
    expect(ancestry(99, parentOf)).toEqual([99]);
  });
});
