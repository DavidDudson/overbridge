import { describe, expect, test } from "bun:test";
import { aggregate, parseResult, type PlanLike } from "../src/review-aggregate";

interface Over {
  severity?: string;
  file?: string;
  line?: number;
  detail?: string;
}

interface Extra {
  inScope?: boolean;
  status?: string;
  reason?: string;
}

const finding = (over: Over = {}) => ({ severity: "nit", category: "x", file: "src/a.ts", line: 10, summary: "s", detail: "d", suggestion: "fix", ...over });
const out = (persona: string, findings: unknown[] = [], extra: Extra = {}) => ({ file: `${persona}.json`, text: JSON.stringify({ persona, inScope: true, findings, ...extra }) });
const PLAN: PlanLike = { personas: [{ name: "security" }], skipped: [], codeReview: true, coderabbit: true };

describe("parseResult status", () => {
  test("reads a reviewer's own status, reason and time", () => {
    const { result } = parseResult("coderabbit-cli.json", JSON.stringify({ persona: "coderabbit-cli", inScope: false, status: "skipped", reason: "not on PATH", ms: 5, findings: [] }));
    expect(result).toMatchObject({ name: "coderabbit-cli", status: "skipped", reason: "not on PATH", ms: 5 });
    expect(parseResult("a.json", JSON.stringify({ persona: "a", status: "weird", findings: [] })).result?.status).toBeUndefined();
  });
});

describe("aggregate with coderabbit-cli", () => {
  test("its findings are ranked after code-review's within a tier and keep the full text", () => {
    const r = aggregate({ own: true, plan: PLAN, copilot: "", outputs: [out("coderabbit-cli", [finding({ file: "z.ts", detail: "long recommendation" })]), out("code-review", [finding({ file: "y.ts" })]), out("security", [finding({ file: "x.ts" })])] });
    expect(r.findings.map((f) => f.persona)).toEqual(["security", "code-review", "coderabbit-cli"]);
    expect(r.findings[2]?.detail).toBe("long recommendation");
  });

  test("drops a coderabbit finding a persona or code-review already made, and says so", () => {
    const r = aggregate({
      own: true,
      plan: PLAN,
      copilot: "",
      outputs: [out("security", [finding({ line: 10, severity: "change-requested" })]), out("code-review", [finding({ file: "b.ts", line: 5, severity: "change-requested" })]), out("coderabbit-cli", [finding({ line: 12 }), finding({ file: "b.ts", line: 6 }), finding({ file: "c.ts", line: 1 })])],
    });

    expect(r.findings.filter((f) => f.persona === "coderabbit-cli").map((f) => f.file)).toEqual(["c.ts"]);
    expect(r.dropped.coderabbit).toBe(2);
    expect(r.notes).toContain("Dropped 2 coderabbit-cli findings another reviewer already made.");
    expect(r.tally.find((t) => t.name === "coderabbit-cli")?.findings?.map((f) => f.outcome)).toEqual(["duplicate", "duplicate", "open"]);
  });

  test("two nearby findings from one external reviewer are both kept", () => {
    const r = aggregate({ own: true, plan: PLAN, copilot: "", outputs: [out("security"), out("code-review", [finding({ line: 40 }), finding({ line: 42 })]), out("coderabbit-cli")] });

    expect(r.findings.filter((f) => f.persona === "code-review")).toHaveLength(2);
    expect(r.dropped.codeReview).toBe(0);
  });

  test("a skipped, timed-out or failed run shows its reason in the table and the tally, never as ran", () => {
    for (const [status, label] of [["skipped", "skipped (CLI not installed)"], ["timed-out", "timed out (CLI not installed)"], ["failed", "failed (CLI not installed)"]] as const) {
      const r = aggregate({ own: true, plan: PLAN, copilot: "", outputs: [out("security"), out("code-review"), out("coderabbit-cli", [], { inScope: status !== "skipped", status, reason: "CLI not installed" })] });
      const row = r.table.split("\n").find((l) => l.startsWith("coderabbit-cli"));
      expect(row).toContain(label);
      expect(r.tally.find((t) => t.name === "coderabbit-cli")?.status).toBe(status);
    }
  });

  test("a planned coderabbit-cli that left no file is a failed reviewer, and a plan without it does not expect one", () => {
    const missing = aggregate({ own: true, plan: PLAN, copilot: "", outputs: [out("security"), out("code-review")] });
    expect(missing.tally.find((t) => t.name === "coderabbit-cli")?.status).toBe("failed");
    expect(missing.table).toContain("coderabbit-cli");
    const off = aggregate({ own: true, plan: { ...PLAN, coderabbit: false }, copilot: "", outputs: [out("security"), out("code-review")] });
    expect(off.tally.some((t) => t.name === "coderabbit-cli")).toBe(false);
    expect(off.table).not.toContain("coderabbit-cli");
  });

  test("an ok run with no findings is ran (clean)", () => {
    const r = aggregate({ own: true, plan: PLAN, copilot: "", outputs: [out("security"), out("code-review"), out("coderabbit-cli", [], { status: "ok" })] });
    expect(r.table.split("\n").find((l) => l.startsWith("coderabbit-cli"))).toContain("ran (clean)");
  });
});
