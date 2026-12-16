// Regenerates crates/ob-history/tests/golden/views: what the TypeScript `overbridge history` prints over the perf fixture
// (crates/ob-history/tests/golden/perf/meta) with the clock pinned and a price table in the root config.
// Run: TZ=UTC bun tools/history-views-golden.ts
import { cpSync, mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const crates = join(import.meta.dir, "..", "crates", "ob-history", "tests", "golden");
const out = join(crates, "views");

const CONFIG = `version: 1
prices:
  claude-sonnet-5-5: { input: 3, output: 15, cache-write-5m: 3.75, cache-write-1h: 6, cache-read: 0.3 }
  claude-opus-5-5: { input: 15, output: 75, cache-read: 1.5 }
working-hours:
  days: [mon, tue, wed, thu, fri]
  start: "09:00"
  end: "17:00"
  breaks: [{ start: "12:00", end: "13:00" }]
`;

export const CASES: [string, string[]][] = [
  ["summary.txt", []],
  ["summary.json", ["--json"]],
  ["summary-alpha.txt", ["--ws", "alpha"]],
  ["summary-24h.txt", ["--hours", "24"]],
  ["total.txt", ["--by", "total"]],
  ["total.json", ["--by", "total", "--json"]],
  ["commands.txt", ["--by", "commands"]],
  ["commands.json", ["--by", "commands", "--json"]],
  ["commands-slow.txt", ["--by", "commands", "--slower-than", "10s"]],
  ["commands-failed.txt", ["--by", "commands", "--failed"]],
  ["repo.txt", ["--by", "repo"]],
  ["repo.json", ["--by", "repo", "--json"]],
  ["repo-24h.txt", ["--by", "repo", "--hours", "24"]],
  ["calls.txt", ["--by","calls"]],
  ["calls.json", ["--by","calls","--json"]],
  ["calls-alpha.txt", ["--by","calls","--ws","alpha"]],
  ["calls-bash.txt", ["--by","calls","--tool","bash"]],
  ["calls-repl.txt", ["--by","calls","--tool","repl"]],
  ["calls-failed.txt", ["--by","calls","--failed"]],
  ["calls-slow.txt", ["--by","calls","--slower-than","5s"]],
  ["calls-retried.txt", ["--by","calls","--retried"]],
  ["calls-large.txt", ["--by","calls","--larger-than","10k"]],
  ["calls-24h.txt", ["--by","calls","--hours","24"]],
  ["patterns.txt", ["--by","patterns"]],
  ["patterns.json", ["--by","patterns","--json"]],
  ["output.txt", ["--by","output"]],
  ["output.json", ["--by","output","--json"]],
  ["retries.txt", ["--by","retries"]],
  ["retries.json", ["--by","retries","--json"]],
  ["repl.txt", ["--by","repl"]],
  ["repl.json", ["--by","repl","--json"]],
  ["chains.txt", ["--by","chains"]],
  ["chains.json", ["--by","chains","--json"]],
  ["failures.txt", ["--by","failures"]],
  ["failures.json", ["--by","failures","--json"]],
  ["scripts.txt", ["--by","scripts"]],
  ["scripts.json", ["--by","scripts","--json"]],
  ["gates.txt", ["--by","gates"]],
  ["gates.json", ["--by","gates","--json"]],
  ["patterns-24h.txt", ["--by","patterns","--hours","24"]],
  ["cache.txt", ["--by","cache"]],
  ["cache.json", ["--by","cache","--json"]],
  ["blocked.txt", ["--by","blocked"]],
  ["blocked.json", ["--by","blocked","--json"]],
  ["context.txt", ["--by","context"]],
  ["context.json", ["--by","context","--json"]],
  ["denials.txt", ["--by","denials"]],
  ["denials.json", ["--by","denials","--json"]],
  ["jobs-none.txt", ["--by","jobs"]],
  ["errors.txt", ["--by","errors"]],
  ["errors.json", ["--by","errors","--json"]],
  ["errors-24h.txt", ["--by","errors","--hours","24"]],
  ["skills.txt", ["--by","skills"]],
  ["skills.json", ["--by","skills","--json"]],
  ["skills-alpha.txt", ["--by","skills","--ws","alpha"]],
];

/** The stats views that read the links snapshots, the usage series, the limits and the review records. */
export const STATS: [string, string[]][] = [
  ["prs.txt", ["--by", "prs"]],
  ["prs.json", ["--by", "prs", "--json"]],
  ["prs-alpha.txt", ["--by", "prs", "--ws", "alpha"]],
  ["prs-24h.txt", ["--by", "prs", "--hours", "24"]],
  ["prs-96h.json", ["--by", "prs", "--hours", "96", "--json"]],
  ["usage.txt", ["--by", "usage"]],
  ["usage.json", ["--by", "usage", "--json"]],
  ["usage-alpha.txt", ["--by", "usage", "--ws", "alpha"]],
  ["usage-24h.txt", ["--by", "usage", "--hours", "24"]],
  ["usage-1h.txt", ["--by", "usage", "--hours", "1"]],
  ["machine.txt", ["--by", "machine"]],
  ["machine.json", ["--by", "machine", "--json"]],
  ["machine-24h.txt", ["--by", "machine", "--hours", "24"]],
  ["machine-1h.json", ["--by", "machine", "--hours", "1", "--json"]],
  ["reviews.txt", ["--by", "reviews"]],
  ["reviews.json", ["--by", "reviews", "--json"]],
  ["reviews-24h.txt", ["--by", "reviews", "--hours", "24"]],
  ["reviews-1h.txt", ["--by", "reviews", "--hours", "1"]],
];

/** The same views over a set with no links, no usage series and no review records. */
export const NONE: [string, string[]][] = [
  ["edge-prs.txt", ["--by", "prs"]],
  ["edge-prs.json", ["--by", "prs", "--json"]],
  ["edge-usage.txt", ["--by", "usage"]],
  ["edge-usage.json", ["--by", "usage", "--json"]],
  ["edge-machine.txt", ["--by", "machine"]],
  ["edge-machine.json", ["--by", "machine", "--json"]],
  ["edge-reviews.txt", ["--by", "reviews"]],
  ["edge-reviews.json", ["--by", "reviews", "--json"]],
];

/** Claimed workspaces with state.json (crates/ob-history/tests/golden/idle): turns, no turn, iceboxed, being removed, none claimed. */
export const IDLE: [string, string[]][] = [["idle.txt", ["--idle"]], ["idle.json", ["--idle","--json"]]];

/** `--by prs` over a claimed workspace (crates/ob-history/tests/golden/claimed): its links are built from state.json, the top cache and the earlier snapshot. */
export const CLAIMED: [string, string[]][] = [["claimed-prs.txt", ["--by","prs"]], ["claimed-prs.json", ["--by","prs","--json"]], ["claimed-prs-24h.txt", ["--by","prs","--hours","24"]]];

/** Record-only views over the `rec` set: Nx checks, CI and prompt waits, context records, denials, a second workspace and the job history. */
export const REC: [string, string[]][] = [
  ["rec-cache.txt", ["--by","cache"]],
  ["rec-cache.json", ["--by","cache","--json"]],
  ["rec-blocked.txt", ["--by","blocked"]],
  ["rec-blocked.json", ["--by","blocked","--json"]],
  ["rec-blocked-rb.txt", ["--by","blocked","--ws","rb"]],
  ["rec-context.txt", ["--by","context"]],
  ["rec-context.json", ["--by","context","--json"]],
  ["rec-denials.txt", ["--by","denials"]],
  ["rec-denials.json", ["--by","denials","--json"]],
  ["rec-queue.txt", ["--by","queue"]],
  ["rec-queue.json", ["--by","queue","--json"]],
  ["rec-queue-rb.txt", ["--by","queue","--ws","rb"]],
  ["rec-jobs.txt", ["--by","jobs"]],
  ["rec-jobs.json", ["--by","jobs","--json"]],
  ["rec-jobs-3h.txt", ["--by","jobs","--hours","3"]],
  ["rec-jobs-3h.json", ["--by","jobs","--hours","3","--json"]],
  ["rec-jobs-1h.txt", ["--by","jobs","--hours","1"]],
];

/** The hand-built set (crates/ob-history/tests/golden/edge): git gates, chains, retries, scripts, REPL nesting, open calls, context deltas. */
export const EDGE: [string, string[]][] = [["edge-errors.txt",["--by","errors"]],["edge-skills.txt",["--by","skills"]],["edge-skills.json",["--by","skills","--json"]],["edge-calls.txt",["--by","calls"]],["edge-calls.json",["--by","calls","--json"]],["edge-calls-retried.txt",["--by","calls","--retried"]],["edge-calls-large.txt",["--by","calls","--larger-than","50k"]],["edge-calls-failed.txt",["--by","calls","--failed"]],["edge-calls-repl.txt",["--by","calls","--tool","repl"]],["edge-calls-slow.json",["--by","calls","--slower-than","1500ms","--json"]],["edge-patterns.txt",["--by","patterns"]],["edge-patterns.json",["--by","patterns","--json"]],["edge-output.txt",["--by","output"]],["edge-output.json",["--by","output","--json"]],["edge-retries.txt",["--by","retries"]],["edge-retries.json",["--by","retries","--json"]],["edge-repl.txt",["--by","repl"]],["edge-repl.json",["--by","repl","--json"]],["edge-chains.txt",["--by","chains"]],["edge-chains.json",["--by","chains","--json"]],["edge-failures.txt",["--by","failures"]],["edge-failures.json",["--by","failures","--json"]],["edge-scripts.txt",["--by","scripts"]],["edge-scripts.json",["--by","scripts","--json"]],["edge-gates.txt",["--by","gates"]],["edge-gates.json",["--by","gates","--json"]]];

rmSync(out, { recursive: true, force: true });

mkdirSync(out, { recursive: true });

const cli = join(import.meta.dir, "..", "src", "cli.ts");
const clock = join(import.meta.dir, "history-golden-clock.ts");

/** Any JSON value: the links snapshots are written back as read. */
type Json = string | number | boolean | null | Json[] | { [key: string]: Json };

/** The links snapshots `readSnapshot` reads, from the deps file's links (what the Rust side reads them from). */
function snapshots(set: string, root: string) {
  // SAFETY: deps.json is recorded by this tool and always carries a links object.
  const deps = JSON.parse(readFileSync(join(crates, set, "deps.json"), "utf8")) as { links: Record<string, Json> };

  mkdirSync(join(root, ".overbridge", "links"), { recursive: true });

  for (const [ws, links] of Object.entries(deps.links)) writeFileSync(join(root, ".overbridge", "links", `${ws}.json`), JSON.stringify(links));
}

function record(set: string, cases: [string, string[]][], links = false) {
  const root = mkdtempSync(join(tmpdir(), "history-views-golden-"));

  cpSync(join(crates, set, "meta"), join(root, ".overbridge"), { recursive: true });
  writeFileSync(join(root, "config.yml"), CONFIG);

  if (links) snapshots(set, root);

  for (const [name, args] of cases) {
    const proc = Bun.spawnSync({ cmd: [process.execPath, "--preload", clock, cli, "history", ...args], env: { ...process.env, OVERBRIDGE_ROOT: root, OVERBRIDGE_NAME: "", TZ: "UTC" }, stdout: "pipe", stderr: "pipe" });

    if (proc.exitCode !== 0) throw new Error(`${name}: ${proc.stderr.toString()}`);
    writeFileSync(join(out, name), proc.stdout.toString());
  }

  rmSync(root, { recursive: true, force: true });
}

record("perf", CASES);

record("perf", STATS, true);

record("edge", [...EDGE, ...NONE]);

record("rec", REC);

record("idle", IDLE);

record("claimed", CLAIMED);

console.log("wrote", out);
