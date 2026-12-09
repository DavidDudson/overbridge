import { describe, expect, test } from "bun:test";
import type { JsonObject } from "../src/util";
import { authProblem, CODERABBIT, flagProblem, outcomeOf, parseStream, repoPath, reviewArgs, severityOf, toFinding, unavailable } from "../src/coderabbit";

interface FindingEvent {
  severity: string;
  fileName: string;
  startLine: number;
  endLine: number;
  title: string;
  comment: string;
  codegenInstructions: string;
  suggestions: (string | { range: number })[];
}

interface CompleteEvent {
  status: string;
  findings: number;
  unreviewedFileCount: number;
  message: string;
  outcome: string;
}

const line = (o: JsonObject) => JSON.stringify(o);
const stream = (...events: JsonObject[]) => events.map(line).join("\n") + "\n";
const OUT = { exit: 0, timedOut: false, seconds: 12.4, stderr: "", timeoutSeconds: 1200 };

const finding = (over: Partial<FindingEvent> = {}) => ({ type: "finding", severity: "major", fileName: "src/a.ts", startLine: 10, endLine: 14, title: "Unchecked null", comment: "foo can be null here.\nGuard it.", codegenInstructions: "Add a null check before foo.bar", suggestions: ["if (!foo) return;"], ...over });
const complete = (over: Partial<CompleteEvent> = {}) => ({ type: "complete", status: "review_completed", findings: 1, ...over });

describe("severityOf", () => {
  test("critical and major block, minor is a nit, the rest wait", () => {
    expect(["critical", "major", "minor", "trivial", "info", "none"].map(severityOf)).toEqual(["change-requested", "change-requested", "nit", "future", "future", "future"]);
    expect(severityOf("MAJOR")).toBe("change-requested");
    expect(severityOf("surprising")).toBe("nit");
    expect(severityOf(undefined)).toBe("nit");
  });
});

describe("parseStream", () => {
  test("reads one event per line and counts lines that are not events", () => {
    const s = parseStream(stream({ type: "status", status: "reviewing" }, finding()) + "plain text\n{\"no\":\"type\"}\n\n");
    expect(s.events.map((e) => e.type)).toEqual(["status", "finding"]);
    expect(s.stray).toBe(2);
  });
});

describe("toFinding", () => {
  test("keeps the whole recommendation: comment as detail, instructions and suggestions as the fix", () => {
    const f = toFinding({ type: "finding", raw: finding() });
    expect(f).toEqual({
      severity: "change-requested",
      category: "coderabbit",
      file: "src/a.ts",
      line: 10,
      summary: "Unchecked null",
      detail: "foo can be null here.\nGuard it. (lines 10-14)",
      suggestion: "Add a null check before foo.bar\n\nif (!foo) return;",
    });
  });

  test("a finding with only codegen instructions uses them as the detail; no title uses the first line; no line is 0", () => {
    const f = toFinding({ type: "finding", raw: { type: "finding", severity: "minor", fileName: "./b.ts", codegenInstructions: "Rename x to count.\nThen update callers." } });
    expect(f).toMatchObject({ severity: "nit", file: "b.ts", line: 0, summary: "Rename x to count.", detail: "Rename x to count.\nThen update callers.", suggestion: "" });
  });

  test("suggestions may be objects, and an absolute path under the repo becomes relative", () => {
    const f = toFinding({ type: "finding", raw: finding({ fileName: "/r/src/a.ts", suggestions: [{ range: 1 }] }) }, "/r");
    expect(f.file).toBe("src/a.ts");
    expect(f.suggestion).toContain('{"range":1}');
    expect(repoPath("/other/x.ts", "/r")).toBe("/other/x.ts");
  });
});

describe("reviewArgs", () => {
  test("a branch review is the committed range from the merge base; a dirty tree with no commits is the working tree", () => {
    expect(reviewArgs({ mode: "branch", baseCommit: "abc" }, ["--deep"])).toEqual(["review", "--agent", "--committed", "--base-commit", "abc", "--deep"]);
    expect(reviewArgs({ mode: "working-tree", baseCommit: "abc" }, [])).toEqual(["review", "--agent", "--uncommitted", "--include-untracked", "--base-commit", "abc"]);
  });
});

describe("flagProblem", () => {
  test("refuses a key and the flags overbridge owns; allows the rest", () => {
    expect(flagProblem("--api-key=abc")).toContain("never put an API key");
    expect(flagProblem("--agent")).toContain("sets --agent");
    expect(flagProblem("--base")).toContain("sets --base");
    expect(flagProblem("--deep")).toBeUndefined();
    expect(flagProblem("--context")).toBeUndefined();
  });
});

describe("outcomeOf", () => {
  test("a completed review with findings is ok, and carries the time", () => {
    const r = outcomeOf({ ...OUT, stdout: stream({ type: "review_context" }, { type: "heartbeat" }, finding(), complete()) });
    expect(r).toMatchObject({ persona: CODERABBIT, inScope: true, status: "ok", ms: 12400 });
    expect(r.findings).toHaveLength(1);
    expect(r.reason).toBeUndefined();
  });

  test("a completed review with no findings is ok and empty, and says when files went unreviewed", () => {
    expect(outcomeOf({ ...OUT, stdout: stream(complete({ findings: 0 })) })).toMatchObject({ status: "ok", findings: [] });
    expect(outcomeOf({ ...OUT, stdout: stream(complete({ unreviewedFileCount: 3 })) }).reason).toBe("3 files were not reviewed");
  });

  test("a timeout is timed-out, not a pass, and keeps what was seen", () => {
    const r = outcomeOf({ ...OUT, exit: 124, timedOut: true, stdout: stream(finding()) });
    expect(r.status).toBe("timed-out");
    expect(r.reason).toContain("no result after 20 min");
    expect(r.reason).toContain("1 findings seen");
    expect(r.findings).toHaveLength(1);
  });

  test("an auth error event is skipped with the reason", () => {
    const r = outcomeOf({ ...OUT, exit: 1, stdout: stream({ type: "error", phase: "auth", status: "environment_unsupported", message: "no stored credentials" }) });
    expect(r).toMatchObject({ status: "skipped", inScope: false, findings: [] });
    expect(r.reason).toContain("not authenticated: no stored credentials");
  });

  test("a completed review whose message mentions auth words is not read as an auth failure", () => {
    const r = outcomeOf({ ...OUT, stdout: stream(finding(), complete({ message: "found unauthorized access in 1 file" })) });

    expect(r.status).toBe("ok");
    expect(r.findings).toHaveLength(1);
  });

  test("a rate limit is skipped and names the wait", () => {
    const r = outcomeOf({ ...OUT, exit: 1, stdout: stream({ type: "error", message: "Rate limit exceeded. Try again in 12 minutes." }) });
    expect(r.status).toBe("skipped");
    expect(r.reason).toContain("rate limited, back in 12 minutes");
  });

  test("a review CodeRabbit skipped (no changes) is skipped with its message", () => {
    const r = outcomeOf({ ...OUT, stdout: stream(complete({ status: "review_skipped", message: "no changes" })) });
    expect(r).toMatchObject({ status: "skipped", reason: "CodeRabbit skipped the review: no changes" });
  });

  test("a non-zero exit is failed even when findings came first, which are kept", () => {
    const r = outcomeOf({ ...OUT, exit: 1, stdout: stream(finding(), complete({ outcome: "failed", message: "server error" })) });
    expect(r.status).toBe("failed");
    expect(r.reason).toContain("exit 1: server error");
    expect(r.reason).toContain("incomplete: 1 findings kept");
    expect(r.findings).toHaveLength(1);
  });

  test("a stream that never completes, or is not JSON, is failed", () => {
    expect(outcomeOf({ ...OUT, stdout: stream(finding()) })).toMatchObject({ status: "failed" });
    const plain = outcomeOf({ ...OUT, stdout: "Reviewing...\n3 issues found\n" });
    expect(plain.status).toBe("failed");
    expect(plain.reason).toContain("unreadable output");
  });

  test("stderr is the reason when the stream says nothing", () => {
    const r = outcomeOf({ ...OUT, exit: 2, stdout: "", stderr: "boom: bad flag" });
    expect(r.reason).toContain("exit 2: boom: bad flag");
  });
});

describe("unavailable", () => {
  test("enabled auto skips, enabled true fails", () => {
    expect(unavailable("not installed", false)).toMatchObject({ status: "skipped", inScope: false });
    expect(unavailable("not installed", true)).toMatchObject({ status: "failed", inScope: true });
  });
});

describe("authProblem", () => {
  test("a failing status, or credentials that need renewing, is a problem; an unknown shape is not", () => {
    expect(authProblem(1, "not logged in\n")).toContain("exited 1: not logged in");
    expect(authProblem(0, stream({ type: "auth", reviewCredentialStatus: "reauthentication_required" }))).toContain("reauthentication_required");
    expect(authProblem(0, line({ authenticated: false }))).toContain("not signed in");
    expect(authProblem(0, line({ authenticated: true, user: "x" }))).toBeUndefined();
    expect(authProblem(0, "something else")).toBeUndefined();
  });
});
