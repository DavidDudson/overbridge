import { describe, expect, test } from "bun:test";
import { aggregate, parseCopilot, parseResult, Severity, similarText, type PlanLike } from "../src/review-aggregate";

interface Over {
  severity?: string;
  file?: string;
  line?: number;
  summary?: string;
}

const finding = (over: Over = {}) => ({ severity: "nit", category: "x", file: "src/a.ts", line: 10, summary: "s", detail: "d", suggestion: "fix", ...over });
const out = (persona: string, findings: unknown[] = [], inScope = true) => ({ file: `${persona}.json`, text: JSON.stringify({ persona, inScope, findings }) });

const PLAN: PlanLike = { personas: [{ name: "security" }, { name: "readability" }, { name: "comments" }], skipped: [{ name: "database", reason: "no migration changes" }], codeReview: true };

describe("parseResult", () => {
  test("reads a persona output, stripping the persona- prefix and a code fence", () => {
    const text = "```json\n" + JSON.stringify({ persona: "persona-security", inScope: true, findings: [finding()] }) + "\n```";
    const { result, problems } = parseResult("persona-security.json", text);
    expect(problems).toEqual([]);
    expect(result?.name).toBe("security");
    expect(result?.findings[0]).toMatchObject({ severity: "nit", file: "src/a.ts", line: 10 });
  });

  test("bad JSON and a wrong shape are unparsed; a finding with a bad severity is reported and skipped", () => {
    expect(parseResult("a.json", "{nope").problems).toEqual(["not valid JSON"]);
    expect(parseResult("a.json", "[]").result).toBeUndefined();
    const { result, problems } = parseResult("a.json", JSON.stringify({ persona: "readability", findings: [finding({ severity: "huge" }), finding()] }));
    expect(result?.findings).toHaveLength(1);
    expect(problems[0]).toContain("finding 1");
  });
});

describe("parseCopilot", () => {
  test("inline comments have a file and line; review bodies do not", () => {
    const text = ['{"path":"src/a.ts","line":4,"body":"x"}', '{"path":null,"line":null,"body":"review"}', "not json", ""].join("\n");
    expect(parseCopilot(text)).toEqual({ inline: [{ path: "src/a.ts", line: 4 }], bodies: 1 });
  });
});

describe("aggregate", () => {
  test("ranks change-requested, then nit, then future, grouped by the plan's persona order", () => {
    const r = aggregate({
      own: true,
      plan: PLAN,
      copilot: "",
      outputs: [
        out("readability", [finding({ severity: "nit", file: "b.ts" })]),
        out("security", [finding({ severity: "future", file: "c.ts" }), finding({ severity: "change-requested", file: "a.ts" }), finding({ severity: "nit", file: "d.ts" })]),
      ],
    });

    expect(r.findings.map((f) => [f.severity, f.persona, f.file])).toEqual([
      [Severity.ChangeRequested, "security", "a.ts"],
      [Severity.Nit, "security", "d.ts"],
      [Severity.Nit, "readability", "b.ts"],
      [Severity.Future, "security", "c.ts"],
    ]);
  });

  test("a code-review finding near a persona's finding on the same file is dropped", () => {
    const r = aggregate({
      own: true,
      copilot: "",
      outputs: [out("security", [finding({ line: 10 })]), out("code-review", [finding({ line: 12, summary: "dup" }), finding({ line: 40, summary: "far" }), finding({ file: "other.ts", line: 10, summary: "other" })])],
    });

    expect(r.findings.filter((f) => f.persona === "code-review").map((f) => f.summary)).toEqual(["other", "far"]);
    expect(r.dropped.codeReview).toBe(1);
  });

  test("a finding Copilot already raised on the same lines is dropped and counted per persona", () => {
    const r = aggregate({
      own: true,
      plan: PLAN,
      copilot: '{"path":"src/a.ts","line":11,"body":"x"}\n{"path":null,"line":null,"body":"overall"}',
      outputs: [out("security", [finding({ line: 10 }), finding({ line: 50 })]), out("readability", [finding({ line: 9 })])],
    });

    expect(r.findings.map((f) => f.line)).toEqual([50]);
    expect(r.dropped.copilot).toEqual({ security: 1, readability: 1 });
    expect(r.copilotBodies).toBe(1);
    expect(r.notes[0]).toBe("Dropped 2 findings Copilot already raised (security: 1, readability: 1).");
  });

  test("on someone else's code, style personas' nits are dropped but their change requests and other nits stay", () => {
    const outputs = [out("readability", [finding({ severity: "nit" }), finding({ severity: "change-requested", file: "k.ts" })]), out("security", [finding({ severity: "nit", file: "s.ts" })])];
    const theirs = aggregate({ own: false, copilot: "", outputs });
    expect(theirs.findings.map((f) => `${f.persona}:${f.severity}`)).toEqual(["readability:change-requested", "security:nit"]);
    expect(theirs.dropped.style).toEqual({ readability: 1 });
    expect(aggregate({ own: true, copilot: "", outputs }).findings).toHaveLength(3);
  });

  test("the coverage table lists ran, clean, out of scope, missing, unparsed and skipped personas", () => {
    const r = aggregate({
      own: true,
      plan: { ...PLAN, personas: [...PLAN.personas, { name: "typing" }, { name: "shell" }] },
      copilot: "",
      outputs: [
        out("security", [finding({ severity: "change-requested" }), finding(), finding({ severity: "future", file: "z.ts" })]),
        out("readability"),
        out("comments", [], false),
        { file: "typing.json", text: "{nope" },
        out("code-review", [finding({ file: "q.ts", severity: "change-requested" })]),
      ],
    });

    expect(r.table.split("\n")).toEqual([
      "Persona      CR  Nit  Future   Status",
      "security      1    1       1   ran",
      "readability   0    0       0   ran (clean)",
      "comments      0    0       0   ran (inScope:false)",
      "typing        0    0       0   unparsed",
      "shell         0    0       0   no result",
      "code-review   1    0       0   ran (medium)",
      "database      —    —       —   skipped (no migration changes)",
    ]);

    expect(r.unparsed).toEqual([{ file: "typing.json", problem: "not valid JSON" }]);
  });

  test("with no plan the table is built from the outputs, and code-review is excluded when the plan says so", () => {
    expect(aggregate({ own: true, copilot: "", outputs: [out("security")] }).table).toContain("security");
    const r = aggregate({ own: true, copilot: "", plan: { ...PLAN, codeReview: false }, outputs: [] });
    expect(r.table).not.toContain("code-review");
  });

});

describe("aggregate code-review, tally and timing", () => {
  const base = { own: true, plan: PLAN, copilot: "" };

  test("code-review is dropped only by a nearby persona finding of the same or higher severity", () => {
    const base = { own: true, plan: PLAN, copilot: "" };
    const nit = aggregate({ ...base, outputs: [out("readability", [finding({ severity: "nit", line: 10 })]), out("code-review", [finding({ severity: "change-requested", line: 12 })])] });
    expect(nit.findings.map((f) => f.persona).toSorted()).toEqual(["code-review", "readability"]);
    expect(nit.dropped.codeReview).toBe(0);
    const same = aggregate({ ...base, outputs: [out("security", [finding({ severity: "change-requested", line: 10 })]), out("code-review", [finding({ severity: "nit", line: 12 })])] });
    expect(same.findings.map((f) => f.persona)).toEqual(["security"]);
    expect(same.dropped.codeReview).toBe(1);
  });

  test("code-review is compared only with persona findings that survive the filters", () => {
    // someone else's code: the readability nit is dropped as style, so it cannot hide the code-review nit either
    const r = aggregate({ own: false, plan: PLAN, copilot: "", outputs: [out("readability", [finding({ severity: "nit", line: 10 })]), out("code-review", [finding({ severity: "nit", line: 11 })])] });
    expect(r.findings.map((f) => f.persona)).toEqual(["code-review"]);
    expect(r.dropped.style).toEqual({ readability: 1 });
    expect(r.dropped.codeReview).toBe(0);
    // a persona finding Copilot already raised is gone too
    const c = aggregate({ own: true, plan: PLAN, copilot: '{"path":"src/a.ts","line":10,"body":"x"}', outputs: [out("security", [finding({ severity: "nit", line: 10 })]), out("code-review", [finding({ severity: "nit", line: 11 })])] });
    expect(c.findings.map((f) => f.persona)).toEqual([]);
    expect(c.dropped.copilot).toEqual({ security: 1, "code-review": 1 });
  });

  test("tally counts each reviewer's findings before and after the filters", () => {
    const r = aggregate({ own: false, plan: PLAN, copilot: "", outputs: [out("readability", [finding({ severity: "nit" }), finding({ severity: "change-requested", file: "k.ts" })]), out("security", [], false)] });
    expect(r.tally.slice(0, 2)).toMatchObject([
      { name: "readability", inScope: true, found: { changeRequested: 1, nit: 1, future: 0 }, kept: { changeRequested: 1, nit: 0, future: 0 }, status: "ok" },
      { name: "security", inScope: false, found: { changeRequested: 0, nit: 0, future: 0 }, kept: { changeRequested: 0, nit: 0, future: 0 }, status: "skipped" },
    ]);
  });

  test("a planned reviewer with no result is a failed run, code-review included with its effort", () => {
    const r = aggregate({ own: true, plan: PLAN, copilot: "", outputs: [out("readability")] });
    const failed = r.tally.filter((t) => t.status === "failed");
    expect(failed.map((t) => t.name)).toContain("code-review");
    expect(failed.find((t) => t.name === "code-review")?.effort).toBe("medium");
    expect(r.tally.find((t) => t.name === "readability")?.status).toBe("ok");
  });

  test("each finding is kept with its outcome: open, duplicate, copilot-duplicate or style-dropped", () => {
    const r = aggregate({
      own: false,
      plan: PLAN,
      copilot: '{"path":"src/a.ts","line":50,"body":"x"}',
      outputs: [out("security", [finding({ line: 10 }), finding({ line: 50, severity: "nit" })]), out("readability", [finding({ line: 90, severity: "nit" })]), out("code-review", [finding({ line: 11, summary: "dup" })])],
    });

    const outcomes = (name: string) => r.tally.find((t) => t.name === name)?.findings?.map((f) => f.outcome);
    expect(outcomes("security")).toEqual(["open", "copilot-duplicate"]);
    expect(outcomes("readability")).toEqual(["style-dropped"]);
    expect(outcomes("code-review")).toEqual(["duplicate"]);
    expect(r.findings.every((f) => f.id.length === 8)).toBe(true);
  });

  test("a reviewer's wall time runs from the plan's start to its result file, and a result before the start is not timed", () => {
    const r = aggregate({ own: true, plan: { ...PLAN, startedAt: 1000 }, copilot: "", outputs: [{ ...out("readability"), mtimeMs: 4500 }, { ...out("security"), mtimeMs: 500 }] });
    expect(r.tally.find((t) => t.name === "readability")).toMatchObject({ startedAt: 1000, endedAt: 4500, ms: 3500 });
    expect(r.tally.find((t) => t.name === "security")?.ms).toBeUndefined();
  });

  test("stores no detail or suggestion text", () => {
    const r = aggregate({ own: true, plan: PLAN, copilot: "", outputs: [out("readability", [{ ...finding(), detail: "PRIVATE-CODE", suggestion: "PRIVATE-FIX" }])] });
    expect(JSON.stringify(r.tally)).not.toMatch(/PRIVATE/);
  });
});

describe("cross-reviewer dedupe", () => {
  const base = { own: true, plan: PLAN, copilot: "" };

  test("similarText matches summaries that share most of their words, and not ones that do not", () => {
    expect(similarText("Unchecked fetch status swallows server errors", "fetch status is never checked, so server errors are swallowed")).toBe(true);
    expect(similarText("Missing null check on user", "Rename the helper for clarity")).toBe(false);
    expect(similarText("missing await on fetchOnce in start", "fetchOnce in start ignores the abort signal")).toBe(false);
    expect(similarText("retry loop drops the abort signal on timeout", "abort signal dropped by the retry loop")).toBe(true);
    expect(similarText("s", "s")).toBe(true);
    expect(similarText("Validate headers", "Validate payload before forwarding headers")).toBe(false);
  });

  test("findings from different personas on one problem merge into one listing every reviewer", () => {
    const r = aggregate({
      ...base,
      outputs: [
        out("readability", [finding({ severity: "nit", line: 14, summary: "token parsing swallows malformed input" })]),
        out("security", [finding({ severity: "change-requested", line: 10, summary: "malformed token input swallowed by parsing" })]),
      ],
    });

    expect(r.findings).toHaveLength(1);
    expect(r.findings[0]).toMatchObject({ persona: "security", severity: Severity.ChangeRequested, reviewers: ["security", "readability"] });
    expect(r.tally.find((t) => t.name === "readability")?.findings?.map((f) => f.outcome)).toEqual(["duplicate"]);
    expect(r.notes).toContain("Merged 1 findings raised by more than one reviewer (security + readability).");
  });

  test("one persona's findings, other files, far lines and other problems stay apart", () => {
    const r = aggregate({
      ...base,
      outputs: [
        out("security", [finding({ line: 10, summary: "token parsing swallows input" }), finding({ line: 12, summary: "token parsing swallows input again" })]),
        out("readability", [finding({ line: 30, summary: "token parsing swallows input" }), finding({ file: "src/b.ts", line: 10, summary: "token parsing swallows input" }), finding({ line: 11, summary: "rename the helper" })]),
      ],
    });

    expect(r.findings).toHaveLength(5);
    expect(r.findings.every((f) => f.reviewers === undefined)).toBe(true);
  });

  test("code-review saying the same thing a few lines further off is a duplicate and joins the reviewers", () => {
    const r = aggregate({
      ...base,
      outputs: [out("security", [finding({ severity: "change-requested", line: 10, summary: "token parsing swallows malformed input" })]), out("code-review", [finding({ severity: "nit", line: 17, summary: "malformed input swallowed in token parsing" })])],
    });

    expect(r.findings.map((f) => f.reviewers)).toEqual([["security", "code-review"]]);
    expect(r.dropped.codeReview).toBe(1);
  });
});
