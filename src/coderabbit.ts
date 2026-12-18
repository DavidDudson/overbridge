import type { ReviewRunStatus } from "./history";
import type { Finding } from "./review-aggregate";
import { isNumber, isRecord, isString, type Json } from "./util";

/**
 * The CodeRabbit CLI as a mob-review reviewer (`overbridge review coderabbit <dir>`). This file is pure: it turns the CLI's
 * `review --agent` stream (NDJSON, one event per line, documented at docs.coderabbit.ai/cli/agent-mode) into the panel's
 * reviewer file, and says why a run did not produce findings. Spawning, the clock and the disk are in `coderabbit-run.ts`.
 * A reviewer that could not run is never a clean pass: the result carries a `status` and a `reason` the coverage table shows.
 */

/** The reviewer's name in the panel, its result file (`<name>.json`) and history (`ReviewerTally.name`, the stats `source`). */
export const CODERABBIT = "coderabbit-cli";

/** The program the CLI installs. Its `cr` alias is not used: a Homebrew install has none, and `cr` names other tools. */
export const CODERABBIT_BIN = "coderabbit";

export const INSTALL_HINT = "install it with `curl -fsSL https://cli.coderabbit.ai/install.sh | sh` or `brew install coderabbit`, then run `coderabbit auth login`";

/** `review.coderabbit.enabled`: `auto` runs it when the CLI is installed and notes a skip when it is not; `true` fails the reviewer when it cannot run; `false` leaves it out. */
type CodeRabbitEnabled = boolean | "auto";

export interface CodeRabbitConfig {
  enabled: CodeRabbitEnabled;
  /** Extra arguments for `coderabbit review`, after the ones overbridge sets. */
  flags: string[];
  /** The longest the review may run; it is killed and reported as timed out. */
  timeoutSeconds: number;
  /** How long a started CodeRabbit check on a PR reads as pending before it counts as absent: CodeRabbit is advisory, so nothing waits on it longer. */
  pendingSeconds: number;
}

/** The local CLI is advisory: a panel does not wait past this for it, however long its own docs say a review can take. */
const DEFAULT_CODERABBIT_TIMEOUT_SECONDS = 300;

const DEFAULT_CODERABBIT_PENDING_SECONDS = 300;

export const MAX_CODERABBIT_PENDING_SECONDS = 3600;

export const MAX_CODERABBIT_TIMEOUT_SECONDS = 7200;

export const DEFAULT_CODERABBIT: CodeRabbitConfig = { enabled: "auto", flags: [], timeoutSeconds: DEFAULT_CODERABBIT_TIMEOUT_SECONDS, pendingSeconds: DEFAULT_CODERABBIT_PENDING_SECONDS };

/** Flags the config may not set: overbridge sets the scope and the output mode, and a key never belongs in a repo file. */
const OWNED_FLAGS = ["--agent", "--api-key", "--remote", "--source-branch", "--show-prompts", "--usage", "--committed", "--uncommitted", "--include-untracked", "--base", "--base-commit", "--dir"];

/** Why `flag` cannot be in `review.coderabbit.flags`, or undefined. */
export function flagProblem(flag: string): string | undefined {
  const name = flag.split("=")[0] ?? flag;

  if (name === "--api-key") return "never put an API key in a repo file: run `coderabbit auth login --api-key` once on the machine";

  return OWNED_FLAGS.includes(name) ? `overbridge sets ${name} itself` : undefined;
}

/** The statuses a reviewer file may carry; the rest of `ReviewRunStatus` belongs to a whole panel. */
type ReviewerStatus = Extract<ReviewRunStatus, "ok" | "failed" | "timed-out" | "skipped">;

/** The reviewer file `review aggregate` reads: the persona schema, plus why a run produced nothing. */
export interface CodeRabbitResult {
  persona: typeof CODERABBIT;
  inScope: boolean;
  status: ReviewerStatus;
  /** What happened, when `status` is not `ok`: the line the coverage table shows. */
  reason?: string;
  findings: Finding[];
  /** Wall time of the review. */
  ms?: number;
}

/** What the scope of the review is: the branch's commits since `baseCommit`, or the working tree when nothing is committed yet. */
export interface ReviewScope {
  mode: "branch" | "working-tree";
  baseCommit: string;
}

/** The arguments of `coderabbit review`. */
export function reviewArgs(scope: ReviewScope, flags: readonly string[]): string[] {
  const where = scope.mode === "branch" ? ["--committed", "--base-commit", scope.baseCommit] : ["--uncommitted", "--include-untracked", "--base-commit", scope.baseCommit];

  return ["review", "--agent", ...where, ...flags];
}

export interface StreamEvent {
  type: string;
  raw: Record<string, Json>;
}

export interface Stream {
  events: StreamEvent[];
  /** Lines that were not a JSON object: a CLI that printed plain text, or a cut line. */
  stray: number;
}

/** The events in `text`, one JSON object per line. */
export function parseStream(output: string): Stream {
  const events: StreamEvent[] = [];
  let stray = 0;

  for (const line of output.split("\n")) {
    if (line.trim() === "") continue;

    try {
      const raw: Json = JSON.parse(line);

      if (isRecord(raw) && isString(raw.type)) events.push({ type: raw.type, raw });
      else stray += 1;
    } catch {
      stray += 1;
    }
  }

  return { events, stray };
}

const SEVERITY = new Map<string, Finding["severity"]>(Object.entries({ critical: "change-requested", major: "change-requested", minor: "nit", trivial: "future", info: "future", none: "future" }));

/** The panel severity for CodeRabbit's: critical and major block, minor is a nit, trivial and info are for later. An unknown word is a nit. */
export const severityOf = (word: string | undefined): Finding["severity"] => SEVERITY.get((word ?? "").toLowerCase()) ?? "nit";

const text = (v: Json | undefined): string => (isString(v) ? v.trim() : "");

/** `suggestions` is a list of strings or objects, or one string: each as text. */
function suggestionText(v: Json | undefined): string[] {
  if (isString(v)) return v.trim() ? [v.trim()] : [];

  if (!Array.isArray(v)) return [];

  return v.flatMap((s): string[] => {
    if (isString(s)) return s.trim() ? [s.trim()] : [];

    return isRecord(s) ? [JSON.stringify(s)] : [];
  });
}

const firstLine = (s: string) => (s.split("\n").find((l) => l.trim() !== "") ?? "").trim();

/** A path as the panel keeps it: relative to the repo, no `./`. */
export function repoPath(file: string, root: string): string {
  const trimmed = file.replace(/^\.\//, "");

  return root && trimmed.startsWith(`${root.replace(/\/$/, "")}/`) ? trimmed.slice(root.replace(/\/$/, "").length + 1) : trimmed;
}

/** One `finding` event as a panel finding. `detail` and `suggestion` keep CodeRabbit's whole text. */
export function toFinding(e: StreamEvent, root = ""): Finding {
  const { raw } = e;
  const comment = text(raw.comment);
  const instructions = text(raw.codegenInstructions);
  const title = text(raw.title);
  const line = isNumber(raw.startLine) ? raw.startLine : 0;
  const end = isNumber(raw.endLine) && raw.endLine > line ? ` (lines ${line}-${raw.endLine})` : "";
  const detail = comment || instructions;
  const fix = [comment ? instructions : "", ...suggestionText(raw.suggestions)].filter(Boolean).join("\n\n");

  return {
    severity: severityOf(isString(raw.severity) ? raw.severity : undefined),
    category: "coderabbit",
    file: repoPath(text(raw.fileName), root),
    line,
    summary: title || firstLine(detail) || "CodeRabbit finding",
    detail: `${detail}${end}`.trim(),
    suggestion: fix,
  };
}

/** The wait a rate-limit message names, as written: `in 56 minutes`. */
const waitOf = (message: string) => /(?:in|after|wait)\s+((?:\d+\s*(?:days?|hours?|hrs?|minutes?|mins?|seconds?|secs?|[dhms])\s*)+)/i.exec(message)?.[1]?.trim();

export interface Outcome {
  exit: number;
  timedOut: boolean;
  seconds: number;
  stdout: string;
  stderr: string;
  /** Root of the repo, to relativise paths. */
  root?: string;
  timeoutSeconds: number;
}

const snippet = (s: string, n = 200) => {
  const one = s.replace(/\s+/g, " ").trim();

  return one.length > n ? `${one.slice(0, n - 1)}…` : one;
};

/** Why a run that stopped for an auth, rate-limit or skipped-review reason is a skip, or undefined when it is not one. */
function skipReason(message: string, complete: StreamEvent | undefined, error: StreamEvent | undefined): string | undefined {
  if (error?.raw.phase === "auth" || (!complete && /not (logged in|authenticated)|unauthori[sz]ed|auth login/i.test(message))) {
    return `not authenticated: ${message || "run `coderabbit auth login`"}`;
  }

  if (/rate.?limit|too many (reviews|requests)|usage limit/i.test(message) && !complete) {
    const wait = waitOf(message);

    return `rate limited${wait ? `, back in ${wait}` : ""}: ${snippet(message)}`;
  }

  if (complete && text(complete.raw.status) === "review_skipped") return `CodeRabbit skipped the review: ${text(complete.raw.message) || "nothing to review"}`;

  return undefined;
}

const messageOf = (error: StreamEvent | undefined, complete: StreamEvent | undefined, stderr: string) => text(error?.raw.message) || text(error?.raw.error) || text(complete?.raw.message) || snippet(stderr);

const unreviewedOf = (complete: StreamEvent) => (isNumber(complete.raw.unreviewedFileCount) ? complete.raw.unreviewedFileCount : 0);

/** The reason for a failed run that said nothing itself; `unreadable` is the output when nothing in it parsed. */
function whyUnfinished(complete: StreamEvent | undefined, unreadable: string | undefined): string {
  if (complete) return "the review did not finish";

  return unreadable === undefined ? "the stream ended with no complete event" : `unreadable output: ${snippet(unreadable)}`;
}

/**
 * What a finished `coderabbit review --agent` run amounts to. A timeout is `timed-out`; an auth, install or rate-limit
 * problem is `skipped` with the reason; any other failure, or a stream that never completed, is `failed`. Findings
 * seen before a failure are kept, so partial work is not lost, and the status still says it was partial.
 */
export function outcomeOf(o: Outcome): CodeRabbitResult {
  const { events, stray } = parseStream(o.stdout);
  const findings = events.filter((e) => e.type === "finding").map((e) => toFinding(e, o.root));
  const ms = Math.round(o.seconds * 1000);
  const complete = events.findLast((e) => e.type === "complete");
  const error = events.findLast((e) => e.type === "error");
  const base = { persona: CODERABBIT, ms } as const;

  if (o.timedOut) {
    const kept = findings.length > 0 ? `; ${findings.length} findings seen before then are kept` : "";

    return { ...base, inScope: true, status: "timed-out", reason: `no result after ${Math.round(o.timeoutSeconds / 60)} min (review.coderabbit.timeout-seconds)${kept}`, findings };
  }

  const message = messageOf(error, complete, o.stderr);
  const skip = skipReason(message, complete, error);

  if (skip !== undefined) return { ...base, inScope: false, status: "skipped", reason: skip, findings: [] };

  if (o.exit !== 0 || !complete || text(complete.raw.outcome) === "failed" || error) {
    const why = message || whyUnfinished(complete, stray > 0 && events.length === 0 ? o.stdout : undefined);
    const kept = findings.length > 0 ? ` (incomplete: ${findings.length} findings kept)` : "";

    return { ...base, inScope: true, status: "failed", reason: `exit ${o.exit}: ${snippet(why)}${kept}`, findings };
  }

  const unreviewed = unreviewedOf(complete);
  const result: CodeRabbitResult = { ...base, inScope: true, status: "ok", findings };

  if (unreviewed > 0) result.reason = `${unreviewed} files were not reviewed`;

  return result;
}

/** A result for a reviewer that did not start: not installed, or not signed in. `required` (enabled: true) makes it a failure, else a skip. */
export const unavailable = (reason: string, required: boolean): CodeRabbitResult => ({ persona: CODERABBIT, inScope: required, status: required ? "failed" : "skipped", reason, findings: [] });

/**
 * Whether `coderabbit auth status --agent` says a review would be refused, as a reason; undefined when it does not say
 * (an unknown shape is not read as a failure: the review itself reports an auth error).
 */
export function authProblem(exit: number, stdout: string): string | undefined {
  const first = snippet(stdout.split("\n").find((l) => l.trim() !== "") ?? "", 120);

  if (exit !== 0) return `\`coderabbit auth status\` exited ${exit}${first ? `: ${first}` : ""}; run \`coderabbit auth login\``;

  for (const line of stdout.split("\n")) {
    try {
      const raw: Json = JSON.parse(line);

      if (!isRecord(raw)) continue;
      const cred = raw.reviewCredentialStatus;

      if (cred === "reauthentication_required" || cred === "refresh_unavailable") return `credentials need renewing (${cred}); run \`coderabbit auth login\``;

      if (raw.authenticated === false || raw.loggedIn === false) return "not signed in; run `coderabbit auth login`";
    } catch {
      // not an event line
    }
  }

  return undefined;
}
