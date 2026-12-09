import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { bounded, TIMED_OUT_CODE } from "./bounded";
import { authProblem, CODERABBIT, CODERABBIT_BIN, type CodeRabbitConfig, type CodeRabbitResult, INSTALL_HINT, outcomeOf, reviewArgs, type ReviewScope, unavailable } from "./coderabbit";
import { loadRepoConfig } from "./project-config";
import { fail, isRecord, isString, run, spawnCwd } from "./util";
import { repoDir } from "./review-run";

/**
 * `overbridge review coderabbit <dir>`: run the CodeRabbit CLI over the diff `review plan` scoped, before anything is pushed,
 * and write `<dir>/coderabbit-cli.json` for `review aggregate`. One call blocks until the review ends or its time limit
 * (`review.coderabbit.timeout-seconds`), so `mob-review` starts it in the same message as the persona reviewers. Whatever
 * happens, the file is written: a missing CLI, no login, a rate limit, a timeout or a crash each leave a result whose
 * status and reason the coverage table shows, never an empty "clean" one.
 */

export const RESULT_FILE = `${CODERABBIT}.json`;

/** The raw event stream, kept beside the result for a person to read. Not `.json`, so the aggregate does not read it. */
export const STREAM_FILE = `${CODERABBIT}.ndjson`;

export interface ExecResult {
  exit: number;
  timedOut: boolean;
  stdout: string;
  stderr: string;
}

export interface RunDeps {
  /** Path of a program on PATH. */
  which: (bin: string) => string | undefined;
  /** Run a program in the repo, killed after `timeoutMs`. */
  exec: (argv: string[], timeoutMs: number) => Promise<ExecResult>;
  /** `git <args>` in the repo: stdout, or undefined when it failed. */
  git: (args: string[]) => string | undefined;
  read: (file: string) => string | undefined;
  write: (file: string, text: string) => void;
  now: () => number;
  root: string;
  config: CodeRabbitConfig;
}

/** How long `coderabbit auth status` may take. */
const AUTH_TIMEOUT_MS = 30_000;

interface PlanScope {
  mode: ReviewScope["mode"];
  base: string;
}

/** The scope `review plan` saved in `plan.json`. */
function planScope(text: string | undefined): PlanScope | undefined {
  try {
    const plan: unknown = JSON.parse(text ?? "");
    const scope = isRecord(plan) ? plan.scope : undefined;

    if (!isRecord(scope) || !isString(scope.base)) return undefined;

    return { mode: scope.mode === "working-tree" ? "working-tree" : "branch", base: scope.base };
  } catch {
    return undefined;
  }
}

/** Run the review and write the reviewer file. Never throws for a CodeRabbit problem: that is the result's status. */
export async function reviewCoderabbit(dir: string, deps: RunDeps): Promise<CodeRabbitResult> {
  const { config } = deps;
  const required = config.enabled === true;

  const finish = (result: CodeRabbitResult, stream?: string): CodeRabbitResult => {
    deps.write(join(dir, RESULT_FILE), `${JSON.stringify(result)}\n`);

    if (stream !== undefined) deps.write(join(dir, STREAM_FILE), stream);

    return result;
  };

  if (config.enabled === false) return finish({ persona: CODERABBIT, inScope: false, status: "skipped", reason: "review.coderabbit.enabled is false", findings: [] });

  const plan = planScope(deps.read(join(dir, "plan.json")));

  if (!plan) fail(`${join(dir, "plan.json")} not found or has no scope: run overbridge review plan --out ${dir} first`);

  if (!deps.which(CODERABBIT_BIN)) return finish(unavailable(`the coderabbit CLI is not on PATH: ${INSTALL_HINT}`, required));

  const auth = await deps.exec([CODERABBIT_BIN, "auth", "status", "--agent"], AUTH_TIMEOUT_MS).catch((): ExecResult => ({ exit: 0, timedOut: true, stdout: "", stderr: "" }));
  const problem = auth.timedOut ? undefined : authProblem(auth.exit, auth.stdout);

  if (problem) return finish(unavailable(`CodeRabbit is not usable: ${problem}`, required));

  const baseCommit = deps.git(["merge-base", plan.base, "HEAD"]);

  if (!baseCommit) return finish({ persona: CODERABBIT, inScope: true, status: "failed", reason: `git merge-base ${plan.base} HEAD failed, so the review scope is unknown`, findings: [] });

  const started = deps.now();
  const timeoutMs = config.timeoutSeconds * 1000;
  let ran: ExecResult;

  try {
    ran = await deps.exec([CODERABBIT_BIN, ...reviewArgs({ mode: plan.mode, baseCommit }, config.flags)], timeoutMs);
  } catch (error) {
    return finish({ persona: CODERABBIT, inScope: true, status: "failed", reason: `could not start ${CODERABBIT_BIN}: ${error instanceof Error ? error.message : String(error)}`, findings: [] });
  }

  const seconds = (deps.now() - started) / 1000;

  const result = outcomeOf({ ...ran, seconds, root: deps.root, timeoutSeconds: config.timeoutSeconds });

  return finish(result, ran.stdout);
}

/** The real deps: the repo's worktree, its config, `Bun.spawn` under a time limit. */
export function realDeps(root: string): RunDeps {
  const config = loadRepoConfig(root).review.coderabbit;

  return {
    which: (bin) => Bun.which(bin) ?? undefined,
    async exec(argv, timeoutMs) {
      const child = Bun.spawn({ cmd: argv, cwd: spawnCwd(root), stdin: "ignore", stdout: "pipe", stderr: "pipe", detached: true });
      const [code, stdout, stderr] = await Promise.all([bounded(child, timeoutMs), new Response(child.stdout).text(), new Response(child.stderr).text()]);

      return { exit: code, timedOut: code === TIMED_OUT_CODE, stdout, stderr };
    },
    git: (args) => {
      const r = run(["git", ...args], { cwd: root });

      return r.ok && r.stdout ? r.stdout : undefined;
    },
    read: (file) => (existsSync(file) ? readFileSync(file, "utf8") : undefined),
    write: (file, text) => writeFileSync(file, text, { mode: 0o600 }),
    now: Date.now,
    root,
    config,
  };
}

interface CommandSummary {
  status: string;
  findings: number;
  file: string;
  reason?: string;
}

/** `review coderabbit <dir>`: the JSON line `{status, reason?, findings, file}` for the agent. */
export async function reviewCoderabbitCommand(dir: string): Promise<string> {
  const result = await reviewCoderabbit(dir, realDeps(repoDir()));
  const out: CommandSummary = { status: result.status, findings: result.findings.length, file: join(dir, RESULT_FILE) };

  if (result.reason) out.reason = result.reason;

  return JSON.stringify(out);
}
