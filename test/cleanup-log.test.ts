import { describe, expect, test } from "bun:test";
import { appendCleanup, CleanupCause, CLEANUP_LOG_LIMIT, CleanupOutcome, type CleanupRecord } from "../src/cleanup-log";

const MINUTE_MS = 60_000;
const NOW_MS = Date.parse("2026-11-10T12:00:00Z");

const record = (ws: string, agoMs = MINUTE_MS, outcome: CleanupOutcome = CleanupOutcome.Removed, cause: CleanupCause = CleanupCause.Cleanup): CleanupRecord => ({
  ws,
  label: `#${ws} fix the thing`,
  atMs: NOW_MS - agoMs,
  outcome,
  cause,
});

describe("appendCleanup", () => {
  test("keeps the newest records only", () => {
    const log = Array.from({ length: CLEANUP_LOG_LIMIT }, (_, i) => record(String(i)));
    const out = appendCleanup(log, record("new"));
    expect(out).toHaveLength(CLEANUP_LOG_LIMIT);
    expect(out[0]!.ws).toBe("1");
    expect(out.at(-1)!.ws).toBe("new");
  });
});
