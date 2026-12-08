import { timeoutMs } from "./timeouts";
import { existsSync, mkdirSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { loadRepos } from "./config";
import { barePath, metaDir } from "./paths";
import { ownerRepo } from "./repo-slug";
import { GhBulk } from "./gh-bulk";
import { ghRun } from "./pr-batch";
import { fetchLogs } from "./ci-logs";
import { serverLogsDeps } from "./ci-logs-run";
import { bundleFile, CONTEXT_QUERY, type ContextProbe, type GitRunner, isPrContext, type PrContext, parseContext, readBundle } from "./pr-context";
import { type ContextDeps, type ContextReply, PrContextStore } from "./pr-context-store";
import { writeJsonAtomic } from "./progress-facts";
import { call, startServer } from "./server-net";
import { isJsonObject, isJsonString, parseJson } from "./json";

/** The real reads behind `PrContextStore` (the server's and the no-server fallback's) and the client of `GET /pr-context`. */

/** Where the bundles are kept. */
export const contextDir = (meta: string): string => join(meta, "pr-context");

const fileOf = (meta: string, slug: string, pr: number): string => join(contextDir(meta), bundleFile(slug, pr));

/** A stored bundle of `slug#pr`; a file of another PR (two repos can share a name prefix) or another shape reads as none. */
export function readStored(meta: string, slug: string, pr: number): PrContext | undefined {
  try {
    const b = readBundle(readFileSync(fileOf(meta, slug, pr), "utf8"));

    return b?.slug === slug && b.pr === pr ? b : undefined;
  } catch {
    return undefined;
  }
}

/** The PR numbers of `slug` that have a stored bundle. */
export function listStored(meta: string, slug: string): number[] {
  const prefix = slug.replace("/", "-") + "-";

  try {
    return readdirSync(contextDir(meta)).flatMap((f) => {
      const n = f.startsWith(prefix) && f.endsWith(".json") ? Number(f.slice(prefix.length, -5)) : Number.NaN;

      return Number.isInteger(n) && n > 0 && readStored(meta, slug, n) ? [n] : [];
    });
  } catch {
    return [];
  }
}

/** Git inside the server's bare clone of `slug` (the registered repo whose origin it is), or undefined for none. */
export function bareGit(slug: string): GitRunner | undefined {
  const name = Object.entries(loadRepos()).find(([, r]) => ownerRepo(r.url) === slug)?.[0];
  const dir = name === undefined ? undefined : barePath(name);

  if (dir === undefined || !existsSync(dir)) return undefined;

  return (args) => {
    const r = Bun.spawnSync(["git", "--git-dir", dir, ...args], { stdout: "pipe", stderr: "pipe", env: { ...process.env, GIT_TERMINAL_PROMPT: "0" }, timeout: timeoutMs("git"), killSignal: "SIGKILL" });

    return { ok: r.exitCode === 0, stdout: r.stdout.toString() };
  };
}

export interface ContextGate {
  paused: () => string | undefined;
  onLimited: (text: string) => void;
}

/** What the item store knows of a PR, as the freshness rule reads it. */
export function probeOf(bulk: GhBulk, slug: string, pr: number): ContextProbe | undefined {
  const held = bulk.peek(slug, pr);
  const item = held?.item;

  if (!held || !item) return undefined;

  const probe: ContextProbe = { at: held.at, immutable: item.state === "MERGED" || item.state === "CLOSED" };

  if (item.headSha !== undefined) probe.headSha = item.headSha;

  if (item.updatedAt !== undefined) probe.updatedAt = item.updatedAt;

  if (item.checks !== undefined) probe.checks = item.checks;

  if (item.mergeStateStatus !== undefined) probe.mergeStateStatus = item.mergeStateStatus;

  return probe;
}

/** The store's reads on `bulk` (so rate-limit accounting and the item cache are shared), the gate, the files and the clones. */
export function contextDeps(bulk: GhBulk, gate: ContextGate, meta = metaDir(), now: () => number = Date.now): ContextDeps {
  const logs = serverLogsDeps(gate, meta);

  return {
    graphql: (slug, pr) => {
      const [owner = "", name = ""] = slug.split("/");

      return bulk.graphql(["-f", "query=" + CONTEXT_QUERY, "-f", "owner=" + owner, "-f", "name=" + name, "-F", "pr=" + pr], (out) => parseContext(out, slug, pr));
    },
    probe: (slug, pr) => probeOf(bulk, slug, pr),
    logs: (req) => fetchLogs(req, logs),
    git: bareGit,
    read: (slug, pr) => readStored(meta, slug, pr),
    write: (b) => {
      mkdirSync(contextDir(meta), { recursive: true });
      writeJsonAtomic(fileOf(meta, b.slug, b.pr), b);
    },
    list: (slug) => listStored(meta, slug),
    paused: gate.paused,
    now,
  };
}

/** Whether a parsed body is a `ContextReply`: the server wrote it, so the verdict and what each verdict carries are what is checked. */
export const isContextReply = (v: unknown): v is ContextReply => isJsonObject(v) && (v.ok === true ? isPrContext(v.bundle) : v.ok === false && isJsonString(v.reason));

/** The body of `GET /pr-context`, or undefined when it is not a reply. */
export function parseReply(body: string): ContextReply | undefined {
  try {
    const v = parseJson(body);

    return isContextReply(v) ? v : undefined;
  } catch {
    return undefined;
  }
}

/**
 * One read: the server's bundle and rate-limit gate when it answers, else this process with a throwaway item store (the files are
 * shared, so what it builds the server serves next).
 */
export async function contextFor(slug: string, pr: number, fresh: boolean, meta = metaDir()): Promise<ContextReply> {
  const query = "/pr-context?repo=" + encodeURIComponent(slug) + "&pr=" + pr + (fresh ? "&fresh=1" : "");
  const r = await call("GET", query, { timeoutMs: 120_000 });

  if (!r) startServer();
  else if (r.status === 200 || r.status === 502) {
    const reply = parseReply(r.body);

    if (reply) return reply;
  }

  const bulk = new GhBulk({ run: ghRun });
  const store = new PrContextStore(contextDeps(bulk, { paused: () => undefined, onLimited: () => undefined }, meta));

  return store.get(slug, pr, fresh);
}
