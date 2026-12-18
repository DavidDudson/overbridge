import { parseArgs } from "node:util";
import { currentWorkspace } from "./paths";
import { type Disposition, dispositionFrom, type FindingLink, findingFrom, findingsStats, REASONS, renderFindingsStats, type Resolved, resolve, type ResolvedStore, SOURCES, type StoredFinding, threadFindings } from "./findings";
import { type JsonValue, parseJson } from "./json";
import { findingsStore } from "./findings-store";
import { OverbridgeError } from "./util";

const USAGE = `usage: overbridge findings taxonomy
       overbridge findings ingest [<repo>] [--pr <n>] [--fresh]
       overbridge findings dispose --items '<{id,outcome,reason,note}|[...]>'
       overbridge findings add --items '<{source,reviewer,file,line,severity,summary,recommendation}|[...]>'
       overbridge findings link <id> <id>... [--key <name>]
       overbridge findings ls [--days <n>] [--source <s>] [--open] [--full] [--ws <name>] [--repo <name>] [--json]
       overbridge findings stats [--days <n>] [--ws <name>] [--repo <name>] [--json]`;

const DEFAULT_DAYS = 30;

const DAY_MS = 24 * 60 * 60 * 1000;

const workspace = (): string => currentWorkspace() ?? fail("findings runs in a workspace; --ws is for the read-only ls and stats");

function fail(msg: string): never {
  throw new OverbridgeError(msg);
}

/** `--items` text as a list of objects: one object or an array. */
export function jsonItems(text: string | undefined, example: string): JsonValue[] {
  if (text === undefined) return fail(`--items is required, e.g. --items '${example}'`);

  try {
    const v = parseJson(text);

    return Array.isArray(v) ? v : [v];
  } catch (e) {
    return fail(`--items is not valid JSON (${e instanceof Error ? e.message : String(e)}); got ${text.slice(0, 80)}; expected e.g. ${example}`);
  }
}

const taxonomy = () =>
  [
    "Actioned: fix as-suggested or different (fix).",
    "Not actioned needs one reason and a one-line note. Pick the most specific; ignored is the last resort.",
    "",
    ...REASONS.map((r) => `${r.id.padEnd(22)} ${r.noise ? "noise    " : "not noise"}  ${r.meaning}`),
  ].join("\n");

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

function dispose(json: string | undefined): string {
  const ws = workspace();
  const example = '{"id":"a1b2c3d4","outcome":"not-actioned","reason":"incorrect-claim","note":"the caller already validates the input"}';
  const store = findingsStore();
  const { findings } = resolve(store.read(ws));
  const known = new Set(findings.flatMap((f) => [f.id, ...(f.thread ? [f.thread] : [])]));
  const now = Date.now();
  const ok: Disposition[] = [];
  const problems: string[] = [];

  for (const raw of jsonItems(json, example)) {
    const d = dispositionFrom(raw, ws, now);

    if (!d.ok) problems.push(d.error);
    else if (!known.has(d.value.id)) problems.push(`${d.value.id}: no such finding in ${ws}; ids come from review aggregate's summary or findings ingest (findings ls lists them)`);
    else ok.push(d.value);
  }

  // all or nothing, so a retry after a fix never double-records
  if (problems.length) return fail(problems.join("\n"));
  store.append(ws, ok);

  return `recorded ${ok.length} disposition(s): ${ok.filter((d) => d.outcome === "actioned").length} actioned, ${ok.filter((d) => d.outcome === "not-actioned").length} not actioned`;
}

function add(json: string | undefined): string {
  const ws = workspace();
  const example = '{"source":"coderabbit","reviewer":"coderabbitai[bot]","file":"src/a.ts","line":12,"severity":"nit","summary":"one line","recommendation":"the full text"}';
  const now = Date.now();
  const ok: StoredFinding[] = [];
  const problems: string[] = [];

  for (const raw of jsonItems(json, example)) {
    const f = findingFrom(raw, ws, now);

    if (f.ok) ok.push(f.value);
    else problems.push(f.error);
  }

  if (problems.length) return fail(problems.join("\n"));
  findingsStore().append(ws, ok);

  return JSON.stringify({ recorded: ok.length, ids: ok.map((f) => f.id) });
}

function link(ids: string[], key: string | undefined): string {
  const ws = workspace();

  if (ids.length < 2) return fail("link needs at least two finding ids: overbridge findings link <id> <id> [--key name]");
  const { findings } = resolve(findingsStore().read(ws));
  const known = new Set(findings.flatMap((f) => [f.id, ...(f.thread ? [f.thread] : [])]));
  const missing = ids.filter((i) => !known.has(i));

  if (missing.length) return fail(`no such finding in ${ws}: ${missing.join(", ")}`);
  const rec: FindingLink = { kind: "finding-link", at: Date.now(), ws, ids, key: key ?? ids[0]! };
  findingsStore().append(ws, [rec]);

  return `linked ${ids.length} findings as one issue`;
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
    options: { items: { type: "string" }, json: { type: "boolean" }, pr: { type: "string" }, fresh: { type: "boolean" }, key: { type: "string" }, days: { type: "string" }, ws: { type: "string" }, repo: { type: "string" }, source: { type: "string" }, open: { type: "boolean" }, full: { type: "boolean" } },
    allowPositionals: true,
    strict: true,
  });

  // `--items` is the batch payload of dispose and add; `--json` switches ls and stats to JSON
  const days = values.days === undefined ? DEFAULT_DAYS : Number(values.days);

  if (sub === "taxonomy") {
    console.log(taxonomy());

    return 0;
  }

  if (sub === "ingest" && positionals.length <= 1) {
    console.log(await ingest(positionals[0], values.pr, values.fresh === true));

    return 0;
  }

  if (sub === "dispose" && positionals.length === 0) {
    console.log(dispose(values.items));

    return 0;
  }

  if (sub === "add" && positionals.length === 0) {
    console.log(add(values.items));

    return 0;
  }

  if (sub === "link") {
    console.log(link(positionals, values.key));

    return 0;
  }

  if (sub === "ls" || sub === "stats") return listOrStats(sub, values, days);

  return fail(USAGE);
}
