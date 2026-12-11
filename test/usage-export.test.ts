import { describe, expect, test } from "bun:test";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileStore } from "../src/history";
import { historyReport } from "../src/history-cli";
import { buildExport } from "../src/stats-export";
import { type LimitExportLine, usageExportLines } from "../src/usage-export";
import { type Series } from "../src/usage-stats";

const MIN = 60_000;
const GAP = 150_000;

const series: Series = {
  workspaces: new Map([
    ["b", [{ kind: "usage-sample", at: 0, rssKb: 1000, cpu: 10, procs: 3 }, { kind: "usage-sample", at: MIN, rssKb: 3000, cpu: 30, procs: 4 }]],
    ["a", [{ kind: "usage-sample", at: 0, rssKb: 500, cpu: 1, procs: 1 }]],
  ]),
  limits: [
    { kind: "limit-sample", at: 0, fiveHour: { pct: 40, resetsAt: 18_000 }, weekly: { pct: 10, resetsAt: 604_800 } },
    { kind: "limit-sample", at: MIN, fiveHour: { pct: 50, resetsAt: 18_000 } },
  ],
  machine: [
    { kind: "machine-sample", at: 0, memUsedPercent: 50, memAvailKb: 500, memTotalKb: 1000, swapUsedPercent: 0 },
    { kind: "machine-sample", at: MIN, cpu: 40, load1: 1.5, memUsedPercent: 70, memAvailKb: 300, memTotalKb: 1000, swapUsedPercent: 5, psiMemory: 20 },
  ],
};

describe("usageExportLines", () => {
  const lines = usageExportLines(series, 2 * MIN, undefined, GAP);

  test("a usage line per workspace by name, then the machine", () => {
    expect(lines.map((l) => Object.keys(l)[0])).toEqual(["usage", "usage", "machine", "limit", "limit"]);
    expect(lines[0]).toMatchObject({ usage: { workspace: "a", samples: 1, processes_max: 1 } });
    expect(lines[1]).toEqual({ usage: { workspace: "b", samples: 2, covered_ms: 2 * MIN, memory_kb: { avg: 2000, p95: 3000, max: 3000 }, cpu_percent: { avg: 20, p95: 30, max: 30 }, processes_max: 4, last_seen: new Date(MIN).toISOString() } });
  });

  test("the machine line keeps only the measures it has", () => {
    expect(lines[2]).toEqual({ machine: { samples: 2, covered_ms: 2 * MIN, pressure_ms: MIN, cpu_percent: { avg: 40, p95: 40, max: 40 }, load1: { avg: 1.5, p95: 1.5, max: 1.5 }, memory_used_percent: { avg: 60, p95: 70, max: 70 }, swap_used_percent: { avg: 2.5, p95: 5, max: 5 }, memory_available_min_kb: 300, memory_total_kb: 1000, last_seen: new Date(MIN).toISOString() } });
  });

  test("a limit line per window with the burn and projection", () => {
    // SAFETY: lines 3 and 4 are the limit lines the export wrote above, asserted by their `limit` fields below
    const [session, weekly] = lines.slice(3) as LimitExportLine[];

    expect(session!.limit).toMatchObject({ window: "session", samples: 2, percent_used: { avg: 45, max: 50 }, current_percent: 50, resets_at: new Date(18_000_000).toISOString(), windows: 1, hits_limit: false });
    expect(weekly!.limit).toMatchObject({ window: "weekly", samples: 1, current_percent: 10 });
    expect(weekly!.limit.burn_percent_per_hour).toBeUndefined();
  });

  test("a window leaves out older samples", () => {
    expect(usageExportLines(series, 2 * MIN, MIN, GAP).filter((l) => "usage" in l)).toHaveLength(1);
  });

  test("none, no lines", () => {
    expect(usageExportLines({ workspaces: new Map(), machine: [], limits: [] }, MIN, undefined, GAP)).toEqual([]);
  });
});

describe("buildExport", () => {
  test("adds the lines after the reviewers only with a usage source", () => {
    const base = { workspaces: [], now: 2 * MIN };

    expect(buildExport(base)).toHaveLength(1);
    expect(buildExport({ ...base, usage: { series, gapMs: GAP } }).slice(1).map((l) => Object.keys(l)[0])).toEqual(["usage", "usage", "machine", "limit", "limit"]);
  });
});

describe("history --by usage|machine", () => {
  const store = fileStore(mkdtempSync(join(tmpdir(), "usage-report-")));
  const deps = { usage: { series: () => series, gapMs: GAP } };
  const run = (by: string, json = false, ws?: string) => historyReport({ by, idle: false, json, ws }, store, deps, 2 * MIN);

  test("a table of workspaces", () => {
    const text = run("usage");

    expect(text.split("\n")[0]).toContain("workspace");
    expect(text).toContain("b ");
    expect(run("usage", false, "a")).not.toContain("\nb ");
  });

  test("json rows", () => {
    expect(JSON.parse(run("usage", true)).map((r: { ws: string }) => r.ws)).toEqual(["b", "a"]);
  });

  test("the machine summary and its json", () => {
    expect(run("machine")).toContain("under pressure");
    expect(JSON.parse(run("machine", true)).stats.samples).toBe(2);
  });

  test("says when there is nothing", () => {
    expect(historyReport({ by: "usage", idle: false, json: false }, store, {}, MIN)).toBe("no usage samples yet");
    expect(historyReport({ by: "machine", idle: false, json: false }, store, {}, MIN)).toContain("no machine samples yet");
  });
});
