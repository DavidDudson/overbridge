import { describe, expect, test } from "bun:test";
import type { PrRow } from "../src/pr-rows";
import { Severity, type RankedFinding } from "../src/review-types";
import type { Held } from "../src/review-held";
import { decorateRows, reviewWsFor } from "../src/review-rows";
import { envCell } from "../src/reviews-view";
import { ReviewStatus, type State } from "../src/state";

const row = (n: number): PrRow => ({ repo: "Acme/App", number: n, title: "t", url: "u", author: "a", draft: false, updatedAt: "2026-01-01T00:00:00Z" });
const state: Pick<State, "workspaces"> = { workspaces: { "review-app-1": { created: "x", repos: {}, review: { slug: "acme/app", pr: 1, status: ReviewStatus.Ready, since: "x" } }, other: { created: "x", repos: {} } } };
/** The held review for `findings` as `review hold` writes it: ids by position, everything but ideas for later kept. */

const hold = (findings: readonly RankedFinding[], ctx: { slug: string; pr: number; head: string; at: string; summary: string }): Held => ({
  ...ctx,
  findings: findings.map((x, id) => ({ id, severity: x.severity, persona: x.persona, file: x.file, line: x.line, summary: x.summary, detail: x.detail, suggestion: x.suggestion, keep: x.severity !== Severity.Future })),
});

const held = hold([{ severity: Severity.ChangeRequested, persona: "p", category: "c", file: "a.ts", line: 4, summary: "bad", detail: "", suggestion: "" }, { severity: Severity.Future, persona: "p", category: "c", file: "a.ts", line: 9, summary: "idea", detail: "", suggestion: "" }], { slug: "acme/app", pr: 1, head: "h", at: "t", summary: "" });

describe("review rows", () => {
  test("matches a request to its environment, ignoring case", () => {
    expect(reviewWsFor(state, row(1))).toBe("review-app-1");
    expect(reviewWsFor(state, row(2))).toBeUndefined();
  });

  test("attaches status and held counts to the matching row only", () => {
    const [a, b] = decorateRows([row(1), row(2)], state, () => held);
    expect(a!.review).toEqual({ status: "ready", kept: 1, total: 2 });
    expect(b!.review).toBeUndefined();
  });

  test("a prepared review with no held file shows 0/0", () => {
    expect(decorateRows([row(1)], state, () => undefined)[0]!.review).toEqual({ status: "ready", kept: 0, total: 0 });
  });

  test("the review column", () => {
    expect(envCell(row(1), 0, false).text).toBe("");
    expect(envCell({ ...row(1), review: { status: "ready", kept: 2, total: 5 } }, 0, false).text).toBe("● 2/5");
    expect(envCell({ ...row(1), review: { status: "preparing", kept: 0, total: 0 } }, 0, false).text).toContain("prep");
    expect(envCell({ ...row(1), review: { status: "posted", kept: 0, total: 0 } }, 0, false).text).toBe("✓ posted");
  });
});
