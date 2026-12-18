import { isAdmin } from "./admin";
import type { Thrown } from "./log";
import { stripControl } from "./term";
import type { AgentState } from "./agent-state";
import { awaitsLocalReview } from "./cleanup-mark";
import { iceboxReason, IceboxReason, isIceboxed, isRemoving, type RiskMark, type State, type WorkspaceState } from "./state";
import { naturalSort } from "./util";
import { idleExpired } from "./watch";

export const SUMMARY_MAX_CHARS = 200;

export const MAX_RISKS = 12;

export const LOCAL_REVIEW_NEXT = "the user is reviewing this work locally: wait for their word before you push or open a PR";

function lineProblem(name: string, text: string): string | undefined {
  if (stripControl(text.replaceAll("\n", "")) !== text.replaceAll("\n", "")) {
    return `--${name} must be plain text: it has control characters`;
  }

  if (text.includes("\n")) {
    return `--${name} must be one line; it has ${text.split("\n").length} lines`;
  }

  if (text.length > SUMMARY_MAX_CHARS) {
    return `--${name} is ${text.length} characters; keep it to ${SUMMARY_MAX_CHARS}`;
  }

  return undefined;
}

export function summaryProblem(summary: string | undefined): string | undefined {
  const text = summary?.trim() ?? "";

  if (!text) {
    return 'local-review ready needs --summary "<what the work does, in one line>"';
  }

  return lineProblem("summary", text);
}

export interface RiskRequest {
  file?: string | undefined;
  lines?: string | undefined;
  why?: string | undefined;
  repo?: string | undefined;
}

export type RiskParse = { ok: true; risk: RiskMark } | { ok: false; error: string };

const LINES_RE = /^(\d+)(?:-(\d+))?$/;

export function parseLines(text: string): [number, number] | undefined {
  const m = LINES_RE.exec(text.trim());
  const start = Number(m?.[1]);
  const end = m?.[2] === undefined ? start : Number(m[2]);

  return m && start >= 1 && end >= start ? [start, end] : undefined;
}

/** What is wrong with the `--file` and `--why` of a risk mark, if anything. */
function fieldProblem(file: string, why: string): string | undefined {
  if (!file) return 'local-review risk needs --file <path in the repo>, such as --file src/app.ts';

  if (!why) return 'local-review risk needs --why "<what makes this chunk risky, in one line>"';

  return lineProblem("why", why) ?? lineProblem("file", file);
}

/** The repo a risk mark names, or the only claimed repo when it names none; undefined when that is not one of `repos`. */
function pickRepo(named: string | undefined, repos: readonly string[]): string | undefined {
  const repo = named?.trim() || (repos.length === 1 ? repos[0] : undefined);

  return repo && repos.includes(repo) ? repo : undefined;
}

export function parseRisk(request: RiskRequest, repos: readonly string[], existing: number): RiskParse {
  const file = (request.file?.trim() ?? "").replace(/^(\.\/)+/, "");
  const why = request.why?.trim() ?? "";
  const problem = fieldProblem(file, why);

  if (problem) {
    return { ok: false, error: problem };
  }

  const repo = pickRepo(request.repo, repos);

  if (!repo) {
    return { ok: false, error: `local-review risk needs --repo, one of ${repos.join(", ") || "(no claimed repo)"}; got ${request.repo ?? "none"}` };
  }

  const lines = request.lines === undefined ? undefined : parseLines(request.lines);

  if (request.lines !== undefined && !lines) {
    return { ok: false, error: `--lines takes a new-file line or range such as 10 or 10-40; got ${JSON.stringify(request.lines)}` };
  }

  if (existing >= MAX_RISKS) {
    return { ok: false, error: `this review already has ${existing} risk marks, the most it takes; mark only the chunks that matter most` };
  }

  return { ok: true, risk: lines ? { repo, file, lines, why } : { repo, file, why } };
}

export interface ExpiryFacts {
  w: WorkspaceState;
  live: boolean;
  agent: { state: AgentState | undefined; atMs: number | undefined };
  focused: boolean;
}

export function expiryDue(f: ExpiryFacts, nowMs: number, idleMinutes: number): boolean {
  if (!f.live || f.focused || f.w.review !== undefined || isAdmin(f.w) || isRemoving(f.w, nowMs) || isIceboxed(f.w)) {
    return false;
  }

  return idleExpired(f.agent.state, f.agent.atMs, nowMs, idleMinutes);
}

export interface LocalReviewRow {
  ws: string;
  summary: string;
  since: string;
  claims: string[];
  iceboxed: boolean;
  risks: RiskMark[];
}

const iceboxedForReview = (w: WorkspaceState): boolean => w.iceboxed !== undefined && iceboxReason(w.iceboxed) === IceboxReason.LocalReview;

export function localReviewRows(state: State, report: (ws: string, e: Thrown) => void = () => {}, live: (ws: string, w: WorkspaceState) => boolean = awaitsLocalReview): LocalReviewRow[] {
  return Object.entries(state.workspaces)
    .flatMap(([ws, w]): LocalReviewRow[] => {
      try {
        const iceboxed = iceboxedForReview(w);

        if (!iceboxed && (w.iceboxed || isRemoving(w, Date.now()) || !live(ws, w))) {
          return [];
        }

        const claims = Object.entries(w.repos ?? {}).map(([repo, c]) => `${repo}:${c.branch ?? "?"}`);
        const since = String((iceboxed ? w.iceboxed?.since : w.localReview?.at) ?? "");

        return [{ ws, summary: w.localReview?.summary ?? "", since, claims, iceboxed, risks: w.localReview?.risks ?? [] }];
      } catch (e) {
        report(ws, e);

        return [];
      }
    })
    .toSorted((a, b) => b.since.localeCompare(a.since) || naturalSort(a.ws, b.ws));
}

export { awaitsLocalReview, hasPr } from "./cleanup-mark";
