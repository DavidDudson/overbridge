import { describe, expect, test } from "bun:test";
import type { PrRow } from "../src/pr-rows";
import { Severity } from "../src/review-aggregate";
import { holdFindings } from "../src/review-held";
import { findingRows, labelWithFindings } from "../src/review-marks";
import { decorateRows, reviewWsFor } from "../src/review-rows";
import { envCell } from "../src/reviews-view";
import { ReviewStatus, type State } from "../src/state";

const row = (n: number): PrRow => ({ repo: "Acme/App", number: n, title: "t", url: "u", author: "a", draft: false, updatedAt: "2026-01-01T00:00:00Z" });
const state: Pick<State, "workspaces"> = { workspaces: { "review-app-1": { created: "x", repos: {}, review: { slug: "acme/app", pr: 1, status: ReviewStatus.Ready, since: "x" } }, other: { created: "x", repos: {} } } };
const held = holdFindings([{ severity: Severity.ChangeRequested, persona: "p", category: "c", file: "a.ts", line: 4, summary: "bad", detail: "", suggestion: "" }, { severity: Severity.Future, persona: "p", category: "c", file: "a.ts", line: 9, summary: "idea", detail: "", suggestion: "" }], { slug: "acme/app", pr: 1, head: "h", at: "t", summary: "" });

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

describe("diff markers", () => {
  test("lists a file's findings by line, kept ones filled and dropped ones hollow", () => {
    const rows = findingRows(held.findings, "a.ts", 60).map((r) => r.replace(/\x1b\[[0-9;]*m/g, "").trim());
    expect(rows[0]).toBe("◆ L4 change: bad");
    expect(rows[1]).toBe("◇ L9 later: idea");
    expect(findingRows(held.findings, "b.ts", 60)).toEqual([]);
  });

  test("the file list shows how many findings a file has", () => {
    expect(labelWithFindings("a.ts", held.findings, "a.ts")).toBe("a.ts ◆2");
    expect(labelWithFindings("b.ts", held.findings, "b.ts")).toBe("b.ts");
  });
});
