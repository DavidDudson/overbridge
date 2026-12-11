import { describe, expect, test } from "bun:test";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { errorRows, newErrorCount } from "../src/engine-error-stats";
import { emptyTokens } from "../src/usage";
import { errorHint, hintText } from "../src/error-hint";
import { fileStore, type EngineErrorRecord, type HistoryRecord } from "../src/history";
import { historyReport } from "../src/history-cli";
import { buildExport, errorExportLines } from "../src/stats-export";

const rec = (at: number, fp: string, over: Partial<EngineErrorRecord> = {}): EngineErrorRecord => ({ kind: "engine-error", at, fp, component: "server", message: "boom " + fp, count: 1, ...over });

const records: HistoryRecord[] = [rec(10, "a"), rec(20, "a", { count: 4, ws: "w1", stack: "Error: boom\n at f" }), rec(15, "b", { component: "watch", fatal: true, ws: "w2" }), rec(5, "old")];

describe("errorRows", () => {
  test("one row per fingerprint, most occurrences first, summed and bounded by the window", () => {
    const rows = errorRows(records, 8);

    expect(rows.map((r) => [r.fp, r.count])).toEqual([["a", 5], ["b", 1]]);
    expect(rows[0]).toMatchObject({ firstAt: 10, lastAt: 20, workspaces: ["w1"], stack: "Error: boom\n at f", fatal: false });
    expect(rows[1]).toMatchObject({ fatal: true, component: "watch" });
  });

  test("ignores other record kinds", () => {
    expect(errorRows([{ kind: "usage", at: 1, ...emptyTokens(), input: 0, output: 0, cacheCreate: 0, cacheRead: 0, calls: 0, models: {}, lastContext: 0, peakContext: 0, sidechainCalls: 0 }])).toEqual([]);
  });
});

describe("new errors", () => {
  test("counts occurrences after the seen time", () => {
    expect(newErrorCount(records, 12)).toBe(5);
    expect(newErrorCount(records, 20)).toBe(0);
  });

  test("hint text and store hint", () => {
    expect(hintText(0)).toBeUndefined();
    expect(hintText(1)).toContain("1 new internal error:");
    expect(hintText(3)).toContain("3 new internal errors");

    const dir = mkdtempSync(join(tmpdir(), "err-hint-"));
    const store = fileStore(dir);

    for (const r of records) store.append("@engine", r);

    const day = 24 * 3_600_000;

    expect(errorHint(store, 12, 100)).toContain("5 new");
    expect(errorHint(store, 25, 100)).toBeUndefined();
    // errors older than a day never raise it
    expect(errorHint(store, 0, 10 * day)).toBeUndefined();
  });
});

describe("export and history --by errors", () => {
  test("error lines come after the denial lines and carry the fingerprint", () => {
    const lines = errorExportLines(records, 8);

    expect(lines[0]).toMatchObject({ error: { component: "server", fingerprint: "a", count: 5, workspaces: 1, workspace_names: ["w1"], fatal: false, first_seen: new Date(10).toISOString() } });
    expect(lines[1]!.error.fatal).toBe(true);

    const built = buildExport({ workspaces: [], now: 1000, errors: records });

    expect(built.map((l) => Object.keys(l)[0])).toEqual(["overbridge_export_version", "error", "error", "error"]);
    expect(buildExport({ workspaces: [], now: 1000 })).toHaveLength(1);
  });

  test("the text table, json rows and the empty case", () => {
    const store = fileStore(mkdtempSync(join(tmpdir(), "err-report-")));
    const deps = { errors: () => records };
    const text = historyReport({ by: "errors", idle: false, json: false }, store, deps, 100);

    expect(text).toContain("boom a");
    expect(text.split("\n")[0]).toContain("server");
    expect(JSON.parse(historyReport({ by: "errors", idle: false, json: true }, store, deps, 100)).map((r: { fp: string }) => r.fp)).toEqual(["a", "b", "old"]);
    expect(historyReport({ by: "errors", idle: false, json: false }, store, {}, 100)).toBe("no internal errors recorded");
  });

  test("json rows keep the top frame and leave the stack out, so a week of errors fits one tool reply", () => {
    const store = fileStore(mkdtempSync(join(tmpdir(), "err-report-")));
    const [first] = JSON.parse(historyReport({ by: "errors", idle: false, json: true }, store, { errors: () => records }, 100));

    expect(first.fp).toBe("a");
    expect(first.stack).toBeUndefined();
  });
});
