import { describe, expect, test } from "bun:test";
import { Severity, type RankedFinding } from "../src/review-aggregate";
import { commentBody, holdFindings, keptFindings, parseHeld, toggled } from "../src/review-held";

const f = (severity: Severity, file = "a.ts"): RankedFinding => ({ severity, persona: "security", category: "c", file, line: 3, summary: "s", detail: "d", suggestion: "fix it" });
const held = () => holdFindings([f(Severity.ChangeRequested), f(Severity.Nit), f(Severity.Future)], { slug: "acme/app", pr: 1, head: "abc", at: "t", summary: "ok" });

describe("held feedback", () => {
  test("keeps change-requested and nits by default, not ideas for later", () => {
    expect(held().findings.map((x) => x.keep)).toEqual([true, true, false]);
  });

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
