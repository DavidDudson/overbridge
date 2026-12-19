import { describe, expect, test } from "bun:test";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { newErrorCount } from "../src/engine-error-stats";
import { errorHint, hintText } from "../src/error-hint";
import { fileStore, type EngineErrorRecord, type HistoryRecord } from "../src/history";

const rec = (at: number, fp: string, over: Partial<EngineErrorRecord> = {}): EngineErrorRecord => ({ kind: "engine-error", at, fp, component: "server", message: "boom " + fp, count: 1, ...over });

const records: HistoryRecord[] = [rec(10, "a"), rec(20, "a", { count: 4, ws: "w1", stack: "Error: boom\n at f" }), rec(15, "b", { component: "watch", fatal: true, ws: "w2" }), rec(5, "old")];

describe("errorRows", () => {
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
