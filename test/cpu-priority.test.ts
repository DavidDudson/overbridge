import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { classTarget, classTargets, DEFAULT_CLASSES, defaultNice } from "../src/check-priority";
import { readPriorityReport, readPriorityReportCached } from "../src/cpu-priority";

describe("class targets", () => {
  test("classes without a nice spread by rank from 1, so the multiplexer's 0 stays above them all", () => {
    expect([0, 1, 2, 9].map(defaultNice)).toEqual([1, 5, 9, 19]);
    expect(classTargets(DEFAULT_CLASSES)).toEqual([
      { name: "high", nice: 1, background: false },
      { name: "normal", nice: 5, background: false },
      { name: "low", nice: 9, background: true },
    ]);
  });

  test("a class's own nice wins, and an unknown name gets the default class's target", () => {
    const classes = [{ name: "hot", icon: "a", nice: 2 }, { name: "cold", icon: "b", background: true }];
    expect(classTarget(classes, "hot")).toEqual({ name: "hot", nice: 2, background: false });
    expect(classTarget(classes, "gone")).toEqual({ name: "hot", nice: 2, background: false });
    expect(classTarget(classes, "cold")).toEqual({ name: "cold", nice: 5, background: true });
  });

});

describe("report file", () => {
  let dir: string;

  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "cpu-priority-"));
  });

  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  test("a missing or bad file reads as empty, and a bad entry is dropped", () => {
    const file = join(dir, "r.json");
    const entry = { class: "low", nice: 9, background: true, procs: 1, stuck: 0, backgroundPids: [7] };
    expect(readPriorityReport(file)).toEqual({ at: 0, workspaces: {} });
    writeFileSync(file, JSON.stringify({ at: 3, workspaces: { a: entry } }) + "\n");
    expect(readPriorityReport(file)).toEqual({ at: 3, workspaces: { a: entry } });
    writeFileSync(file, "{ nope");
    expect(readPriorityReport(file)).toEqual({ at: 0, workspaces: {} });
    expect(readPriorityReportCached(file)).toEqual({ at: 0, workspaces: {} });
    writeFileSync(file, JSON.stringify({ at: 1, workspaces: { a: { class: "x" }, b: entry } }));
    expect(Object.keys(readPriorityReport(file).workspaces)).toEqual(["b"]);
  });

  test("the cached reader follows each rewrite", () => {
    const file = join(dir, "c.json");
    expect(readPriorityReportCached(file)).toEqual({ at: 0, workspaces: {} });
    writeFileSync(file, JSON.stringify({ at: 1, workspaces: {} }));
    expect(readPriorityReportCached(file).at).toBe(1);
    writeFileSync(file, JSON.stringify({ at: 2, workspaces: {} }));
    expect(readPriorityReportCached(file).at).toBe(2);
  });
});
