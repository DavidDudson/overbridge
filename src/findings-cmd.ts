import { parseArgs } from "node:util";
import { currentWorkspace } from "./paths";
import { findingsStats, renderFindingsStats, type Resolved, resolve, type ResolvedStore, SOURCES, threadFindings } from "./findings";
import { findingsStore } from "./findings-store";
import { OverbridgeError } from "./util";

const USAGE = `usage: overbridge findings ingest [<repo>] [--pr <n>] [--fresh]
       overbridge findings ls [--days <n>] [--source <s>] [--open] [--full] [--ws <name>] [--repo <name>] [--json]
       overbridge findings stats [--days <n>] [--ws <name>] [--repo <name>] [--json]`;

const DEFAULT_DAYS = 30;

const DAY_MS = 24 * 60 * 60 * 1000;

const workspace = (): string => currentWorkspace() ?? fail("findings runs in a workspace; --ws is for the read-only ls and stats");

function fail(msg: string): never {
  throw new OverbridgeError(msg);
}

/** Record each bot-opened review thread of the PR as a finding; resolve-feedback runs it before it replies or resolves. */
async function ingest(repo: string | undefined, pr: string | undefined, fresh: boolean): Promise<string> {
  const ws = workspace();
  const { prChecksTarget } = await import("./commands");
  const target = prChecksTarget(repo, pr);
  const { contextFor } = await import("./pr-context-run");
  const reply = await contextFor(target.slug, target.pr, fresh);

  if (!reply.ok) return fail(`no PR context for ${target.slug}#${target.pr}: ${reply.reason}`);
  const name = target.slug.split("/")[1] ?? target.slug;
  const found = threadFindings(reply.bundle.threads, { ws, repo: name, pr: target.pr }, Date.now());
  findingsStore().append(ws, found);

  return JSON.stringify({ recorded: found.length, pr: target.pr, findings: found.map((f) => ({ id: f.id, thread: f.thread, source: f.source, file: f.file, line: f.line, severity: f.severity, summary: f.summary })) });
}

interface ReadOptions {
  days: number;
  ws?: string;
  repo?: string;
  source?: string;
}

/** The resolved findings and links in the window, filtered. */
export function readFindings(o: ReadOptions, now = Date.now()): ResolvedStore {
  const store = findingsStore();
  const { findings, links } = resolve(o.ws ? store.read(o.ws) : store.all(), now - o.days * DAY_MS);

  return { findings: findings.filter((f) => (o.repo === undefined || f.repo === o.repo) && (o.source === undefined || f.source === o.source)), links };
}

const renderFinding = (f: Resolved, full: boolean) => {
  const d = f.disposition;
  const state = d ? (d.outcome === "actioned" ? "actioned" : `not-actioned:${d.reason ?? "?"}`) : "open";
  const head = `${f.id}  ${f.source}/${f.reviewer}  ${f.file}${f.line ? ":" + f.line : ""}  ${f.severity}  [${state}]  ${f.summary}`;

  return full ? [head, ...(d ? [`    decision (${d.by}): ${d.note}`] : []), ...f.recommendation.split("\n").map((l) => "    " + l)].join("\n") : head;
};

/** The flags `ls` and `stats` read. */
interface ListFlags {
  days?: string | undefined;
  ws?: string | undefined;
  repo?: string | undefined;
  source?: string | undefined;
  json?: boolean | undefined;
  open?: boolean | undefined;
  full?: boolean | undefined;
}

/** `findings ls` and `findings stats`: the filtered findings in the window, as text or JSON. */
function listOrStats(sub: "ls" | "stats", values: ListFlags, days: number): number {
  if (!Number.isInteger(days) || days <= 0) return fail(`--days ${values.days}: expected a whole number of days above 0`);

  if (values.source !== undefined && !SOURCES.some((s) => s === values.source)) return fail(`--source ${values.source}: expected ${SOURCES.join(", ")}`);
  const o: ReadOptions = { days };

  if (values.ws) o.ws = values.ws;

  if (values.repo) o.repo = values.repo;

  if (values.source) o.source = values.source;
  const { findings, links } = readFindings(o);

  if (sub === "stats") {
    const stats = findingsStats(findings, links);
    console.log(values.json ? JSON.stringify(stats) : renderFindingsStats(stats, days));

    return 0;
  }

  const shown = findings.filter((f) => !values.open || !f.disposition || f.disposition.reason === "needs-human").toSorted((a, b) => b.at - a.at);
  console.log(values.json ? JSON.stringify(shown) : shown.length ? shown.map((f) => renderFinding(f, values.full === true)).join("\n") : "no findings");

  return 0;
}

/** `overbridge findings`. Resolves the exit code. */
export async function findingsCommand(args: string[]): Promise<number> {
  const [sub, ...rest] = args;

  const { values, positionals } = parseArgs({
    args: rest,
    options: { json: { type: "boolean" }, pr: { type: "string" }, fresh: { type: "boolean" }, days: { type: "string" }, ws: { type: "string" }, repo: { type: "string" }, source: { type: "string" }, open: { type: "boolean" }, full: { type: "boolean" } },
    allowPositionals: true,
    strict: true,
  });

  const days = values.days === undefined ? DEFAULT_DAYS : Number(values.days);

  if (sub === "ingest" && positionals.length <= 1) {
    console.log(await ingest(positionals[0], values.pr, values.fresh === true));

    return 0;
  }

  if (sub === "ls" || sub === "stats") return listOrStats(sub, values, days);

  return fail(USAGE);
}
