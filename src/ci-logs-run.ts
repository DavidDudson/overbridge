import { bounded, TIMED_OUT_CODE } from "./bounded";
import { timeoutMs } from "./timeouts";
import { join } from "node:path";
import { CheckBucket, type CheckRow, type PrChecksTarget } from "./pr-checks";
import { runIds } from "./ci-checks";
import { fetchLogs, fileStore, type GhResult, type LogsDeps, type LogsReply, type LogsRequest, type RenderOptions, renderSections } from "./ci-logs";
import { readCheckRows } from "./ci-rerun-run";
import { metaDir } from "./paths";
import { call, startServer } from "./server-net";

/** The real `gh`, server and cache for `overbridge ci logs`. */

/** Where the trimmed logs are cached. */
export const logsDir = (meta: string) => join(meta, "ci-logs");

/** `gh` as an async child; a missing binary reads as a failure. */
export async function ghAsync(args: string[]): Promise<GhResult> {
  try {
    const p = Bun.spawn(["gh", ...args], { stdout: "pipe", stderr: "pipe", stdin: "ignore" });
    const [stdout, stderr, code] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text(), bounded(p, timeoutMs("refresh"))]);

    return { ok: code === 0, stdout, stderr: code === TIMED_OUT_CODE ? "gh timed out" : stderr };
  } catch (e) {
    return { ok: false, stdout: "", stderr: e instanceof Error ? e.message : String(e) };
  }
}

/** The deps the server runs on: the shared gate decides when gh may be called. */
export const serverLogsDeps = (gate: { paused: () => string | undefined; onLimited: (text: string) => void }, meta = metaDir()): LogsDeps => ({ gh: ghAsync, store: fileStore(logsDir(meta)), ...gate });

/** One request: the server's cache and rate-limit gate when it answers, else this process with no gate. */
export async function sendLogs(req: LogsRequest): Promise<LogsReply> {
  const r = await call("POST", "/ci/logs", { timeoutMs: 120_000, body: JSON.stringify(req) });

  if (!r) startServer();
  else if (r.status === 200) {
    try {
      // SAFETY: the server sends a LogsReply
      return JSON.parse(r.body) as LogsReply;
    } catch {
      // fall through to the direct read
    }
  }

  return fetchLogs(req, serverLogsDeps({ paused: () => undefined, onLimited: () => undefined }));
}

export interface CiLogsArgs {
  /** The PR whose failed checks are read; absent with --run. */
  target?: PrChecksTarget;
  /** owner/name, for --run. */
  slug: string;
  run?: string;
  tail: number;
}

export interface CiLogsDeps {
  rows: () => Promise<{ rows: CheckRow[] } | { error: string }>;
  fetch: (req: LogsRequest) => Promise<LogsReply>;
  out: (text: string) => void;
}

const MAX_JOBS = 5;

const isFailed = (r: CheckRow) => r.bucket === CheckBucket.Fail || r.bucket === CheckBucket.Cancel;

interface ShowContext {
  label: string;
  args: CiLogsArgs;
  run: string | undefined;
  checkOf: (job: string) => string;
  out: (t: string) => void;
}

function show(reply: LogsReply, { label, args: a, run, checkOf, out }: ShowContext): number {
  if (!reply.ok) {
    out(label + ": " + (reply.paused ? "GitHub is rate limited, " : "") + reply.reason + "\n");

    return 1;
  }

  const how = reply.cached ? "cached" : reply.live ? "live, run not finished" : "fetched";

  if (reply.sections.length === 0) {
    out(label + ": no failed step output (" + (reply.conclusion ?? how) + ")\n");

    return 0;
  }

  const render: RenderOptions = { tail: a.tail, checkOf };

  if (a.target) render.pr = a.target.pr;

  if (run) render.run = run;
  out(label + " [" + how + "]\n" + renderSections(reply.sections, render) + "\n");

  return 0;
}

/** Print the failing step output for a run, or for each failed check of a PR. Resolves the exit code: 1 when a read failed. */
export async function ciLogs(a: CiLogsArgs, deps: CiLogsDeps): Promise<number> {
  if (a.run !== undefined) {
    return show(await deps.fetch({ slug: a.slug, run: a.run }), { label: "run " + a.run, args: a, run: a.run, checkOf: (j) => j, out: deps.out });
  }

  const read = await deps.rows();

  if ("error" in read) {
    deps.out("could not read the PR's checks: " + read.error + "\n");

    return 1;
  }

  const bad = read.rows.filter(isFailed);
  const pending = read.rows.filter((r) => r.bucket === CheckBucket.Pending).length;

  if (bad.length === 0) {
    deps.out(pending > 0 ? pending + " checks still running, none failed yet\n" : "no failed checks\n");

    return 0;
  }

  const seen = new Set<string>();
  let code = 0;
  let shown = 0;

  for (const row of bad) {
    const ids = runIds(row.link);

    if (!ids) {
      deps.out("check '" + row.name + "' has no GitHub Actions job: " + (row.link || "no link") + "\n");
      continue;
    }

    const key = ids.job ?? "run" + ids.run;

    if (seen.has(key)) continue;
    seen.add(key);

    if (shown++ >= MAX_JOBS) continue;
    const req: LogsRequest = ids.job ? { slug: a.slug, job: ids.job } : { slug: a.slug, run: ids.run };
    code = Math.max(code, show(await deps.fetch(req), { label: "check '" + row.name + "'", args: a, run: ids.run, checkOf: () => row.name, out: deps.out }));
  }

  if (seen.size > MAX_JOBS) deps.out("(" + (seen.size - MAX_JOBS) + " more failed checks not shown; pass --run <id> for one)\n");

  return code;
}

export const realCiLogsDeps = (target: PrChecksTarget | undefined): CiLogsDeps => ({
  rows: () => (target ? readCheckRows(target) : Promise.resolve({ error: "no PR" })),
  fetch: sendLogs,
  out: (t) => void process.stdout.write(t),
});
