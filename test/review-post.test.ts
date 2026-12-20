import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { type Held, readHeld, toggled, writeHeld } from "../src/review-held";
import { Severity, type RankedFinding } from "../src/review-types";
import { buildPayload, foldedPayload, type Gh, postHeld, ReviewEvent } from "../src/review-post";
import { readState, ReviewStatus, withState } from "../src/state";

const f = (severity: Severity, file: string, line: number): RankedFinding => ({ severity, persona: "p", category: "c", file, line, summary: `${file} s`, detail: "d", suggestion: "" });
/** The held review for `findings` as `review hold` writes it: ids by position, everything but ideas for later kept. */

const hold = (findings: readonly RankedFinding[], ctx: { slug: string; pr: number; head: string; at: string; summary: string }): Held => ({
  ...ctx,
  findings: findings.map((x, id) => ({ id, severity: x.severity, persona: x.persona, file: x.file, line: x.line, summary: x.summary, detail: x.detail, suggestion: x.suggestion, keep: x.severity !== Severity.Future })),
});

const held = () => hold([f(Severity.ChangeRequested, "a.ts", 3), f(Severity.Nit, "b.ts", 9), f(Severity.Future, "c.ts", 1)], { slug: "acme/app", pr: 7, head: "abc", at: "t", summary: "Looks fine overall." });

describe("payloads", () => {
  test("a post sends each kept finding as a line comment on the prepared commit", () => {
    const p = buildPayload(held(), ReviewEvent.Comment, true);
    expect(p).toMatchObject({ commit_id: "abc", event: "COMMENT", body: "Looks fine overall." });
    expect(p.comments.map((c) => [c.path, c.line, c.side])).toEqual([["a.ts", 3, "RIGHT"], ["b.ts", 9, "RIGHT"]]);
  });

  test("an approval sends only the summary unless asked", () => {
    expect(buildPayload(held(), ReviewEvent.Approve, false).comments).toEqual([]);
    expect(buildPayload(held(), ReviewEvent.Approve, true).comments).toHaveLength(2);
  });

  test("toggling drops a finding from the payload", () => {
    expect(buildPayload(toggled(held(), [0]), ReviewEvent.Comment, true).comments.map((c) => c.path)).toEqual(["b.ts"]);
  });

  test("the folded form keeps every kept finding in the body", () => {
    const p = foldedPayload(held(), ReviewEvent.Comment, true);
    expect(p.comments).toEqual([]);
    expect(p.body).toContain("Looks fine overall.");
    expect(p.body).toContain("a.ts:3");
    expect(p.body).toContain("b.ts:9");
    expect(p.body).not.toContain("c.ts");
  });
});

const fake = (head: string, apiOk: (n: number) => boolean = () => true) => {
  const calls: { args: string[]; input?: string }[] = [];
  let api = 0;

  const gh: Gh = (args, input) => {
    calls.push(input === undefined ? { args } : { args, input });

    if (args[0] === "pr") return { ok: true, stdout: `${head}\n`, stderr: "" };
    const ok = apiOk(++api);

    return { ok, stdout: "", stderr: ok ? "" : "HTTP 422 Unprocessable Entity: line must be part of the diff" };
  };

  return { gh, calls };
};

const opts = { event: ReviewEvent.Comment, withComments: true, dryRun: false, force: false };

describe("postHeld", () => {
  beforeEach(() => {
    withState((s) => {
      s.workspaces["review-app-7"] = { created: "x", repos: {}, review: { slug: "acme/app", pr: 7, status: ReviewStatus.Ready, head: "abc", since: "x" } };
    });
    writeHeld("review-app-7", held());
  });

  afterEach(() => {
    withState((s) => {
      delete s.workspaces["review-app-7"];
      delete s.workspaces["review-app-8"];
    });
  });

  test("posts to the reviews endpoint and marks the environment posted", () => {
    const { gh, calls } = fake("abc");
    expect(postHeld("review-app-7", opts, gh).sent).toBe(true);
    const api = calls.find((c) => c.args[0] === "api")!;
    expect(api.args).toContain("repos/acme/app/pulls/7/reviews");
    expect(JSON.parse(api.input!).comments).toHaveLength(2);
    expect(readState().workspaces["review-app-7"]!.review!.status).toBe(ReviewStatus.Posted);
  });

  test("an approval marks it approved", () => {
    postHeld("review-app-7", { ...opts, event: ReviewEvent.Approve, withComments: false }, fake("abc").gh);
    expect(readState().workspaces["review-app-7"]!.review!.status).toBe(ReviewStatus.Approved);
  });

  test("a dry run sends nothing and changes nothing", () => {
    const { gh, calls } = fake("abc");
    const r = postHeld("review-app-7", { ...opts, dryRun: true }, gh);
    expect([r.sent, calls.some((c) => c.args[0] === "api"), readState().workspaces["review-app-7"]!.review!.status]).toEqual([false, false, ReviewStatus.Ready]);
  });

  test("refuses a second send once posted, unless forced", () => {
    postHeld("review-app-7", opts, fake("abc").gh);
    expect(() => postHeld("review-app-7", opts, fake("abc").gh)).toThrow("already posted");
    expect(postHeld("review-app-7", { ...opts, force: true }, fake("abc").gh).sent).toBe(true);
  });

  test("refuses feedback that changed after the user confirmed it", () => {
    const seen = held();
    writeHeld("review-app-7", { ...seen, summary: "replaced by a new hold" });
    expect(() => postHeld("review-app-7", { ...opts, confirmed: seen }, fake("abc").gh)).toThrow("changed after you opened it");
  });

  test("a 422 that is not about a line is not retried", () => {
    const calls: string[][] = [];
    const gh: Gh = (args) => (calls.push(args), args[0] === "pr" ? { ok: true, stdout: "abc", stderr: "" } : { ok: false, stdout: "", stderr: "HTTP 422 Unprocessable Entity: review body is empty" });
    expect(() => postHeld("review-app-7", opts, gh)).toThrow();
    expect(calls.filter((c) => c[0] === "api")).toHaveLength(1);
  });

  test("refuses stale feedback unless forced", () => {
    expect(() => postHeld("review-app-7", opts, fake("def").gh)).toThrow("new commits");
    expect(postHeld("review-app-7", { ...opts, force: true }, fake("def").gh).sent).toBe(true);
  });

  test("retries once with everything folded into the body when GitHub refuses a line", () => {
    const { gh, calls } = fake("abc", (n) => n > 1);
    const r = postHeld("review-app-7", opts, gh);
    const sent = calls.filter((c) => c.args[0] === "api");
    expect(sent).toHaveLength(2);
    expect(JSON.parse(sent[1]!.input!).comments).toEqual([]);
    expect(r.message).toContain("folded");
  });

  test("a refusal that is not about a line is an error and leaves the status", () => {
    const gh: Gh = (args) => (args[0] === "pr" ? { ok: true, stdout: "abc", stderr: "" } : { ok: false, stdout: "", stderr: "HTTP 403 forbidden" });
    expect(() => postHeld("review-app-7", opts, gh)).toThrow("may not have been sent");
    expect(readState().workspaces["review-app-7"]!.review!.status).toBe(ReviewStatus.Ready);
  });

  test("refuses a workspace that is not a review environment, or has nothing held", () => {
    expect(() => postHeld("nope", opts, fake("abc").gh)).toThrow("not a review environment");
    withState((s) => {
      s.workspaces["review-app-8"] = { created: "x", repos: {}, review: { slug: "acme/app", pr: 8, status: ReviewStatus.Preparing, since: "x" } };
    });
    expect(readHeld("review-app-8")).toBeUndefined();
    expect(() => postHeld("review-app-8", opts, fake("abc").gh)).toThrow("nothing is held");
  });
});
