import { mkdirSync, readdirSync, readFileSync, renameSync, statSync, unlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isRateLimited } from "./rate-limit";
import { isNumber, isRecord, isString, type Json } from "./util";

/**
 * `overbridge ci logs`: the failing step output of a CI run, trimmed. Pure parts (the trimmer, the render) plus `fetchLogs`,
 * which runs over an injected `gh`, store and pause check, so the cache and rate-limit paths are tested with no network.
 *
 * Boundary with `overbridge gh` (bulk item reads): that owns issue and PR state; this owns run and job log retrieval only.
 * A job id is unique per attempt, so a failed job's log never changes and is cached by job id. A run id is reused by a rerun,
 * so a run's log is keyed by run id and attempt, and only once the run is complete.
 */

export const DEFAULT_TAIL = 40;

/** Lines kept per step in the cache, so a later --tail up to this still has them. */
const KEPT_LINES = 400;

/** Steps shown in one reply, and logs kept in the store. */
const MAX_SECTIONS = 6;
const KEPT_FILES = 300;

export interface Section {
  job: string;
  step: string;
  /** The last lines of the step, cleaned. */
  lines: string[];
  /** Lines the step had before the cut. */
  total: number;
}

const ANSI = /\x1b\[[0-9;?]*[ -/]*[@-~]/g;
const STAMP = /^\d{4}-\d\d-\d\dT[\d:.]+Z ?/;
const BOM = 0xfeff;

/** One log line without colour codes, the runner's timestamp or the ##[...] command markers; undefined for a line to drop. */
export function cleanLine(raw: string): string | undefined {
  const bare = raw.charCodeAt(0) === BOM ? raw.slice(1) : raw;
  const line = bare.replace(ANSI, "").replace(/\r/g, "").replace(STAMP, "");

  if (/^##\[(?:end)?group\]/.test(line) || /^##\[(?:add-matcher|remove-matcher)\]/.test(line)) return undefined;

  return line.replace(/^##\[error\]/, "error: ").replace(/^##\[warning\]/, "warning: ").trimEnd();
}

/** Squeeze blank runs and repeated identical lines ("(xN)"), then keep the last n. */
function tidy(lines: string[], n: number): Pick<Section, "lines" | "total"> {
  const out: string[] = [];
  let repeats = 1;

  for (const l of lines) {
    const prev = out[out.length - 1];

    if (l === "" && (prev === "" || prev === undefined)) continue;

    if (l !== "" && l === prev) {
      repeats++;
      continue;
    }

    if (repeats > 1) out[out.length - 1] = prev + " (x" + repeats + ")";
    repeats = 1;
    out.push(l);
  }

  if (repeats > 1) out[out.length - 1] = out[out.length - 1] + " (x" + repeats + ")";

  while (out[out.length - 1] === "") out.pop();

  return { lines: out.slice(-n), total: out.length };
}

/**
 * Parse `gh run view --log-failed` output (job TAB step TAB line) into one section per failing step, in order. A line with
 * no tabs joins the section before it.
 */
export function parseFailedLog(raw: string, keep = KEPT_LINES): Section[] {
  const order: string[] = [];
  const bySection = new Map<string, { job: string; step: string; lines: string[] }>();
  let last: string | undefined;

  for (const row of raw.split("\n")) {
    if (row === "") continue;
    const parts = row.split("\t");
    const tabbed = parts.length >= 3;
    const job = tabbed ? parts[0]! : "";
    const step = tabbed ? parts[1]! : "";
    const key = tabbed ? job + "\t" + step : (last ?? "\t");
    const text = cleanLine(tabbed ? parts.slice(2).join("\t") : row);

    if (text === undefined) continue;
    const found = bySection.get(key);

    if (found) found.lines.push(text);
    else {
      order.push(key);
      bySection.set(key, { job, step, lines: [text] });
    }

    last = key;
  }

  return order.flatMap((k) => {
    const s = bySection.get(k)!;
    const t = tidy(s.lines, keep);

    return t.lines.length === 0 ? [] : [{ job: s.job, step: s.step, lines: t.lines, total: t.total }];
  });
}

export interface RenderOptions {
  tail: number;
  /** The PR the failure belongs to, for the rerun hint. */
  pr?: number;
  run?: string;
  /** The check name for a job name, for the hint. */
  checkOf?: (job: string) => string;
}

/** The text ci logs prints for sections: step header, last lines, then the rerun hint. */
export function renderSections(sections: readonly Section[], o: RenderOptions): string {
  const blocks = sections.slice(0, MAX_SECTIONS).map((s) => {
    const shown = s.lines.slice(-o.tail);
    const cut = s.total > shown.length ? "last " + shown.length + " of " + s.total + " lines" : shown.length + " lines";
    const named: string[] = [];

    if (s.job) named.push("job '" + s.job + "'");

    if (s.step && s.step !== "UNKNOWN STEP") named.push("step '" + s.step + "'");
    const title = named.join(", ") || "log";

    return "== " + title + " (" + cut + ")\n" + shown.join("\n");
  });

  if (sections.length > MAX_SECTIONS) blocks.push("(" + (sections.length - MAX_SECTIONS) + " more failing steps not shown)");
  const jobs = [...new Set(sections.flatMap((s) => (s.job === "" ? [] : [s.job])))];

  const hint =
    o.pr !== undefined && jobs.length > 0
      ? jobs.map((j) => "overbridge ci rerun --pr " + o.pr + " --check " + JSON.stringify(o.checkOf?.(j) ?? j)).join("\n       ")
      : o.run !== undefined
        ? "gh run rerun " + o.run + " --failed"
        : undefined;

  return blocks.join("\n\n") + (hint ? "\n\nrerun (only if the log looks like infrastructure, not your change): " + hint : "");
}

export interface LogsRequest {
  /** owner/name. */
  slug: string;
  /** A failed job's id: complete, so its log is cached as read. */
  job?: string;
  /** A run's id: read once its status says it is complete. */
  run?: string;
}

export type LogsReply =
  | { ok: true; sections: Section[]; cached: boolean; /** The run is still going: nothing was stored. */ live: boolean; conclusion?: string }
  | { ok: false; reason: string; paused?: boolean };

export type ParsedLogsRequest = { request: LogsRequest } | { problem: string };

/** A request body as a LogsRequest, or why it is not one this server can run. */
export function parseLogsRequest(body: string): ParsedLogsRequest {
  let v: unknown;

  try {
    v = JSON.parse(body);
  } catch {
    return { problem: "body must be a JSON request" };
  }

  if (!isRecord(v)) return { problem: "body must be a JSON object" };
  const { slug, job, run } = v;

  if (!isString(slug) || !/^[\w.-]+\/[\w.-]+$/.test(slug)) return { problem: "slug must be owner/name" };

  if ((job === undefined) === (run === undefined)) return { problem: "give exactly one of job and run" };
  const id = job ?? run;

  if (!isString(id) || !/^\d+$/.test(id)) return { problem: "job and run are numeric ids" };

  return { request: job === undefined ? { slug, run: id } : { slug, job: id } };
}

export interface LogStore {
  read(key: string): Section[] | undefined;
  write(key: string, sections: Section[]): void;
}

export interface GhResult {
  ok: boolean;
  stdout: string;
  stderr: string;
}

export interface LogsDeps {
  gh: (args: string[]) => Promise<GhResult>;
  store: LogStore;
  /** Why gh is paused (the server's rate-limit gate); undefined when it is not. */
  paused: () => string | undefined;
  /** Told the text of a failure so a rate limit can pause the gate. */
  onLimited: (text: string) => void;
}

const failed = (r: GhResult): LogsReply => {
  const text = r.stderr || r.stdout || "gh failed with no output";
  const reason = text.trim().split("\n").slice(-3).join(" ");

  return isRateLimited(text) ? { ok: false, reason, paused: true } : { ok: false, reason };
};

function served(sections: Section[], cached: boolean, live: boolean, conclusion: string | undefined): LogsReply {
  const reply = { ok: true as const, sections, cached, live };

  return conclusion ? { ...reply, conclusion } : reply;
}

/** What to fetch and under which cache key, and the cached log when there is one. */
interface FetchPlan {
  key: string;
  complete: boolean;
  conclusion: string | undefined;
  hit: Section[] | undefined;
}

/** A failed gh call as a reply; a rate limit also pauses the gate. */
function limited(r: GhResult, deps: LogsDeps): LogsReply {
  if (isRateLimited(r.stderr + r.stdout)) deps.onLimited(r.stderr + r.stdout);

  return failed(r);
}

function planJob(job: string, slug: string, deps: LogsDeps): FetchPlan {
  const key = "job-" + job;

  return { key, complete: true, conclusion: undefined, hit: deps.store.read(slug + "/" + key) };
}

async function planRun(run: string, slug: string, deps: LogsDeps): Promise<FetchPlan | LogsReply> {
  const paused = deps.paused();

  // the attempt number is part of the key, and only GitHub knows it
  if (paused) return { ok: false, reason: paused, paused: true };
  const meta = await deps.gh(["run", "view", run, "-R", slug, "--json", "status,conclusion,attempt"]);

  if (!meta.ok) return limited(meta, deps);

  let parsed: { status?: string; conclusion?: string; attempt?: number };

  try {
    parsed = JSON.parse(meta.stdout);
  } catch {
    return { ok: false, reason: "gh run view printed something that is not JSON" };
  }

  const complete = parsed.status === "completed";
  const key = "run-" + run + "-" + (parsed.attempt ?? 1);

  return { key, complete, conclusion: parsed.conclusion || undefined, hit: complete ? deps.store.read(slug + "/" + key) : undefined };
}

/** A failed job's trimmed log (cached forever) or a run's (cached once complete); live and uncached while it runs. */
export async function fetchLogs(req: LogsRequest, deps: LogsDeps): Promise<LogsReply> {
  if (req.job === undefined && req.run === undefined) return { ok: false, reason: "name a job or a run" };
  const plan = req.job !== undefined ? planJob(req.job, req.slug, deps) : await planRun(req.run!, req.slug, deps);

  if ("ok" in plan) return plan;

  if (plan.hit) return served(plan.hit, true, false, plan.conclusion);

  const paused = deps.paused();

  if (paused) return { ok: false, reason: paused, paused: true };

  const out = await deps.gh(["run", "view", ...(req.job !== undefined ? ["--job", req.job] : [req.run!]), "-R", req.slug, "--log-failed"]);

  if (!out.ok) return limited(out, deps);

  const sections = parseFailedLog(out.stdout);

  // an empty parse can be a log GitHub has not finished writing: read it again next time
  if (plan.complete && sections.length > 0) deps.store.write(req.slug + "/" + plan.key, sections);

  return served(sections, false, !plan.complete, plan.conclusion);
}

/** A stored section, or nothing for one that does not have the shape (a hand-edited file reads as a shorter log). */
function sectionOf(s: Json): Section[] {
  if (!isRecord(s) || !isString(s.job) || !isString(s.step) || !isNumber(s.total) || !Array.isArray(s.lines) || !s.lines.every(isString)) return [];

  return [{ job: s.job, step: s.step, lines: s.lines, total: s.total }];
}

const SAFE = (s: string) => s.replace(/[^\w.-]/g, "_");

/** The cache as one small JSON file per log under dir; every failure is a miss, and the newest KEPT_FILES are kept. */
export function fileStore(dir: string): LogStore {
  const pathOf = (key: string) => join(dir, SAFE(key) + ".json");

  return {
    read(key) {
      try {
        const v: unknown = JSON.parse(readFileSync(pathOf(key), "utf8"));

        // SAFETY: only this store writes the file, as { v: 1, sections }
        return isRecord(v) && v.v === 1 && Array.isArray(v.sections) ? v.sections.flatMap(sectionOf) : undefined;
      } catch {
        return undefined;
      }
    },
    write(key, sections) {
      try {
        mkdirSync(dir, { recursive: true, mode: 0o700 });
        const tmp = pathOf(key) + "." + process.pid + ".tmp";
        writeFileSync(tmp, JSON.stringify({ v: 1, sections }) + "\n", { mode: 0o600 });
        renameSync(tmp, pathOf(key));
        const files = readdirSync(dir).filter((f) => f.endsWith(".json")).map((f) => ({ f, at: statSync(join(dir, f)).mtimeMs })).sort((a, b) => b.at - a.at);

        for (const old of files.slice(KEPT_FILES)) unlinkSync(join(dir, old.f));
      } catch {
        // a cache that cannot write only costs the next read a fetch
      }
    },
  };
}
