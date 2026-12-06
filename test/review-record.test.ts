import { describe, expect, test } from "bun:test";
import { findingId, findingRecord, redactSummary, SUMMARY_MAX_CHARS } from "../src/review-record";

describe("redactSummary", () => {
  test("drops code fences and long code spans, keeps identifiers", () => {
    expect(redactSummary("uses `readFile` then ```ts\nconst secret = 1;\n``` here")).toBe("uses `readFile` then … here");
    expect(redactSummary(`wraps \`${"x".repeat(60)}\` badly`)).toBe("wraps … badly");
  });

  test("blanks secrets the way history does for a command", () => {
    expect(redactSummary("calls https://user:pw@host/x with API_TOKEN=abc123")).not.toMatch(/pw@|abc123/);
    expect(redactSummary("sends Authorization: Bearer abcdef")).not.toContain("abcdef");
  });

  test("one line, cut at the limit", () => {
    expect(redactSummary("a\n\nb")).toBe("a b");
    expect(redactSummary("x".repeat(500))).toHaveLength(SUMMARY_MAX_CHARS);
  });
});

describe("findingRecord", () => {
  const f = { persona: "security", severity: "change-requested", category: "authz", file: "src/a.ts", line: 4, summary: "missing check" };

  test("has a stable id and only the summary, never detail or suggestion", () => {
    // a full finding carries detail and suggestion: the record's input type has no room for them, so spread them in through a wider object
    const full: typeof f & { detail: string; suggestion: string } = { ...f, detail: "SECRET CODE", suggestion: "fix" };
    const r = findingRecord(full, "open");
    expect(r).toEqual({ id: findingId("security", "change-requested", "src/a.ts", 4), severity: "change-requested", category: "authz", file: "src/a.ts", line: 4, summary: "missing check", outcome: "open" });
    expect(JSON.stringify(r)).not.toContain("SECRET CODE");
  });

  test("the id differs by reviewer, severity, file and line", () => {
    const ids = new Set([findingId("a", "nit", "f", 1), findingId("b", "nit", "f", 1), findingId("a", "future", "f", 1), findingId("a", "nit", "g", 1), findingId("a", "nit", "f", 2)]);
    expect(ids.size).toBe(5);
  });
});
