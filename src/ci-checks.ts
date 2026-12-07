import { CheckBucket, type CheckRow } from "./pr-checks";

/**
 * Shared reading of a PR's failed checks: how a failure is classed (a log that looks like infrastructure is worth a rerun, at
 * most `RERUN_BUDGET` times per check and commit), Actions run ids, log tails and the gate regex. `ci rerun`, `ci logs` and
 * `pr status` use it.
 */

/** Reruns of one check on one commit before its failure is reported as real. */
export const RERUN_BUDGET = 2;

/** Lines of a failed run's log kept for the report. */
export const LOG_TAIL_LINES = 40;

export const FailClass = { Infra: "infra", Fail: "fail", Cancel: "cancel" } as const;

export type FailClass = (typeof FailClass)[keyof typeof FailClass];

/** One read of the PR's checks: its rows, or why they could not be read (the loop keeps waiting). */
export type ChecksRead = { rows: CheckRow[] } | { error: string };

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
