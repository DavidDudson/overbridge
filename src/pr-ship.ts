import { failureOf, type StatusFailure } from "./pr-status";
import type { PreparedShip } from "./ship-prepare";
import type { RunResult } from "./util";

/**
 * `overbridge pr ship [--base b] [--ready] [--title t] -F body.md [--dry-run]`: `ship-pr` steps 6 to 9 and the mechanical half of 11 as one call.
 * Push (a stack: `stack verify`, then `gh stack push`/`submit`), create or edit the PR, record it, request Copilot and CodeRabbit by the usual rule,
 * read the body back, keep a copy for the artifacts view and take one checks snapshot. It never pushes a tree the review has not seen (unless
 * `review.ship-pr` is false) and never pushes to a repo the user does not own. Every step is idempotent. Pure over injected deps.
 */

export interface ShipOptions {
  /** The repo name `overbridge` commands take. */
  repo: string;
  base?: string | undefined;
  /** Open the PR ready for review instead of as a draft. */
  ready: boolean;
  title?: string | undefined;
  /** The PR body's file; read through `deps.body`. */
  bodyFile?: string | undefined;
  dryRun: boolean;
}

export interface ShipPr {
  number: number;
  url: string;
  isDraft: boolean;
  baseRefName: string;
  title: string;
  body: string;
}

export interface ShipDeps {
  prepare: () => PreparedShip;
  /** The worktree's tree as it is now has a review record (`review mark`). */
  reviewed: () => boolean;
  body: (file: string) => string;
  /** `stack verify` for the layers below: ok, or what stops a push. */
  verifyStack: () => { ok: boolean; why: string };
  /** `git push -u origin HEAD`, or `gh stack push` on a stack. */
  push: (stacked: boolean) => RunResult;
  create: (a: { title: string; body: string; base: string | undefined; draft: boolean }) => RunResult;
  /** `gh stack submit --auto`: creates the PRs of the layers that have none. */
  submit: (open: boolean) => RunResult;
  view: () => ShipPr | undefined;
  edit: (number: number, a: { title?: string | undefined; body?: string | undefined; base?: string | undefined }) => RunResult;
  ready: (number: number) => RunResult;
  record: () => void;
  copilot: (number: number) => string;
  coderabbit: (number: number, draft: boolean) => string;
  artifact: (title: string, body: string) => void;
  status: () => Promise<object>;
  audit: (ok: boolean, target: string, detail: string) => void;
}

export interface Step {
  step: string;
  result: string;
}

export interface ShipDone {
  ok: true;
  dryRun?: true;
  pr?: { number: number; url: string; draft: boolean; base: string };
  steps: Step[];
  statusError?: string;
  status?: object;
}

export type ShipResult = ShipDone | (StatusFailure & { steps: Step[] });

const norm = (s: string): string => s.replaceAll("\r\n", "\n").trim();

export async function prShip(o: ShipOptions, deps: ShipDeps): Promise<ShipResult> {
  const steps: Step[] = [];
  const done = (): string[] => steps.map((s) => s.step + ": " + s.result);
  const record = (step: string, result: string): void => void steps.push({ step, result });

  const stop = (step: string, error: string, next: string): ShipResult => {
    deps.audit(false, o.repo, step + ": " + error.slice(0, 200));

    return { ...failureOf(step, error, next, done()), steps };
  };

  const p = deps.prepare();

  if (p.errors.length > 0) return stop("prepare", p.errors.join("; "), "overbridge ship prepare");

  if (p.branch === null || p.onDefault) return stop("branch", p.detached ? "HEAD is detached" : "on the default branch " + p.defaultBranch, "overbridge checkout " + o.repo + " <branch>");

  // within a stack the claim follows HEAD once `overbridge pr` records the layer's PR, so a layer not yet recorded is not unclaimed
  if (!p.claimed && p.stack === null) return stop("claim", "this workspace does not claim " + p.branch, "overbridge checkout " + o.repo + " " + p.branch);

  // someone else's repo: a push and a PR are visible to its owners, so the user is asked first and nothing is pushed
  if (!p.own) return stop("ask", "not your repo (permission " + (p.permission || "unknown") + "): ask the user before pushing", "ask with AskUserQuestion, then push by hand");

  if (p.dirty) return stop("dirty", "uncommitted changes", "overbridge commit --paths <files> -F <message file>");
  const existing = deps.view();

  if (p.ahead.length === 0 && existing === undefined) return stop("nothing", "no commits ahead of " + (p.stackBase ?? p.defaultBranch), "commit the change first: overbridge commit --paths <files> -F <message file>");

  if (p.reviewShipPr && !deps.reviewed()) return stop("review", "this tree has no review record", "run the mob-review skill on this branch, commit its fixes and run overbridge review mark (or set review.ship-pr: false)");

  if (existing === undefined && (o.title === undefined || o.bodyFile === undefined)) return stop("input", "a new PR needs --title and -F <body file>", "overbridge pr ship --title <title> -F <body file>");
  const body = o.bodyFile === undefined ? undefined : deps.body(o.bodyFile);

  if (body !== undefined && norm(body) === "") return stop("input", "the body file is empty", "write the PR body, then run overbridge pr ship -F <body file>");
  const stacked = p.stack !== null;

  if (o.dryRun) {
    const plan = [stacked ? "stack verify, gh stack push" : "git push -u origin HEAD", existing ? "edit PR #" + existing.number : "create the PR as " + (o.ready ? "ready" : "a draft"), "record, request Copilot and CodeRabbit, read the body back, keep a copy, snapshot the checks"];

    return { ok: true, dryRun: true, steps: plan.map((result) => ({ step: "would", result })) };
  }

  if (stacked) {
    const v = deps.verifyStack();

    if (!v.ok) return stop("stack-verify", v.why, "overbridge stack verify --fix");
    record("stack-verify", "ok");
  }

  const pushed = deps.push(stacked);

  if (!pushed.ok) return stop("push", pushed.stderr || pushed.stdout || "push failed", "fix what git reports, then run overbridge pr ship");
  record("push", stacked ? "gh stack push" : "pushed");

  let pr = deps.view();

  if (pr === undefined) {
    const made = stacked ? deps.submit(o.ready) : deps.create({ title: o.title ?? "", body: body ?? "", base: o.base ?? p.stackBase ?? undefined, draft: !o.ready });

    if (!made.ok) return stop("create", made.stderr || made.stdout || "creating the PR failed", "fix what gh reports, then run overbridge pr ship again");
    pr = deps.view();

    if (pr === undefined) return stop("create", "the PR was created but cannot be read back", "overbridge pr " + o.repo);
    record("create", "PR #" + pr.number + (pr.isDraft ? " (draft)" : ""));
  }

  // a stack's submit titles each PR itself, and an existing PR keeps what it has unless this run brings more
  const wantTitle = o.title !== undefined && o.title !== pr.title ? o.title : undefined;
  const wantBody = body !== undefined && norm(body) !== norm(pr.body) ? body : undefined;
  const wantBase = o.base !== undefined && o.base !== pr.baseRefName ? o.base : undefined;

  if (wantTitle !== undefined || wantBody !== undefined || wantBase !== undefined) {
    const edited = deps.edit(pr.number, { title: wantTitle, body: wantBody, base: wantBase });

    if (!edited.ok) return stop("edit", edited.stderr || edited.stdout || "editing the PR failed", "overbridge pr ship again");
    record("edit", [wantTitle && "title", wantBody && "body", wantBase && "base"].filter(Boolean).join(", "));
  }

  if (o.ready && pr.isDraft) {
    const readied = deps.ready(pr.number);

    if (!readied.ok) return stop("ready", readied.stderr || "gh pr ready failed", "gh pr ready " + pr.number);
    record("ready", "marked ready for review");
  }

  try {
    deps.record();
  } catch (e) {
    return stop("record", e instanceof Error ? e.message : String(e), "overbridge pr");
  }

  record("record", "PR #" + pr.number + " recorded");

  const back = deps.view();

  if (back !== undefined && body !== undefined && norm(back.body) !== norm(body)) return stop("readback", "GitHub's body is not the one sent: a section was dropped", "overbridge pr ship -F <body file> again");

  if (body !== undefined) record("readback", "body matches");
  const draft = back?.isDraft ?? pr.isDraft;
  record("copilot", deps.copilot(pr.number));
  record("coderabbit", deps.coderabbit(pr.number, draft));

  if (body !== undefined) {
    try {
      deps.artifact(o.title ?? pr.title, body);
      record("artifact", "pr-body kept");
    } catch (e) {
      record("artifact", "not kept: " + (e instanceof Error ? e.message : String(e)));
    }
  }

  const out: ShipDone = { ok: true, pr: { number: pr.number, url: pr.url, draft, base: back?.baseRefName ?? pr.baseRefName }, steps };

  try {
    out.status = await deps.status();
  } catch (e) {
    out.statusError = e instanceof Error ? e.message : String(e);
  }

  deps.audit(true, pr.url, steps.map((s) => s.step).join(","));

  return out;
}
