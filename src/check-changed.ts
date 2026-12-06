import { splitCommand } from "./guard-orchestrator";
import { isString } from "./util";
import { buildSummary, type Failure, failuresByFile, nxRerun, type NxRun, Outcome, outcomeOfExit, parseNxRun, type Row, type Summary } from "./check-summary";

/**
 * `overbridge check <repo> --changed`: work out what the branch changed, run the repo's lint, typecheck and test targets for
 * it, run every one to the end even after a failure, and print one summary. A repo with Nx gets a single `nx run-many` over
 * the affected projects; any other repo runs each configured command as its own check. Pure over injected steps, so the
 * queue, scope refusals and time limit are whatever `overbridge check` already applies to each step.
 */

export const DEFAULT_TARGETS = ["lint", "typecheck", "test"];

export interface ChangedPlan {
  repo: string;
  /** The ref the changes are measured against (Nx only). */
  base: string;
  /** Targets to run, in order. */
  targets: readonly string[];
  /** Whether the repo uses Nx (an `nx.json`). */
  nx: boolean;
  /** For a repo without Nx: the repo's `commands` by name. */
  commands: Readonly<Record<string, string | undefined>>;
}

/** One queued check with its output captured. */
export interface StepResult {
  code: number;
  output: string;
  wallMs: number;
  /** Time spent waiting in the check queue, when the history says. */
  queuedMs?: number | undefined;
}

export interface ChangedDeps {
  step: (cmd: string[]) => Promise<StepResult>;
  log: (line: string) => void;
}

/** The project names `nx show projects --json` printed; warnings around the array are skipped. */
export function parseProjectList(output: string): string[] | undefined {
  const start = output.indexOf("[");
  const end = output.lastIndexOf("]");

  if (start < 0 || end < start) return undefined;

  try {
    const parsed: unknown = JSON.parse(output.slice(start, end + 1));

    return Array.isArray(parsed) && parsed.every(isString) ? parsed : undefined;
  } catch {
    return undefined;
  }
}

const tail = (output: string, n = 3) => output.split("\n").filter((l) => l.trim()).slice(-n);

async function nxChanged(plan: ChangedPlan, deps: ChangedDeps): Promise<Summary> {
  const listed = await deps.step(["nx", "show", "projects", "--affected", `--base=${plan.base}`, "--json"]);
  const projects = listed.code === 0 ? parseProjectList(listed.output) : undefined;

  if (!projects) {
    deps.log(`overbridge check --changed: could not list the projects changed since ${plan.base} (exit ${listed.code})\n${tail(listed.output).join("\n")}`);

    return { exitCode: listed.code === 0 ? 1 : listed.code, text: "" };
  }

  if (!projects.length) {
    deps.log(`overbridge check --changed: no project changed since ${plan.base}; nothing to run`);

    return { exitCode: 0, text: "" };
  }

  deps.log(`overbridge check --changed: ${projects.length} changed projects, running ${plan.targets.join(", ")} to the end: ${projects.join(", ")}`);

  const run = await deps.step(["nx", "run-many", "-t", ...plan.targets, "-p", projects.join(","), "--output-style=static"]);
  const parsed: NxRun = parseNxRun(run.output);
  const outcome = outcomeOfExit(run.code);
  let rows: Row[] = parsed.rows.map((r) => ({ ...r, queueWaitMs: run.queuedMs }));
  let failures: Failure[] = failuresByFile(parsed);

  if (outcome !== Outcome.Pass && !rows.some((r) => r.outcome !== Outcome.Pass)) {
    // killed, timed out, or nx failed before naming a task: say so instead of reporting a pass
    rows = [...rows, { project: "(run)", target: plan.targets.join("+"), outcome, durationMs: run.wallMs, queueWaitMs: run.queuedMs }];
    failures = [...failures, { file: "(run)", lines: tail(run.output) }];
  }

  const rerun = outcome === Outcome.Pass ? [] : outcome === Outcome.Fail && parsed.rows.some((r) => r.outcome !== Outcome.Pass) ? nxRerun(rows) : [`nx run-many -t ${plan.targets.join(" ")} -p ${projects.join(",")} --output-style=static`];

  return buildSummary({ repo: plan.repo, rows, failures, rerun, totalMs: run.wallMs });
}

async function commandsChanged(plan: ChangedPlan, deps: ChangedDeps): Promise<Summary> {
  const rows: Row[] = [];
  const failures: Failure[] = [];
  const rerun: string[] = [];
  let total = 0;

  for (const target of plan.targets) {
    const command = plan.commands[target];

    if (!command) {
      deps.log(`overbridge check --changed: ${plan.repo} has no \`commands.${target}\`; skipped`);
      continue;
    }

    const split = splitCommand(command);
    const words = "segments" in split && split.segments.length === 1 ? split.segments[0] : undefined;

    if (!words) {
      rows.push({ project: plan.repo, target, outcome: Outcome.Fail });
      failures.push({ file: `commands.${target}`, lines: ["not one simple command, so overbridge check cannot run it"] });
      continue;
    }

    const res = await deps.step(words);
    const outcome = outcomeOfExit(res.code);
    total += res.wallMs;
    rows.push({ project: plan.repo, target, outcome, durationMs: res.wallMs, queueWaitMs: res.queuedMs });

    if (outcome !== Outcome.Pass) {
      rerun.push(command);
      failures.push(...failuresByFile({ rows: [{ project: plan.repo, target, outcome }], blocks: new Map([[`${plan.repo}:${target}`, res.output.split("\n")]]) }));
    }
  }

  if (!rows.length) {
    deps.log(`overbridge check --changed: ${plan.repo} has none of ${plan.targets.join(", ")} under \`commands\` in overbridge.yml; nothing ran`);

    return { exitCode: 1, text: "" };
  }

  return buildSummary({ repo: plan.repo, rows, failures, rerun, totalMs: total });
}

/** Run everything the branch changed and print the summary. Returns the exit code: non-zero when anything failed or could not run. */
export async function checkChanged(plan: ChangedPlan, deps: ChangedDeps): Promise<number> {
  const result = plan.nx ? await nxChanged(plan, deps) : await commandsChanged(plan, deps);

  if (result.text) deps.log(result.text);

  return result.exitCode;
}
