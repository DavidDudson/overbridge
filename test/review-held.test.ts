import { describe, expect, test } from "bun:test";
import { Severity, type RankedFinding } from "../src/review-types";
import { commentBody, type Held, keptFindings, parseHeld, toggled } from "../src/review-held";

const f = (severity: Severity, file = "a.ts"): RankedFinding => ({ severity, persona: "security", category: "c", file, line: 3, summary: "s", detail: "d", suggestion: "fix it" });
/** The held review for `findings` as `review hold` writes it: ids by position, everything but ideas for later kept. */

const hold = (findings: readonly RankedFinding[], ctx: { slug: string; pr: number; head: string; at: string; summary: string }): Held => ({
  ...ctx,
  findings: findings.map((x, id) => ({ id, severity: x.severity, persona: x.persona, file: x.file, line: x.line, summary: x.summary, detail: x.detail, suggestion: x.suggestion, keep: x.severity !== Severity.Future })),
});

const held = () => hold([f(Severity.ChangeRequested), f(Severity.Nit), f(Severity.Future)], { slug: "acme/app", pr: 1, head: "abc", at: "t", summary: "ok" });

describe("held feedback", () => {
  test("toggles one finding, or all", () => {
    expect(toggled(held(), [2]).findings.map((x) => x.keep)).toEqual([true, true, true]);
    expect(toggled(held(), "all").findings.every((x) => x.keep)).toBe(true);
    expect(toggled(toggled(held(), "all"), "all").findings.some((x) => x.keep)).toBe(false);
    expect(toggled(held(), "all", false).findings.some((x) => x.keep)).toBe(false);
  });

  test("keptFindings returns what would be posted", () => {
    expect(keptFindings(toggled(held(), [0])).map((x) => x.id)).toEqual([1]);
  });

  test("comment body carries the tier, summary, detail and suggestion", () => {
    expect(commentBody(held().findings[0]!)).toBe("**Change requested** · s\n\nd\n\nSuggestion: fix it");
  });

  test("round-trips through its file text and rejects junk", () => {
    expect(parseHeld(JSON.stringify(held()))).toEqual(held());
    expect(parseHeld("nope")).toBeUndefined();
    expect(parseHeld("{}")).toBeUndefined();
  });
});
