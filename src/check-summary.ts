/**
 * The one summary `overbridge check <repo> --changed` prints: a table of every target that ran, the failures grouped by
 * file, and the exact command that reruns only what failed. Pure; `check-changed.ts` feeds it. The Nx cache column is
 * optional: it is filled only when the run's output says (or a caller passes) hit or miss, and left blank otherwise.
 */

export const Outcome = {
  Pass: "pass",
  Fail: "fail",
  Killed: "killed",
  Timeout: "timeout",
  Queued: "queued",
} as const;

export type Outcome = (typeof Outcome)[keyof typeof Outcome];

export const Cache = { Hit: "hit", Miss: "miss" } as const;

export type Cache = (typeof Cache)[keyof typeof Cache];

/** One target's result. A row with no `cache` shows "-" in that column. */
export interface Row {
  project: string;
  target: string;
  outcome: Outcome;
  cache?: Cache | undefined;
  durationMs?: number | undefined;
  queueWaitMs?: number | undefined;
}

export interface Failure {
  file: string;
  /** The first lines reported against the file. */
  lines: string[];
}

export interface SummaryInput {
  repo: string;
  rows: readonly Row[];
  failures: readonly Failure[];
  /** Commands that rerun only what failed (each prefixed with `overbridge check <repo> --` by the builder). */
  rerun: readonly string[];
  /** Wall time of the whole run, when known. */
  totalMs?: number | undefined;
}

export interface Summary {
  text: string;
  /** 0 when every row passed; 124 when one timed out, else 137 when one was killed (the check queue's codes); else 1. */
  exitCode: number;
}

const QUEUED_EXIT = 75;

/** Lines of a file's failure the summary keeps. */
const FAILURE_LINES = 3;

/** Files whose failures are listed before "and n more". */
export const FAILURE_FILES = 15;

const formatMs = (ms: number | undefined): string => {
  if (ms === undefined) return "-";

  if (ms < 1000) return `${Math.round(ms)}ms`;

  const s = ms / 1000;

  return s < 60 ? `${s.toFixed(1)}s` : `${Math.floor(s / 60)}m${String(Math.round(s % 60)).padStart(2, "0")}s`;
};

const pad = (s: string, n: number) => s + " ".repeat(Math.max(0, n - s.length));

/** A left-aligned table, columns separated by two spaces. */
function table(head: string[], body: string[][]): string[] {
  const widths = head.map((h, i) => Math.max(h.length, ...body.map((r) => (r[i] ?? "").length)));

  return [head, ...body].map((r) => r.map((c, i) => pad(c, widths[i] ?? 0)).join("  ").trimEnd());
}

const failed = (r: Row) => r.outcome !== Outcome.Pass && r.outcome !== Outcome.Queued;

const queued = (r: Row) => r.outcome === Outcome.Queued;

/** The summary text and exit code. Every row is listed, failed ones first, so the output reads the same however the run ended. */
export function buildSummary(input: SummaryInput): Summary {
  const rows = [...input.rows].sort((a, b) => Number(failed(b)) - Number(failed(a)) || a.project.localeCompare(b.project) || a.target.localeCompare(b.target));
  const bad = rows.filter(failed);
  const waiting = rows.filter(queued);
  const hits = rows.filter((r) => r.cache === Cache.Hit).length;
  const out: string[] = [];

  out.push(...table(["target", "result", "cache", "time", "queued"], rows.map((r) => [`${r.project}:${r.target}`, r.outcome, r.cache ?? "-", formatMs(r.durationMs), formatMs(r.queueWaitMs)])));
  out.push("");

  const cache = rows.some((r) => r.cache !== undefined) ? `, ${hits} from cache` : "";
  const total = input.totalMs === undefined ? "" : ` in ${formatMs(input.totalMs)}`;

  const later = waiting.length ? `, ${waiting.length} queued: their results are typed into this session when they end, so end your turn now` : "";
  out.push(`${rows.length - bad.length - waiting.length}/${rows.length} passed${cache}${total}${bad.length ? `, ${bad.length} did not` : ""}${later}`);

  if (input.failures.length) {
    out.push("", "failures by file:");

    for (const f of input.failures.slice(0, FAILURE_FILES)) {
      out.push(`  ${f.file}`, ...f.lines.slice(0, FAILURE_LINES).map((l) => `    ${l.trim()}`));
    }

    if (input.failures.length > FAILURE_FILES) out.push(`  ... and ${input.failures.length - FAILURE_FILES} more files`);
  }

  if (bad.length && input.rerun.length) {
    out.push("", "rerun only what failed:", ...input.rerun.map((c) => `  overbridge check ${input.repo} -- ${c}`));
  }

  const exitCode = bad.length === 0 ? (waiting.length ? QUEUED_EXIT : 0) : bad.some((r) => r.outcome === Outcome.Timeout) ? 124 : bad.some((r) => r.outcome === Outcome.Killed) ? 137 : 1;

  return { text: out.join("\n"), exitCode };
}

/** The outcome of a run's exit code: 124 is the check queue's time limit, 137 its stall kill. */
export const outcomeOfExit = (code: number): Outcome => (code === 0 ? Outcome.Pass : code === 124 ? Outcome.Timeout : code === 137 ? Outcome.Killed : Outcome.Fail);

/** What `parseNxRun` reads from the output of `nx run-many --output-style=static`. */
export interface NxRun {
  rows: Row[];
  /** Each task's output lines, by `project:target`. */
  blocks: Map<string, string[]>;
}

const HEADER = /^> nx run ([^\s:]+):([^\s:]+)(?::\S+)?(?:\s+\[(.*)\])?\s*$/;
const FAILED_TASK = /^\s*-\s+([^\s:]+):([^\s:]+)\s*$/;

const cacheOf = (note: string | undefined): Cache => (note !== undefined && /cache/i.test(note) ? Cache.Hit : Cache.Miss);

function markFailed(rows: Map<string, Row>, failedTasks: ReadonlySet<string>): void {
  for (const key of failedTasks) {
    const row = rows.get(key);

    if (row) row.outcome = Outcome.Fail;
    else {
      const [project = "", target = ""] = key.split(":");
      rows.set(key, { project, target, outcome: Outcome.Fail });
    }
  }
}

// Nx emits no colour with static output, but a repo can force it on: strip it
/**
 * The tasks of an Nx static-output run: each `> nx run project:target [cache note]` header, the lines under it, and the
 * "Failed tasks" list at the end. A task has `cache: hit` when its header says it came from the cache, `miss` when it
 * ran. `durationMs` is not in this output, so it stays unset.
 */
export function parseNxRun(output: string): NxRun {
  const lines = Bun.stripANSI(output).split("\n");
  const blocks = new Map<string, string[]>();
  const rows = new Map<string, Row>();
  const failedTasks = new Set<string>();
  let current: string | undefined;
  let inFailed = false;

  for (const line of lines) {
    const header = HEADER.exec(line);

    if (header) {
      const [, project = "", target = "", note] = header;
      current = `${project}:${target}`;
      inFailed = false;
      blocks.set(current, []);
      rows.set(current, { project, target, outcome: Outcome.Pass, cache: cacheOf(note) });
      continue;
    }

    if (/^\s*Failed tasks:?\s*$/.test(line)) {
      inFailed = true;
      current = undefined;
      continue;
    }

    if (inFailed) {
      const m = FAILED_TASK.exec(line);

      if (m) failedTasks.add(`${m[1]}:${m[2]}`);
      continue;
    }

    if (current) blocks.get(current)?.push(line);
  }

  markFailed(rows, failedTasks);

  return { rows: [...rows.values()], blocks };
}

const FILE_REF = /([\w@./-]+\.(?:tsx?|jsx?|mjs|cjs|html|scss|css|json|rs|go|py|vue|svelte)):(\d+)/;
const FILE_HEAD = /^\s*(?:FAIL\s+)?(?:\/|\.\/)?([\w@./-]+\.(?:tsx?|jsx?|mjs|cjs|html|scss|css|json|rs|go|py|vue|svelte))\s*$/;

/** Sort one task's lines into `groups`; the last file the lines named, if any. */
function groupLines(key: string, lines: readonly string[], groups: Map<string, string[]>, add: (file: string, line: string) => void): string | undefined {
  let file: string | undefined;

  for (const line of lines) {
    const ref = FILE_REF.exec(line);
    const head = FILE_HEAD.exec(line);

    if (ref) {
      file = ref[1];
      add(file ?? key, line);
    } else if (head) {
      file = head[1];
      groups.set(file ?? key, groups.get(file ?? key) ?? []);
    } else if (file && line.trim()) {
      add(file, line);
    }
  }

  return file;
}

/**
 * Failed tasks' output grouped by file: a `path:line` reference starts or extends that file's group, a bare path line
 * (eslint's style) starts one that the lines below belong to. Output with no file reference lands under the task name.
 */
export function failuresByFile(run: NxRun): Failure[] {
  const groups = new Map<string, string[]>();

  const add = (file: string, line: string) => {
    const list = groups.get(file) ?? [];

    if (list.length < FAILURE_LINES && line.trim()) list.push(line);
    groups.set(file, list);
  };

  for (const row of run.rows) {
    if (row.outcome === Outcome.Pass) continue;

    const key = `${row.project}:${row.target}`;
    const lines = run.blocks.get(key) ?? [];
    const file = groupLines(key, lines, groups, add);

    if (!file) {
      for (const line of lines.filter((l) => l.trim()).slice(-FAILURE_LINES)) add(key, line);
    }
  }

  return [...groups.entries()].map(([file, lines]) => ({ file, lines }));
}

/** `nx run-many` argument lists that rerun only the failed targets: one command per target, over its failed projects. */
export function nxRerun(rows: readonly Row[]): string[] {
  const byTarget = new Map<string, string[]>();

  for (const r of rows) {
    if (r.outcome !== Outcome.Pass) byTarget.set(r.target, [...(byTarget.get(r.target) ?? []), r.project]);
  }

  return [...byTarget.entries()].map(([target, projects]) => `nx run-many -t ${target} -p ${[...new Set(projects)].sort().join(",")} --output-style=static`);
}
