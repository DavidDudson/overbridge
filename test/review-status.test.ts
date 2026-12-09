import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expectedOutputs, panelStatus, reviewStatus } from "../src/review-status";

const plan = { personas: [{ name: "tests" }, { name: "readability" }], codeReview: true, coderabbit: true };

describe("panelStatus", () => {
  test("lists the reviewers in panel order", () => {
    expect(expectedOutputs(plan)).toEqual(["tests", "readability", "code-review", "coderabbit-cli"]);
  });

  test("splits done from pending", () => {
    const s = panelStatus(plan, (n) => n === "tests" || n === "code-review");

    expect(s.done).toEqual(["tests", "code-review"]);
    expect(s.pending).toEqual(["readability", "coderabbit-cli"]);
    expect(s.complete).toBe(false);
  });

  test("complete when none pending", () => {
    expect(panelStatus(plan, () => true).complete).toBe(true);
  });

  test("an empty plan is never complete", () => {
    expect(panelStatus({}, () => true)).toEqual({ expected: [], done: [], pending: [], complete: false });
  });
});

describe("reviewStatus", () => {
  const withDir = (fn: (dir: string) => void) => {
    const dir = mkdtempSync(join(tmpdir(), "review-status-"));

    try {
      fn(dir);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  };

  test("an empty file is not done", () => {
    withDir((dir) => {
      writeFileSync(join(dir, "plan.json"), JSON.stringify({ personas: [{ name: "a" }, { name: "b" }] }));
      writeFileSync(join(dir, "a.json"), "{}");
      writeFileSync(join(dir, "b.json"), "");

      expect(reviewStatus(dir)).toEqual({ expected: ["a", "b"], done: ["a"], pending: ["b"], complete: false });
    });
  });

  test("a corrupt or non-object plan names the file and the fix", () => {
    withDir((dir) => {
      writeFileSync(join(dir, "plan.json"), '{"personas":');

      expect(() => reviewStatus(dir)).toThrow("is not valid JSON");

      writeFileSync(join(dir, "plan.json"), "null");

      expect(() => reviewStatus(dir)).toThrow("is not a plan object");
    });
  });

  test("no plan names the fix", () => {
    withDir((dir) => {
      expect(() => reviewStatus(dir)).toThrow("review plan --out");
    });
  });
});
