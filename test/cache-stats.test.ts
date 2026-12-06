import { describe, expect, test } from "bun:test";
import { cacheLines, cacheTallies } from "../src/cache-stats";
import type { CheckRecord, HistoryRecord } from "../src/history";

const run = (command: string, runMs: number, nx?: CheckRecord["nx"]): HistoryRecord => {
  const record: CheckRecord = { kind: "check", at: 1, repo: "r", command, cls: "test", queuedMs: 0, runMs, exit: 0 };

  if (nx) record.nx = nx;

  return record;
};

describe("cacheTallies", () => {
  test("sums cache results and start-up per command, leaves out runs with no nx field, and counts the daemon", () => {
    const records = [
      run("nx run-many", 10_000, { hit: 3, miss: 1, replay: 0, startupMs: 2_000, daemon: false }),
      run("nx run-many", 20_000, { hit: 0, miss: 4, replay: 1, startupMs: 4_000 }),
      run("nx run-many", 5_000),
      run("nx affected", 1_000, { hit: 1, miss: 0, replay: 0 }),
    ];

    const [many, affected] = cacheTallies(records);

    expect(many).toMatchObject({ command: "nx run-many", runs: 2, hit: 3, miss: 5, replay: 1, startupMs: 3_000, runMs: 30_000, startupTotalMs: 6_000, daemon: { on: 0, off: 1, unknown: 1 } });
    expect(affected).toMatchObject({ command: "nx affected", runs: 1, startupMs: 0 });
  });

  test("the hit rate counts replays as hits, and the start-up share and daemon counts show", () => {
    const text = cacheLines([run("nx run-many", 10_000, { hit: 1, miss: 2, replay: 1, startupMs: 1_000, daemon: true })]).join("\n");

    expect(text).toContain(" 50%");
    expect(text).toContain("10%");
    expect(text).toContain("1/0/0");
  });

  test("says when nothing was recorded", () => {
    expect(cacheLines([]).join("\n")).toContain("no Nx runs recorded yet");
  });
});
