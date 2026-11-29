import { CheckBucket, type CheckRow } from "./pr-checks";

/**
 * `overbridge ci wait`: block until a PR's checks finish, so no agent polls in a shell loop. Pure: the loop reads checks,
 * logs, reruns, the clock and the rerun budget through `CiWaitDeps`.
 *
 * Checks that wait for a person (`gates`) are reported but never waited on. A failure whose log looks like infrastructure
 * (a timeout, a 5xx while downloading a tool, a lost runner) is rerun, at most `RERUN_BUDGET` times per check and commit.
 */

/** Reruns of one check on one commit before its failure is reported as real. */
export const RERUN_BUDGET = 2;

/** How long a PR may report no checks at all before `ci wait` gives up on them appearing. */
export const NO_CHECKS_GRACE_MS = 120_000;

/** Lines of a failed run's log kept for the report. */
export const LOG_TAIL_LINES = 40;

export const FailClass = { Infra: "infra", Fail: "fail", Cancel: "cancel" } as const;

export type FailClass = (typeof FailClass)[keyof typeof FailClass];

export interface FailedCheck {
  name: string;
  class: FailClass;
  link: string;
  logTail: string;
  /** Reruns this check has had on this commit. */
  reruns: number;
}

export interface GateRow {
  name: string;
  bucket: CheckBucket;
  link: string;
}

export interface CiWaitResult {
  green: boolean;
  failed: FailedCheck[];
  gates: GateRow[];
  /** Names of the checks `ci wait` reran. */
  rerun: string[];
  /** Non-gate checks still unfinished when it gave up. */
  unfinished: string[];
  timedOut: boolean;
  /** The PR reported no checks within the grace period. */
  noChecks: boolean;
}

export interface CiWaitOptions {
  gates: RegExp | undefined;
  intervalMs: number;
  timeoutMs: number;
  rerun: boolean;
}

/** One read of the PR's checks: its rows, or why they could not be read (the loop keeps waiting). */
export type ChecksRead = { rows: CheckRow[] } | { error: string };

/** What the loop reads and does, injected so tests need no `gh`, server or clock. */
export interface CiWaitDeps {
  checks: () => Promise<ChecksRead>;
  /** The tail of a failed check's log; empty when it has none (a commit status, not an Actions job). */
  logTail: (row: CheckRow) => string;
  /** Rerun a failed check's job; false when it cannot be (no run to rerun, or `gh` failed). */
  rerun: (row: CheckRow) => boolean;
  /** Reruns spent so far on `name` for this commit. */
  spent: (name: string) => number;
  spend: (name: string) => void;
  sleep: (ms: number) => Promise<void>;
  now: () => number;
  note: (text: string) => void;
}

const INFRA_PATTERNS: readonly RegExp[] = [
  /\bETIMEDOUT\b|\bECONNRESET\b|\bECONNREFUSED\b|\bEAI_AGAIN\b|socket hang up/i,
  /\b(?:HTTP\/[\d.]+\s+|status(?: code)?:?\s*|error:?\s*)5\d\d\b/i,
  /\b50[234]\s+(?:Bad Gateway|Service Unavailable|Gateway Time-?out)/i,
  /the runner has received a shutdown signal|lost communication with the server|runner .* (?:was )?(?:lost|disconnected)/i,
  /operation was canceled|the job was canceled because/i,
  /API rate limit exceeded|secondary rate limit/i,
  /Unable to (?:download|resolve|connect)|Could not resolve host|Temporary failure in name resolution|TLS handshake timeout/i,
  /No space left on device/i,
];

/** Whether a failed check's log tail reads as infrastructure rather than this branch's code. Conservative: no match is `fail`. */
export const looksInfra = (tail: string): boolean => INFRA_PATTERNS.some((re) => re.test(tail));

/** The class of a failed row: `cancel` for a cancelled run, `infra` when its log tail looks like it, else `fail`. */
export function classify(row: CheckRow, tail: string): FailClass {
  if (row.bucket === CheckBucket.Cancel) return FailClass.Cancel;

  return looksInfra(tail) ? FailClass.Infra : FailClass.Fail;
}

/** The Actions run and job ids in a check's link (`…/actions/runs/<run>/job/<job>`); undefined for any other link. */
export function runIds(link: string): { run: string; job?: string } | undefined {
  const m = /\/actions\/runs\/(\d+)(?:\/jobs?\/(\d+))?/.exec(link);

  return m?.[1] === undefined ? undefined : m[2] === undefined ? { run: m[1] } : { run: m[1], job: m[2] };
}

/** Keep the last `lines` lines of `log`. */
export const tailOf = (log: string, lines = LOG_TAIL_LINES): string => log.split("\n").slice(-lines).join("\n").trim();

/** The gate regex from patterns, case-insensitive; undefined for none. */
export const gatesRegex = (patterns: readonly string[]): RegExp | undefined => (patterns.length === 0 ? undefined : new RegExp(patterns.map((p) => `(?:${p})`).join("|"), "i"));

const isFailed = (row: CheckRow) => row.bucket === CheckBucket.Fail || row.bucket === CheckBucket.Cancel;

/** What the newest successful read showed, kept for a timeout's report. */
interface Snapshot {
  gates: GateRow[];
  failed: FailedCheck[];
  unfinished: string[];
}

/** Wait for `deps.checks()` to settle; see the file comment. */
export async function ciWait(opts: CiWaitOptions, deps: CiWaitDeps): Promise<CiWaitResult> {
  const start = deps.now();
  const rerun: string[] = [];
  // a rerun gets new job ids, so a link already rerun that still reads failed is the old attempt, not a new failure
  const rerunLinks = new Set<string>();
  const classes = new Map<string, { cls: FailClass; tail: string }>();
  let firstEmpty: number | undefined;
  let last: Snapshot = { gates: [], failed: [], unfinished: [] };

  for (;;) {
    const got = await deps.checks();

    if ("error" in got) deps.note(`reading checks failed, will retry: ${got.error}`);
    else {
      const gates = got.rows.filter((r) => opts.gates?.test(r.name)).map((r): GateRow => ({ name: r.name, bucket: r.bucket, link: r.link }));
      const rows = got.rows.filter((r) => !opts.gates?.test(r.name));
      const unfinished = rows.filter((r) => r.bucket === CheckBucket.Pending).map((r) => r.name);
      const failed: FailedCheck[] = [];

      for (const row of rows.filter(isFailed)) {
        if (rerunLinks.has(row.link)) {
          unfinished.push(row.name);
          continue;
        }

        const known = classes.get(row.link) ?? (() => {
          const tail = tailOf(deps.logTail(row));
          const entry = { cls: classify(row, tail), tail };
          classes.set(row.link, entry);

          return entry;
        })();

        if (opts.rerun && known.cls === FailClass.Infra && deps.spent(row.name) < RERUN_BUDGET && deps.rerun(row)) {
          deps.spend(row.name);
          rerun.push(row.name);
          rerunLinks.add(row.link);
          unfinished.push(row.name);
          deps.note(`reran ${row.name} (${deps.spent(row.name)}/${RERUN_BUDGET}): its log looks like infrastructure`);
          continue;
        }

        failed.push({ name: row.name, class: known.cls, link: row.link, logTail: known.tail, reruns: deps.spent(row.name) });
      }

      last = { gates, failed, unfinished };
      firstEmpty = rows.length + gates.length === 0 ? (firstEmpty ?? deps.now()) : undefined;
      const result = (over: Partial<CiWaitResult>): CiWaitResult => ({ green: false, failed, gates, rerun, unfinished, timedOut: false, noChecks: false, ...over });

      if (firstEmpty !== undefined && deps.now() - firstEmpty >= NO_CHECKS_GRACE_MS) return result({ noChecks: true });

      if (rows.length > 0 && unfinished.length === 0) return result({ green: failed.length === 0 });

      // only gates on the PR: nothing to wait for, and nothing has proved it green
      if (rows.length === 0 && gates.length > 0) return result({});
    }

    if (deps.now() - start >= opts.timeoutMs) {
      return { green: false, failed: last.failed, gates: last.gates, rerun, unfinished: last.unfinished, timedOut: true, noChecks: false };
    }

    await deps.sleep(opts.intervalMs);
  }
}

/** The exit code for a result: 0 green, 124 timed out, else 1. */
export const exitCodeOf = (r: CiWaitResult): number => (r.green ? 0 : r.timedOut ? 124 : 1);
