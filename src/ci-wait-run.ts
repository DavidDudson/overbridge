import { readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { type ChecksRead, ciWait, type CiWaitDeps, type CiWaitOptions, type CiWaitResult, exitCodeOf, gatesRegex, RERUN_BUDGET, runIds, tailOf } from "./ci-wait";
import { checksReport, type CheckRow, parseServedView, type PrChecksTarget } from "./pr-checks";
import { call, startServer } from "./server-net";
import { isRecord, run, type RunResult } from "./util";

/** The real clock, `gh`, server and rerun budget for `overbridge ci wait`. */

export type Runner = (cmd: string[], opts?: { cwd?: string }) => RunResult;

/** The fields `gh pr checks` prints, matching `overbridge pr-checks`. */
const GH_FIELDS = "name,state,bucket,link";

/** Where reruns are counted: one small file, keys `<slug>#<pr>@<head>|<check>`. */
export const rerunsFile = (meta: string) => join(meta, "ci-reruns.json");

const KEPT_KEYS = 200;

export const keyOf = (t: PrChecksTarget, name: string) => `${t.slug}#${t.pr}@${t.head ?? ""}|${name}`;

export function readRerunCounts(meta: string): Record<string, number> {
  try {
    const parsed: unknown = JSON.parse(readFileSync(rerunsFile(meta), "utf8"));

    return isRecord(parsed) ? Object.fromEntries(Object.entries(parsed).filter((e): e is [string, number] => Number.isFinite(e[1]))) : {};
  } catch {
    return {};
  }
}

/** Add one rerun of `key`; best effort, and the file keeps only the newest keys. */
export function bumpRerunCount(meta: string, key: string) {
  try {
    const counts = readRerunCounts(meta);
    const next = Object.fromEntries([...Object.entries(counts).filter(([k]) => k !== key), [key, (counts[key] ?? 0) + 1] as const].slice(-KEPT_KEYS));
    const tmp = `${rerunsFile(meta)}.${process.pid}.tmp`;
    writeFileSync(tmp, JSON.stringify(next) + "\n");
    renameSync(tmp, rerunsFile(meta));
  } catch {
    // the budget is best effort: losing a count costs at most one extra rerun
  }
}

/** The PR's checks: the server's shared read when it can answer, else `gh pr checks`. `error` is why neither could. */
export async function readCheckRows(target: PrChecksTarget, gh: Runner = run): Promise<ChecksRead> {
  if (target.head !== undefined) {
    const r = await call("GET", `/pr-checks?repo=${encodeURIComponent(target.slug)}&pr=${target.pr}&head=${target.head}`, { timeoutMs: 60_000 });

    if (!r) startServer();
    else if (r.status === 200) {
      const reply = parseServedView(r.body);

      if (reply?.view) return { rows: checksReport(reply.view, target.head).rows };
    }
  }

  // `gh pr checks` exits 8 while checks are pending, but still prints the rows
  const out = gh(["gh", "pr", "checks", String(target.pr), "--json", GH_FIELDS], { cwd: target.dir });

  if (out.stdout === "") return { error: out.stderr || `gh pr checks exited ${out.code} with no output` };

  try {
    const rows: unknown = JSON.parse(out.stdout);

    if (!Array.isArray(rows)) return { error: "gh pr checks did not print a list" };

    // SAFETY: `gh pr checks --json name,state,bucket,link` prints exactly these fields
    const list = rows as CheckRow[];

    if (target.head === undefined) return { rows: list };

    // the served path rejects checks of another commit; so must this one, or a wait for HEAD B passes on A's green checks
    const view = gh(["gh", "pr", "view", String(target.pr), "--json", "headRefOid", "--jq", ".headRefOid"], { cwd: target.dir });
    const remoteHead = view.stdout.trim();

    if (!view.ok || remoteHead === "") return { error: view.stderr || "gh pr view could not read the PR head, so the checks cannot be tied to this commit" };

    // with no checks in this view, the report holds only the pending head-mismatch row, if any
    return { rows: [...list, ...checksReport({ headRefOid: remoteHead }, target.head).rows] };
  } catch {
    return { error: "gh pr checks printed something that is not JSON" };
  }
}

export interface RealDepsOptions {
  meta: string;
  gh?: Runner;
  sleep?: (ms: number) => Promise<void>;
  now?: () => number;
  note?: (text: string) => void;
}

/** The deps `ciWait` runs on for `target`. */
export function realCiWaitDeps(target: PrChecksTarget, o: RealDepsOptions): CiWaitDeps {
  const gh = o.gh ?? run;
  const cwd = { cwd: target.dir };

  return {
    checks: () => readCheckRows(target, gh),
    logTail: (row) => {
      const ids = runIds(row.link);

      if (!ids) return "";
      const out = gh(["gh", "run", "view", ...(ids.job ? ["--job", ids.job] : [ids.run]), "--log-failed"], cwd);

      return tailOf(out.stdout || out.stderr);
    },
    rerun: (row) => rerunRow(row, gh, target.dir),
    spent: (name) => readRerunCounts(o.meta)[keyOf(target, name)] ?? 0,
    spend: (name) => bumpRerunCount(o.meta, keyOf(target, name)),
    sleep: o.sleep ?? ((ms) => Bun.sleep(ms)),
    now: o.now ?? Date.now,
    note: o.note ?? ((text) => console.error(`overbridge ci: ${text}`)),
  };
}

/** Rerun the job `row` failed in; false when its link is no Actions run or `gh` refused. */
export function rerunRow(row: CheckRow, gh: Runner, dir: string): boolean {
  const ids = runIds(row.link);

  return ids !== undefined && gh(["gh", "run", "rerun", ...(ids.job ? ["--job", ids.job] : [ids.run, "--failed"])], { cwd: dir }).ok;
}

export interface CiWaitArgs {
  target: PrChecksTarget;
  /** `ci.gates` from the repo's config, unless `--gates` replaced it. */
  gates: readonly string[];
  intervalMs: number;
  timeoutMs: number;
  rerun: boolean;
  meta: string;
}

/** Run the wait, print the result as JSON on stdout, and resolve the exit code. */
export async function ciWaitMain(a: CiWaitArgs, out: (text: string) => void = (t) => void process.stdout.write(t), deps?: CiWaitDeps): Promise<number> {
  const opts: CiWaitOptions = { gates: gatesRegex(a.gates), intervalMs: a.intervalMs, timeoutMs: a.timeoutMs, rerun: a.rerun };
  const result: CiWaitResult = await ciWait(opts, deps ?? realCiWaitDeps(a.target, { meta: a.meta }));
  out(`${JSON.stringify(result)}\n`);

  return exitCodeOf(result);
}

/** How long `ci rerun` waits for GitHub to show the new attempt, so a `ci wait` right after it does not read the old failure as final. */
export interface Settle {
  tries: number;
  ms: number;
}

const SETTLE: Settle = { tries: 12, ms: 5000 };

async function settleRerun(target: PrChecksTarget, check: string, oldLink: string, gh: Runner, settle: Settle): Promise<void> {
  for (let i = 0; i < settle.tries; i++) {
    const read = await readCheckRows(target, gh);

    if ("error" in read) return;
    const row = read.rows.find((r) => r.name === check);

    if (row === undefined || row.link !== oldLink || (row.bucket !== "fail" && row.bucket !== "cancel")) return;
    await Bun.sleep(settle.ms);
  }
}

/** `ci rerun`: rerun `check`'s failed job once, within the same budget `ci wait` uses. Resolves the exit code. */
export async function ciRerunMain(target: PrChecksTarget, check: string, meta: string, out: (t: string) => void, gh: Runner = run, settle: Settle = SETTLE): Promise<number> {
  const read = await readCheckRows(target, gh);

  if ("error" in read) {
    out(`${JSON.stringify({ rerun: false, reason: read.error })}\n`);

    return 1;
  }

  const row = read.rows.find((r) => r.name === check && (r.bucket === "fail" || r.bucket === "cancel"));
  const spent = readRerunCounts(meta)[keyOf(target, check)] ?? 0;
  const reason = row === undefined ? `no failed check named '${check}'` : spent >= RERUN_BUDGET ? `'${check}' already had ${spent} reruns on this commit: treat the failure as real` : undefined;

  if (reason !== undefined || row === undefined) {
    out(`${JSON.stringify({ rerun: false, reason })}\n`);

    return 1;
  }

  if (!rerunRow(row, gh, target.dir)) {
    out(`${JSON.stringify({ rerun: false, reason: `'${check}' has no GitHub Actions job to rerun: ${row.link || "no link"}` })}\n`);

    return 1;
  }

  bumpRerunCount(meta, keyOf(target, check));
  await settleRerun(target, check, row.link, gh, settle);
  out(`${JSON.stringify({ rerun: true, check, spent: spent + 1 })}\n`);

  return 0;
}
