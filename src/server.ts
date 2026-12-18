import { chmodSync, existsSync, mkdirSync, rmSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { NAME_RE, metaDir, selfCommand } from "./paths";
import { pidAlive } from "./proc";
import { Cache, type CacheStats, errorText, type Served } from "./server-cache";
import { helloFrame } from "./gui-model";
import { startGuiWatch } from "./gui-watch-run";
import { obView, realViewReaders } from "./gui-views-run";
import { isRustView, type ViewReaders, type ViewReply, viewOf } from "./gui-views";
import type { SpawnSpec } from "./spawn-spec";
import { realAgentSpawn } from "./spawn-spec-run";
import { CONNECTED_FRAME, createEvents, HEARTBEAT_FRAME, HEARTBEAT_MS } from "./server-events";
import { BUILD_HEADER, call, holdTracker, inodeOf, obdBinary, pidFile, readServerPid, releaseServerFiles, ServerHold, serverHold, serveStem, spawnObd, stoppingFile, socketPath, takePidFile, UPSTREAM_STEM, VERSION_HEADER } from "./server-net";
import { defaultSweepDeps, staleCandidates, sweepMerged } from "./merge-sweep";
import { ghResetLookup, RateBudget, RateGate } from "./rate-limit";
import { startWatchdog } from "./server-watchdog";
import { createSweeper } from "./server-sweep";
import { createExporter, EXPORT_TICK_MS, type ExportResult } from "./server-export";
import { rootPerf } from "./perf-deps";
import { defaultExportPath, type ExportMode, exportArgs, exportStatusFile, newestMtime, readExportStatus, writeExportStatus } from "./export-status";
import { historyDir } from "./history";
import { linksDir } from "./stats-links";
import { readState, withState } from "./state";
import { WATCH_TICK_MS } from "./watch-trigger";
import { claimSweep } from "./sweep-trigger";
import { PRIORITY_PASS_MS } from "./cpu-priority-run";
import { REAP_PASS_MS } from "./reap";
import { RECLAIM_PASS_MS } from "./reclaim-run";
import { duePasses, type PassEvery, type PassName } from "./pass-schedule";
import { readOwnedPasses, withoutOwned } from "./pass-owner";
import { startPassTick } from "./pass-tick";
import { recordRun, skippedPass, timedPass } from "./job-record";
import { resumeAll } from "./pressure-state";
import { USAGE_PASS_MS } from "./usage-file";
import { type PrefetchedPrs, type PrView, readTopCache, type TopCache } from "./top";
import { PrBatcher } from "./pr-batch";
import { recordGreens } from "./pr-green";
import { createWorklistRefresher } from "./server-worklist";
import { finishWorklist } from "./worklist-data";
import type { PrListCache, PrListKind } from "./prlist-data";
import { cachedClaimedPrs, prefetchFor, slugsOfWorkspace } from "./server-prs";
import { GhBulk, type GhBulkPolicy } from "./gh-bulk";
import { type GhReply, type GhRequest, requestProblem, runGhRequest } from "./gh-bulk-api";
import { defaultGhBulkConfig, loadRootLayers } from "./project-config";
import { ghRun } from "./pr-batch";
import { fetchLogs, type LogsReply, type LogsRequest, parseLogsRequest } from "./ci-logs";
import { serverLogsDeps } from "./ci-logs-run";
import { type ContextReply, PrContextStore } from "./pr-context-store";
import { contextDeps } from "./pr-context-run";
import { deadline } from "./bounded";
import { type ErrorContext, markReported, reportError } from "./engine-error";
import type { Thrown } from "./log";
import { startLogging } from "./log-run";
import { log as consoleLog } from "./util";
import { overbridgeBuildTime, overbridgeVersion, parseBuildTime, shouldReplace } from "./version";

const PASS_EVERY_MS: PassEvery = { usage: USAGE_PASS_MS, reclaim: RECLAIM_PASS_MS, reap: REAP_PASS_MS, priority: PRIORITY_PASS_MS };

/** The beat of the shortest pass; the others are multiples of it. */
const PASS_TICK_MS = USAGE_PASS_MS;

/**
 * `overbridge serve`: one process per workspaces root that owns the network refreshes and serves one cache over HTTP on
 * a unix socket. Panes still read the cache files; the server is a faster, coordinated writer of them. It keeps no
 * durable state, so a crash, kill or upgrade loses nothing that one refresh does not rebuild.
 */

/** How old the claimed-PR list the batcher adds to each query may be: state and stack catalogs are read once per this. */
const CLAIMED_TTL_MS = 5_000;

const TOP_TTL_MS = 60_000;
const TOP_STALE_MS = 10 * 60_000;

/** The perf views are cheap to build, so they are rebuilt often; a stale set is served while one builds. */
const PERF_TTL_MS = 5_000;
const PERF_STALE_MS = 60_000;

/** Long enough to share one read between callers that ask together, short of the panes' 60 s refresh. */
export const PRLIST_TTL_MS = 30_000;
const PRLIST_STALE_MS = 30 * 60_000;

/** How often the server checks whether the sweep is due. */
const SWEEP_TICK_MS = 5_000;
const IDLE_EXIT_MS = 10 * 60_000;

/** Refreshes running at once: each runs `gh` calls of its own. */
const MAX_REFRESHES = 4;

/** One PR from the shared batch: null when GitHub has no such PR, undefined when the batch cut it short; `error` when it is stale. */
export interface BatchedPrView {
  view: PrView | null | undefined;
  error?: string;
}

/** What a write touched: a repo, or every repo of a workspace, and the items it named. */
interface GhInvalidation {
  repo?: string;
  ws?: string;
  numbers?: number[];
}

export interface HandlerDeps {
  refreshTop: (ws: string, o?: { force?: boolean }) => Promise<TopCache>;
  /** Build every perf view and write `perf.json`; resolves with when it was built (a cached value cannot be undefined). */
  refreshPerf: () => Promise<number>;
  /** Refresh the work list (`worklist.json`); resolves with when. Absent: the route answers 404 and the pane runs a child. */
  refreshWorklist?: (force: boolean) => Promise<number>;
  worklistStats?: () => object;
  /** Refresh a PR list (`prlist-<kind>.json`); resolves with when it was read. Absent: the route answers 404 and the pane runs a child. */
  refreshPrList?: (kind: PrListKind, force: boolean) => Promise<number>;
  /** One PR's view from the shared batch, for `overbridge pr checks`; null when GitHub has no such PR. Absent: `GET /pr-checks` answers 404. */
  prView?: (repo: string, pr: number, head?: string) => Promise<BatchedPrView>;
  workspaceExists: (ws: string) => boolean;
  /** When `ws`'s top cache file was last written (ms since epoch), 0 when it has none. */
  cacheFileAt: (ws: string) => number;
  version: string;
  /** What the PR batcher has done, for `/status`. */
  prBatch?: () => object;
  prBusy?: () => boolean;
  /** `overbridge gh`: one bulk read against the shared item cache. Absent: `POST /gh/read` answers 404. */
  ghRead?: (req: GhRequest) => Promise<GhReply>;
  /** A write the server knows of (a push, a PR edit): drop what it may have changed. Resolves how many entries it touched. */
  ghInvalidate?: (o: GhInvalidation) => number;
  /** Bring the sidebars' next watch tick forward. obd calls it after a webhook it received (`POST /watch/wake`). Absent: that route answers 404. */
  watchWake?: () => void;
  ghStats?: () => object;
  /** `overbridge pr context`: one PR's context bundle, kept in `<meta>/pr-context`; `fresh` reads it again. Absent: `GET /pr-context` answers 404. */
  prContext?: (repo: string, pr: number, fresh: boolean) => Promise<ContextReply>;
  prContextStats?: () => object;
  /** `overbridge ci logs`: one failed job's or run's trimmed log, cached and behind the rate-limit gate. Absent: `POST /ci/logs` answers 404. */
  ciLogs?: (req: LogsRequest) => Promise<LogsReply>;
  worklistBusy?: () => boolean;
  /** The rate-limit gate's state for `/status`. */
  rateStats?: () => object;
  /** The sweep timer's counters; present when the server runs the merged-PR sweep. `GET /sweep` answers 404 without it. */
  sweepStats?: () => object;
  sweepBusy?: () => boolean;
  /** The live stats export's counters; present when the server keeps the export current. */
  exportStats?: () => object;
  /** This build's time (seconds since epoch), when it has one; a server without it is replaced only by a later release. */
  buildTime?: number;
  /** Whether an upgrade removed the file this server loads its refresh worker from. */
  workerFileGone?: () => boolean;
  /** The readers behind `GET /view/<path>` for the views built here (`stats`, `review`). Absent: the route answers 404. */
  views?: ViewReaders;
  /** `ob view <path>`, for the views Rust builds; obd answers those itself, so this is the server with no obd. Absent: the route answers 404. */
  obView?: (path: string) => Promise<ViewReply>;
  /** What a GUI-hosted terminal runs for a workspace's agent (`GET /ws/<ws>/spawn/agent`). Absent: the route answers 404. */
  agentSpawn?: (ws: string) => Promise<SpawnSpec>;
  /** Called when a client of a newer build calls, or the server's code is gone: finish what is running, then exit. */
  onVersionMismatch: () => void;
  /** Sees every key the events hub publishes. Behind obd, which holds the open streams, it forwards the key there. */
  onPublish?: ((key: string) => void) | undefined;
  /** Where a failed refresh is reported; the server's own stdio is ignored. */
  log?: (msg: string) => void;
  now?: () => number;
}

/** The body of `GET /status`: the server's counters and what each optional part reports. */
interface StatusBody extends CacheStats {
  version: string;
  pid: number;
  uptimeMs: number;
  draining: boolean;
  subscribers: number;
  perf: CacheStats;
  prBatch?: object;
  ghBulk?: object;
  prContext?: object;
  worklist?: object;
  sweep?: object;
  export?: object;
  rateLimit?: object;
}

/** The reply to a forced or queued refresh: when the served value was built, and the error that left it stale. */
interface ServedBody {
  ws?: string;
  served: Served;
  error?: string;
}

const servedBody = (served: Served, error: string | undefined, ws?: string): ServedBody => {
  const body: ServedBody = ws === undefined ? { served } : { ws, served };

  if (error) body.error = error;

  return body;
};

const json = <Body extends object>(status: number, body: Body) => Response.json(body, { status });

/** A 502 for a route whose work threw: reported as an engine error, then the client gets the text. */
const failed = (route: string, e: Thrown) => {
  reportError("server.http", e, { what: route });

  return json(502, { error: errorText(e) });
};

/** What every route reads and changes: the shared caches, the event hub and the server's moving state. */
interface RouteCtx {
  deps: HandlerDeps;
  now: () => number;
  report: (msg: string) => void;
  cache: Cache<TopCache>;
  perf: Cache<number>;
  lists: Cache<number>;
  events: ReturnType<typeof createEvents>;
  /** Ends each open event stream; a stream the client drops removes itself. */
  streams: Set<() => void>;
  startedAt: number;
  state: { lastWorklistAt: number; lastRequestAt: number; draining: boolean };
}

/** A route's reply, or undefined when the request is not for it. */
type RouteReply = Response | Promise<Response | undefined> | undefined;

type Route = (r: RouteCtx, req: Request, url: URL) => RouteReply;

const REPO_RE = /^[\w.-]+\/[\w.-]+$/;

const isForced = (url: URL) => url.searchParams.get("force") === "1";

/** One workspace's top refresh through the shared cache: single flight, TTL, backoff, the in-flight cap. */
function refreshWs(r: RouteCtx, ws: string, force: boolean) {
  const { deps, events } = r;

  return r.cache.get(`top:${ws}`, async () => {
    const built = await deps.refreshTop(ws, { force });
    // the cache file is written by now, so a pane that reads it on this event sees the new value
    events.publish(`top:${ws}`);

    return built;
  }, {
    ttlMs: TOP_TTL_MS,
    staleMs: TOP_STALE_MS,
    force,
    // a cache file older than the TTL (rewritten, deleted or never written) is refreshed even when the entry is young
    expired: r.now() - deps.cacheFileAt(ws) >= TOP_TTL_MS,
  });
}

/** `GET /events`: a stream that stays open, with a heartbeat so both ends can tell the other is gone. */
function eventStream(r: RouteCtx): Response {
  const enc = new TextEncoder();
  let cleanup = () => {};

  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      const send = (frame: string) => controller.enqueue(enc.encode(frame));
      const unsubscribe = r.events.subscribe(send);

      // each stream pings only itself; a failed write means the client is gone
      const beat = setInterval(() => {
        try {
          send(HEARTBEAT_FRAME);
        } catch {
          end();
        }
      }, HEARTBEAT_MS);

      const close = () => {
        end();

        try {
          controller.close();
        } catch {
          // already closed by the client
        }
      };

      function end() {
        clearInterval(beat);
        unsubscribe();
        r.streams.delete(close);
        // idle exit counts from the last stream closing, not from when it opened hours ago
        r.state.lastRequestAt = r.now();
      }

      cleanup = end;
      r.streams.add(close);
      send(helloFrame());
      send(CONNECTED_FRAME);
    },
    cancel() {
      cleanup();
    },
  });

  return new Response(body, { headers: { "content-type": "text/event-stream", "cache-control": "no-cache", connection: "keep-alive" } });
}

/** A refresh's reply: queued at once under `async=1`, else what it served and any error that left it stale. */
async function servedReply(got: Promise<{ served: Served; error?: string | undefined }>, url: URL, queued: string, ws?: string): Promise<Response> {
  if (url.searchParams.get("async") === "1") {
    got.catch(() => undefined);

    return json(202, { queued });
  }

  try {
    const { served, error } = await got;

    return json(200, servedBody(served, error, ws));
  } catch (e) {
    return failed(url.pathname, e);
  }
}

/** The reply of a route whose work may throw: the work's JSON, or a 502. */
async function jsonOf(url: URL, work: () => Promise<object>): Promise<Response> {
  try {
    return json(200, await work());
  } catch (e) {
    return failed(url.pathname, e);
  }
}

/** Refuses a request while an upgrade has removed the server's code, or when its client is of another build. */
function versionGuard(r: RouteCtx, req: Request, url: URL): Response | undefined {
  const { deps, state } = r;
  const theirs = req.headers.get(VERSION_HEADER);

  // `/status` reads no worker, so it keeps answering and `overbridge server status` still works until the server exits
  if (url.pathname !== "/status" && deps.workerFileGone?.()) {
    // an upgrade deleted this server's files, so every worker it starts fails: go, and the caller's next call starts the installed version
    if (!state.draining) {
      r.report(WORKER_GONE_MESSAGE);
      state.draining = true;
      deps.onVersionMismatch();
    }

    return json(503, { error: "server code was removed by an upgrade; restarting" });
  }

  if (!theirs || theirs === deps.version) return undefined;

  // only a client of a newer build may replace this server, so builds running side by side (an older pane that
  // outlived an upgrade, a dev checkout) cannot keep killing each other's server
  if (shouldReplace({ version: theirs, buildTime: parseBuildTime(req.headers.get(BUILD_HEADER) ?? undefined) }, { version: deps.version, buildTime: deps.buildTime })) {
    state.draining = true;
    deps.onVersionMismatch();
  }

  return json(409, { error: "version mismatch", server: deps.version, client: theirs });
}

/** The parts of `GET /status` that exist only when the server was given them. */
function optionalStats(deps: HandlerDeps): Partial<StatusBody> {
  const out: Partial<StatusBody> = {};

  if (deps.prBatch) out.prBatch = deps.prBatch();

  if (deps.ghStats) out.ghBulk = deps.ghStats();

  if (deps.prContextStats) out.prContext = deps.prContextStats();

  if (deps.worklistStats) out.worklist = deps.worklistStats();

  if (deps.sweepStats) out.sweep = deps.sweepStats();

  if (deps.exportStats) out.export = deps.exportStats();

  if (deps.rateStats) out.rateLimit = deps.rateStats();

  return out;
}

const statusRoute: Route = (r, req, url) => {
  if (req.method !== "GET" || url.pathname !== "/status") return undefined;

  const { state } = r;
  const status: StatusBody = { version: r.deps.version, pid: process.pid, uptimeMs: r.now() - r.startedAt, draining: state.draining, subscribers: r.events.count, ...r.cache.stats(), perf: r.perf.stats(), ...optionalStats(r.deps) };

  return json(200, status);
};

const eventsRoute: Route = (r, req, url) => (req.method === "GET" && url.pathname === "/events" ? eventStream(r) : undefined);

const viewRoute: Route = (r, req, url) => {
  const { views, obView: viaOb } = r.deps;

  if (req.method !== "GET" || !url.pathname.startsWith("/view/")) return undefined;

  const path = url.pathname.slice("/view/".length);

  if (isRustView(path)) return viaOb && viewViaOb(url.pathname, path, viaOb);

  if (!views) return undefined;

  try {
    const reply = viewOf(path, views);

    return json(reply.status, reply.body);
  } catch (e) {
    return failed(url.pathname, e);
  }
};

async function viewViaOb(route: string, path: string, viaOb: (path: string) => Promise<ViewReply>): Promise<Response> {
  try {
    const reply = await viaOb(path);

    return json(reply.status, reply.body);
  } catch (e) {
    return failed(route, e);
  }
}

/**
 * `GET /ws/<ws>/spawn/agent`. Building the spec prepares the launch exactly as the tmux pane does (the generated settings, the
 * trusted folder, the dev-shell marker). That is idempotent, so a repeated request rewrites the same files.
 */
const spawnRoute: Route = (r, req, url) => {
  const named = /^\/ws\/([^/]+)\/spawn\/agent$/.exec(url.pathname);
  const { agentSpawn } = r.deps;

  if (req.method !== "GET" || !named || !agentSpawn) return undefined;

  let ws: string;

  try {
    ws = decodeURIComponent(named[1]!);
  } catch {
    return json(400, { error: "bad workspace name" });
  }

  if (!NAME_RE.test(ws) || !r.deps.workspaceExists(ws)) return json(404, { error: `no workspace ${ws}` });

  return agentSpawn(ws).then((spec) => json(200, spec), (e) => failed(url.pathname, e));
};

// a sidebar asks this to learn the server runs the sweep, so it skips its own
const sweepRoute: Route = (r, req, url) => (req.method === "GET" && url.pathname === "/sweep" && r.deps.sweepStats ? json(200, { owner: true, ...r.deps.sweepStats() }) : undefined);

const perfRoute: Route = (r, req, url) => {
  if (req.method !== "POST" || url.pathname !== "/refresh/perf") return undefined;

  const got = r.perf.get("perf", async () => {
    const at = await r.deps.refreshPerf();
    r.events.publish("perf");
    r.events.publish("stats");

    return at;
  }, { ttlMs: PERF_TTL_MS, staleMs: PERF_STALE_MS, force: isForced(url), swr: true });

  return servedReply(got, url, "perf");
};

// obd's webhook receiver says a delivery moved a listed PR: the cached list is old, and the watch should look now
const watchExpireRoute: Route = (r, req, url) => {
  if (req.method !== "POST" || url.pathname !== "/watch/expire") return undefined;
  r.lists.expire("prlist:prs");

  return json(200, { ok: true });
};

const watchWakeRoute: Route = (r, req, url) => {
  if (req.method !== "POST" || url.pathname !== "/watch/wake" || !r.deps.watchWake) return undefined;
  r.deps.watchWake();

  return json(200, { ok: true });
};

const worklistRoute: Route = (r, req, url) => {
  const { refreshWorklist } = r.deps;

  if (req.method !== "POST" || url.pathname !== "/refresh/worklist" || !refreshWorklist) return undefined;

  return jsonOf(url, async () => {
    const at = await refreshWorklist(isForced(url));

    // the worklist refresher serves its own cache, so only a new build is a change
    if (at !== r.state.lastWorklistAt) {
      r.state.lastWorklistAt = at;
      r.events.publish("worklist");
    }

    return { served: at };
  });
};

const prChecksRoute: Route = (r, req, url) => {
  const { prView } = r.deps;

  if (req.method !== "GET" || url.pathname !== "/pr-checks" || !prView) return undefined;

  const repo = url.searchParams.get("repo") ?? "";
  const pr = Number(url.searchParams.get("pr"));
  const head = url.searchParams.get("head") ?? undefined;

  if (!REPO_RE.test(repo) || !Number.isInteger(pr) || pr <= 0 || (head !== undefined && !/^[0-9a-f]{40}$/.test(head))) {
    return json(400, { error: "pass repo=<owner/name>, pr=<number> and optionally head=<commit sha>" });
  }

  return jsonOf(url, async () => {
    const { view, error } = await prView(repo, pr, head);
    // no `view` is a PR the batch cut short (too many checks or threads): the client reads it from GitHub itself
    const body = view === undefined ? {} : { view };

    return error ? { ...body, error } : body;
  });
};

const prContextRoute: Route = (r, req, url) => {
  const { prContext } = r.deps;

  if (req.method !== "GET" || url.pathname !== "/pr-context" || !prContext) return undefined;

  const repo = url.searchParams.get("repo") ?? "";
  const pr = Number(url.searchParams.get("pr"));

  if (!REPO_RE.test(repo) || !Number.isInteger(pr) || pr <= 0) return json(400, { error: "pass repo=<owner/name> and pr=<number>" });

  return jsonOf(url, () => prContext(repo, pr, url.searchParams.get("fresh") === "1"));
};

const ghReadRoute: Route = async (r, req, url) => {
  const { ghRead } = r.deps;

  if (req.method !== "POST" || url.pathname !== "/gh/read" || !ghRead) return undefined;

  let request: GhRequest;

  try {
    // SAFETY: shape-checked by `requestProblem` below
    request = JSON.parse(await req.text()) as GhRequest;
  } catch {
    return json(400, { error: "body must be a JSON request" });
  }

  const problem = requestProblem(request);

  if (problem) return json(400, { error: problem });

  return jsonOf(url, () => ghRead(request));
};

const ciLogsRoute: Route = async (r, req, url) => {
  const { ciLogs } = r.deps;

  if (req.method !== "POST" || url.pathname !== "/ci/logs" || !ciLogs) return undefined;

  const parsed = parseLogsRequest(await req.text());

  if ("problem" in parsed) return json(400, { error: parsed.problem });

  return jsonOf(url, () => ciLogs(parsed.request));
};

const ghInvalidateRoute: Route = (r, req, url) => {
  const { ghInvalidate } = r.deps;

  if (req.method !== "POST" || url.pathname !== "/gh/invalidate" || !ghInvalidate) return undefined;

  const repo = url.searchParams.get("repo") ?? undefined;
  const ws = url.searchParams.get("ws") ?? undefined;
  const numbers = (url.searchParams.get("numbers") ?? "").split(",").map(Number).filter((n) => Number.isInteger(n) && n > 0);

  if (repo !== undefined && !REPO_RE.test(repo)) return json(400, { error: "repo must be owner/name" });

  if (ws !== undefined && !NAME_RE.test(ws)) return json(400, { error: "ws is not a workspace name" });

  const scope: GhInvalidation = {};

  if (repo) scope.repo = repo;

  if (ws) scope.ws = ws;

  if (numbers.length) scope.numbers = numbers;

  return json(200, { touched: ghInvalidate(scope) });
};

const prListRoute: Route = (r, req, url) => {
  const list = /^\/refresh\/prlist\/(prs|reviews)$/.exec(url.pathname);
  const { refreshPrList } = r.deps;

  if (req.method !== "POST" || !list || !refreshPrList) return undefined;

  const kind = list[1] === "prs" ? "prs" : "reviews";
  const force = isForced(url);

  return (async () => {
    try {
      const { served, error } = await r.lists.get(`prlist:${kind}`, async () => {
        const at = await refreshPrList(kind, force);
        r.events.publish(`prlist:${kind}`);
        r.events.publish(`prs:${kind}`);

        return at;
      }, { ttlMs: PRLIST_TTL_MS, staleMs: PRLIST_STALE_MS, force });

      return json(200, servedBody(served, error));
    } catch (e) {
      return failed(url.pathname, e);
    }
  })();
};

const topRoute: Route = (r, req, url) => {
  const top = /^\/refresh\/top\/([^/]+)$/.exec(url.pathname);

  if (req.method !== "POST" || !top) return undefined;

  let ws: string;

  try {
    ws = decodeURIComponent(top[1]!);
  } catch {
    return json(400, { error: "bad workspace name" });
  }

  if (!NAME_RE.test(ws) || !r.deps.workspaceExists(ws)) return json(404, { error: `no workspace ${ws}` });

  return servedReply(refreshWs(r, ws, isForced(url)), url, ws, ws);
};

/** In the order they are tried; the first that claims the request answers it. */
const ROUTES: readonly Route[] = [statusRoute, eventsRoute, viewRoute, spawnRoute, sweepRoute, perfRoute, watchExpireRoute, watchWakeRoute, worklistRoute, prChecksRoute, prContextRoute, ghReadRoute, ciLogsRoute, ghInvalidateRoute, prListRoute, topRoute];

/** The routes, apart from the socket, so tests call them directly. */
export function createHandler(deps: HandlerDeps) {
  const now = deps.now ?? Date.now;
  const report = deps.log ?? (() => undefined);

  const onCacheError = (key: string, e: Error) => {
    report(`${key}: ${e.message}`);
    reportError("server.cache", e, { what: key.replace(/[^:]*$/, "").slice(0, -1) || key.split(":")[0] });
  };

  const r: RouteCtx = {
    deps,
    now,
    report,
    cache: new Cache<TopCache>({ maxInFlight: MAX_REFRESHES, now, onError: onCacheError }),
    perf: new Cache<number>({ maxInFlight: 1, now, onError: onCacheError }),
    lists: new Cache<number>({ maxInFlight: 2, now, onError: onCacheError }),
    events: createEvents(deps.onPublish),
    streams: new Set<() => void>(),
    startedAt: now(),
    state: { lastWorklistAt: 0, lastRequestAt: now(), draining: false },
  };

  async function handle(req: Request): Promise<Response> {
    r.state.lastRequestAt = now();
    const url = new URL(req.url);
    const refused = versionGuard(r, req, url);

    if (refused) return refused;

    for (const route of ROUTES) {
      const reply = await route(r, req, url);

      if (reply) return reply;
    }

    return json(404, { error: "not found" });
  }

  return {
    handle,
    /** Refresh `ws` as the sweep does: through the cache, so a pane's refresh and the sweep's share one fetch. */
    refresh: (ws: string) => refreshWs(r, ws, false),
    stats: () => r.cache.stats(),
    /** Zero while a pane holds an event stream: the server stays up as long as someone is watching. */
    idleForMs: () => (r.events.count > 0 ? 0 : now() - r.state.lastRequestAt),
    subscribers: () => r.events.count,
    streamCount: () => r.streams.size,
    /** Publish a change from outside the routes (the sweep, tests). */
    publish: (key: string) => r.events.publish(key),
    /** Mark the server as draining, so `GET /status` shows it while running work finishes. */
    drain: () => {
      r.state.draining = true;
    },
    /** End every event stream, so a client reconnects to whichever server runs next. */
    closeStreams: () => [...r.streams].forEach((close) => close()),
    /** Count the cached @prs or reviews refresh as old: a webhook said it changed. */
    expireList: (kind: PrListKind) => r.lists.expire(`prlist:${kind}`),
    busy: () => r.cache.busy || r.perf.busy || r.lists.busy || (deps.prBusy?.() ?? false) || (deps.worklistBusy?.() ?? false) || (deps.sweepBusy?.() ?? false),
  };
}

interface WorkerReply {
  ok: boolean;
  value?: unknown;
  cache?: TopCache;
  at?: number;
  /** A rate-limit failure seen inside the job. */
  limited?: string;
  /** The budget the call behind `limited` spent. */
  budget?: RateBudget;
  error?: string;
}

/**
 * One job in a worker thread of `file`: resolves with `pick` of its reply, or rejects with the error text it sent, with
 * `fallback` when it sent none, or on timeout (`label` names the job). The worker is gone by the time this settles.
 */
function workerJob<T, Message extends object>(file: string, message: Message, o: { timeoutMs: number; label: string; fallback: string; ws?: string; pick: (r: WorkerReply) => T | undefined }): Promise<T> {
  return new Promise((resolve, reject) => {
    const worker = new Worker(new URL(file, import.meta.url).href);

    const startedAt = Date.now();

    const fail = (error: Error, timeout = false) => {
      const ctx: ErrorContext = { what: o.label, op: { cmd: o.label, ms: Date.now() - startedAt - limit.suspendedMs(), timeout } };

      if (o.ws) ctx.ws = o.ws;
      reportError("server.worker", error, ctx);
      reject(error);
    };

    const limit = deadline(() => {
      worker.terminate();
      fail(new Error(`${o.label} timed out`), true);
    }, o.timeoutMs);

    const finish = () => {
      limit.cancel();
      worker.terminate();
    };

    worker.onmessage = (e: MessageEvent<WorkerReply>) => {
      finish();
      const picked = e.data.ok ? o.pick(e.data) : undefined;

      if (picked !== undefined) resolve(picked);
      else fail(new Error(e.data.error ?? o.fallback));
    };

    worker.onerror = (e) => {
      finish();
      fail(new Error(e.message));
    };

    worker.postMessage(message);
  });
}

/** What the refresh worker is told: the workspace, the PRs fetched ahead for it, and why gh calls are paused, if they are. */
interface RefreshJob {
  ws: string;
  prefetched: PrefetchedPrs;
  paused?: string;
  /** The user asked for this refresh (`r`): button `status` commands run even when their last output could be reused. */
  force?: boolean;
  /** Set while the rate-limit gate is paused, even on a forced refresh that may read PRs: button `status` commands keep their last output. */
  buttonsPaused?: string;
  /** Why REST is paused too: `refreshTop` skips its REST merge check. */
  restPaused?: string;
}

/** How a top refresh runs in its worker. */
interface RefreshOptions {
  timeoutMs?: number;
  /** Why `gh` is paused: no PR is read and the last values are kept. */
  paused?: string;
  /** Told the first rate-limit failure the worker's `gh` calls hit, and the budget that call spent. */
  onLimited?: (text: string, budget: RateBudget) => void;
  force?: boolean;
  buttonsPaused?: string;
  restPaused?: string;
}

const refreshJob = (ws: string, prefetched: PrefetchedPrs, o: RefreshOptions): RefreshJob => {
  const job: RefreshJob = { ws, prefetched };

  if (o.paused) job.paused = o.paused;

  if (o.force) job.force = true;

  if (o.buttonsPaused) job.buttonsPaused = o.buttonsPaused;

  if (o.restPaused) {
    job.restPaused = o.restPaused;
  }

  return job;
};

const REFRESH_WORKER = "./server-worker.ts";

/** A probe and up to one full search per owner, 30 s at most each. */
const PRLIST_WORKER_TIMEOUT_MS = 150_000;
const WORKER_GONE_MESSAGE = "server code was removed by an upgrade; exiting so the next client starts the installed version";

/** Whether the refresh worker's file is gone: pnpm deletes the old package folder on upgrade while its server still runs. */
export const workerFileGone = (worker: URL = new URL(REFRESH_WORKER, import.meta.url)): boolean => !existsSync(fileURLToPath(worker));

/** What one sweep-timer tick reads and calls. */
export interface SweepTickDeps {
  exiting: () => boolean;
  workerFileGone: () => boolean;
  /** Whether this server still holds its pid file and socket. */
  hold: () => ServerHold;
  shutdown: () => void;
  tick: () => void;
  log: (line: string) => void;
}

/** One sweep-timer tick: sweep, or exit when an upgrade removed the worker file. */
export function sweepTick(deps: SweepTickDeps): void {
  if (deps.exiting()) {
    return;
  }

  // a server no client calls must still go, or the sweep keeps judging workspaces from caches that never refresh
  if (deps.workerFileGone()) {
    deps.log(WORKER_GONE_MESSAGE);
    deps.shutdown();

    return;
  }

  const hold = deps.hold();

  // no client reaches a server that lost its socket or pid file, so it would run on unseen
  if (hold !== ServerHold.Held) {
    deps.log(`server lost its ${hold === ServerHold.PidTaken ? "pid file" : "socket"} to another start; exiting`);
    deps.shutdown();

    return;
  }

  deps.tick();
}

/** Run `refreshTop` in a worker thread, so the server stays responsive while `gh` runs. */
const refreshInWorker = (ws: string, prefetched: PrefetchedPrs = {}, o: RefreshOptions = {}): Promise<TopCache> =>
  workerJob(REFRESH_WORKER, refreshJob(ws, prefetched, o), {
    timeoutMs: o.timeoutMs ?? 120_000,
    label: `refresh of ${ws}`,
    ws,
    fallback: "refresh failed",
    pick: (r) => {
      if (r.limited) o.onLimited?.(r.limited, r.budget ?? RateBudget.Unknown);

      return r.cache;
    },
  });

/** Build the perf views in a worker thread: it reads and folds every workspace's history, which must not stall the server. Resolves with when they were built. */
const refreshPerfInWorker = (timeoutMs = 30_000): Promise<number> =>
  workerJob("./server-perf-worker.ts", {}, { timeoutMs, label: "perf refresh", fallback: "perf refresh failed", pick: (r) => r.at });

/** Write the stats export with `ob stats export`, a child process: it reads every workspace's history, which must not stall the server. Resolves with the lines written. */
async function exportInChild(mode: ExportMode, timeoutMs = 120_000): Promise<ExportResult> {
  const ob = process.env.OVERBRIDGE_OB || Bun.which("ob");

  if (!ob) throw new Error("stats export runs `ob`: set OVERBRIDGE_OB or put ob on PATH");
  const child = Bun.spawn({ cmd: [ob, "stats", "export", ...exportArgs(mode)], stdin: "ignore", stdout: "ignore", stderr: "pipe", timeout: timeoutMs, killSignal: "SIGKILL" });
  const [stderr, code] = await Promise.all([new Response(child.stderr).text(), child.exited]);

  if (child.signalCode) throw new Error(`stats export (${mode}) killed by ${child.signalCode} (limit ${Math.round(timeoutMs / 1000)} s)`);

  if (code !== 0) throw new Error(stderr.trim().split("\n").pop() || `stats export (${mode}) exited with ${code}`);
  const written = /^wrote (\d+) lines to /m.exec(stderr);

  if (!written) throw new Error("stats export did not say how many lines it wrote");

  return { lines: Number(written[1]) };
}

/** One job in a worker thread of `file`: its `{ok, value}` reply, or a rejection with the error text or on timeout. */
const workerCall = <T, Message extends object>(file: string, message: Message, timeoutMs = 120_000): Promise<T> =>
  workerJob(file, message, {
    timeoutMs,
    label: file,
    fallback: "job failed",
    // SAFETY: the caller names T for this worker file; the worker's reply value is not checked here, so T is the caller's contract with that worker
    pick: (r) => r.value as T | undefined,
  });

type Logger = (line: string) => void;

/** The rate-limit-aware readers of GitHub the handler and the sweep share. */
function buildGh(gate: RateGate, log: Logger) {
  const ghConfig = (() => {
    try {
      return loadRootLayers().ghBulk;
    } catch {
      return defaultGhBulkConfig();
    }
  })();

  const ghPolicy: Partial<GhBulkPolicy> = {
    metaTtlMs: ghConfig.metaTtlSeconds * 1000,
    metaStaleMs: ghConfig.metaStaleSeconds * 1000,
    stateTtlMs: ghConfig.stateTtlSeconds * 1000,
    stateSettledTtlMs: ghConfig.stateSettledTtlSeconds * 1000,
    searchTtlMs: ghConfig.searchTtlSeconds * 1000,
    missingTtlMs: ghConfig.missingTtlSeconds * 1000,
    immutableTtlMs: ghConfig.immutableTtlSeconds * 1000,
    lowRemaining: ghConfig.lowRemaining,
    maxEntries: ghConfig.maxEntries,
  };

  const ghBulk = new GhBulk({
    run: ghRun,
    policy: ghPolicy,
    paused: () => gate.message(),
    onLimited: (text) => void gate.observe(text, RateBudget.GraphQl),
  });

  const contextStore = new PrContextStore(
    contextDeps(ghBulk, { paused: () => gate.message(), onLimited: (text) => void gate.observe(text, RateBudget.Core) }),
  );

  const batcher = new PrBatcher({
    claimed: cachedClaimedPrs(CLAIMED_TTL_MS),
    paused: () => gate.message(),
    onError: (key, e) => {
      gate.observe(e.message, RateBudget.GraphQl);
      log(`${key}: ${e.message}`);
      reportError("server.pr-batch", e, { what: key });
    },
    // the batch already reads every claimed PR's checks: note when one first went green, with no call of its own
    onViews: (repo, prs) => {
      void recordGreens(repo, prs);

      // `overbridge gh pr-state` of a claimed PR then costs no call
      for (const [n, view] of Object.entries(prs)) ghBulk.seed(repo, Number(n), view);
    },
  });

  return { ghConfig, ghBulk, contextStore, batcher };
}

type GhParts = ReturnType<typeof buildGh>;

/** The worklist refresher; `forced.on` is set while a forced refresh that the gate let through is running: its board reads call `gh` despite the pause. */
function buildWorklist(gate: RateGate) {
  const forced = { on: false };

  const worklist = createWorklistRefresher({
    plan: () => workerCall("./server-worklist-worker.ts", { kind: "plan" }),
    read: async (source) => {
      const paused = source.kind === "github" && !forced.on ? gate.message() : undefined;

      if (paused) throw new Error(paused);

      try {
        return await workerCall("./server-worklist-worker.ts", { kind: "read", source }, 60_000);
      } catch (e) {
        if (source.kind === "github") gate.observe(e instanceof Error ? e.message : String(e));
        throw e;
      }
    },
    finish: (notes, read) => finishWorklist(notes, read),
  });

  return { worklist, forced };
}

function buildSweeper(log: Logger, refresh: (ws: string) => Promise<void>) {
  return createSweeper({
    claim: claimSweep,
    stale: staleCandidates,
    refresh,
    sweep: (failed) =>
      sweepMerged({
        ...defaultSweepDeps(),
        // a workspace whose refresh failed keeps; the sweep never judges it from an old cache
        refresh: (ws) => {
          const e = failed.get(ws);

          if (e) throw e;
        },
      }),
    now: Date.now,
    log,
    job: (ms, ok, use) => recordRun("sweep", ms, ok, undefined, use),
  });
}

const wakeWatch = () => {
  try {
    withState((s) => {
      s.watchAt = Math.min(s.watchAt ?? 0, Date.now() - WATCH_TICK_MS);
    });
  } catch (e) {
    reportError("server.webhooks", e, { what: "wake the watch" });
  }
};

/** What the routes read of GitHub: the PR batch, bulk reads, PR context and CI logs. */
function ghRoutes(gate: RateGate, gh: GhParts): Pick<HandlerDeps, "prBatch" | "prView" | "prBusy" | "ghRead" | "ghInvalidate" | "ghStats" | "prContext" | "prContextStats" | "ciLogs" | "rateStats"> {
  const { ghBulk, contextStore, batcher, ghConfig } = gh;

  return {
    prBatch: () => batcher.stats(),
    prView: async (repo, pr, head) => {
      const { prs, error } = await batcher.get(repo, [pr], { heads: head ? { [pr]: head } : {} });

      return error ? { view: prs[pr], error } : { view: prs[pr] };
    },
    prBusy: () => batcher.busy,
    rateStats: () => gate.stats(),
    ghRead: ghConfig.enabled
      ? (req) => runGhRequest(ghBulk, req)
      : (req) => runGhRequest(new GhBulk({ run: ghRun, paused: () => gate.message(), onLimited: (text) => void gate.observe(text, RateBudget.GraphQl) }), { ...req, fresh: true }),
    ghInvalidate: (o) => {
      const repos = o.repo ? [o.repo] : o.ws ? slugsOfWorkspace(o.ws) : [];

      return repos.reduce((n, r) => n + ghBulk.invalidate(r, o.numbers) + contextStore.invalidate(r, o.numbers), 0);
    },
    ghStats: () => ghBulk.stats(),
    prContext: (repo, pr, fresh) => contextStore.get(repo, pr, fresh),
    prContextStats: () => contextStore.stats(),
    ciLogs: (req) => fetchLogs(req, serverLogsDeps({ paused: () => gate.message(), onLimited: (text) => void gate.observe(text, RateBudget.Core) })),
  };
}

/** The refreshes the routes start: the worklist, PR lists and a workspace's top. */
function refreshRoutes(gate: RateGate, gh: GhParts, wl: ReturnType<typeof buildWorklist>): Pick<HandlerDeps, "refreshWorklist" | "worklistStats" | "worklistBusy" | "refreshPrList" | "refreshTop" | "refreshPerf"> {
  return {
    refreshWorklist: async (force) => {
      wl.forced.on = force && gate.allowForced();
      let r;

      try {
        r = await wl.worklist.refresh(force);
      } finally {
        wl.forced.on = false;
      }

      // a failed planning job serves the last timestamp with `error`; the file was not rebuilt, so the route must not answer 200
      if (r.error) throw new Error(r.error);

      return r.value;
    },
    worklistStats: () => wl.worklist.stats(),
    worklistBusy: () => wl.worklist.busy,
    refreshPrList: async (kind, force) => {
      // as the top refresh: a forced read goes past a pause once, and every failure that reads as a rate limit feeds the gate
      const forced = force && gate.allowForced();
      const paused = gate.message();

      if (paused && !forced) throw new Error(paused);
      const read = await workerCall<PrListCache, { kind: PrListKind; force: boolean }>("./server-prlist-worker.ts", { kind, force: forced }, PRLIST_WORKER_TIMEOUT_MS);

      if (read.error) {
        gate.observe(read.error);
        throw new Error(read.error);
      }

      return read.at;
    },
    refreshTop: async (ws, o) => {
      // a forced refresh (the user's `r`) goes past a pause once, to learn whether the limit is still on; every call that sees one feeds the gate
      const forced = o?.force === true && gate.allowForced();

      const prefetched = await prefetchFor(ws, gh.batcher, { force: forced });
      const job: RefreshOptions = { onLimited: (text, budget) => void gate.observe(text, budget), force: forced };
      // a forced refresh reads PRs through a pause to learn whether it is over; the button commands call GitHub themselves, so they wait for the gate
      const paused = gate.message();

      if (paused) job.buttonsPaused = paused;

      if (paused && !forced) job.paused = paused;
      const restPaused = gate.restMessage();

      if (restPaused) {
        job.restPaused = restPaused;
      }

      return refreshInWorker(ws, prefetched, job);
    },
    refreshPerf: refreshPerfInWorker,
  };
}

/** Everything the passes below tick: the server's lifetime and its services. */
interface ServeLife {
  exiting: boolean;
  shutdown: () => Promise<void>;
}

/** Usage, reclaim, reap and priority share one beat: each tick starts one child that runs the passes now due, so they read one process list. A child still running is skipped over, never stacked. */
function startPassBeat(life: ServeLife, log: Logger): void {
  const lastPass: Partial<Record<PassName, number>> = {};
  let passTickRunning = false;

  setInterval(() => {
    if (life.exiting) return;

    if (passTickRunning) return skippedPass("pass-tick");
    const now = Date.now();
    // passes the Rust daemon runs in-process (its marker names them while it lives) get no child
    const owned = readOwnedPasses(metaDir(), pidAlive);
    const due = withoutOwned(duePasses(PASS_EVERY_MS, lastPass, now), owned);

    if (!due.length) return;

    due.forEach((p) => (lastPass[p] = now));
    passTickRunning = true;
    timedPass("pass-tick", () => startPassTick(due))
      .then((code) => {
        if (code !== 0) {
          // a failed or timed-out child gives its passes another try next tick, not a whole beat later
          due.forEach((p) => delete lastPass[p]);
          log(`pass tick (${due.join(", ")}) exited ${code}; run \`overbridge pass-tick ${due.join(" ")}\` to see why`);
          reportError("server.pass-tick", new Error(`pass tick exited ${code}`), { op: { cmd: "overbridge", argv: `overbridge pass-tick ${due.join(" ")}`, exit: code } });
        }
      })
      .catch((e: Error) => {
        due.forEach((p) => delete lastPass[p]);
        log(`pass tick failed to start: ${e.message}`);
        reportError("server.pass-tick", e, { what: "pass failed to start", op: { cmd: "overbridge", argv: `overbridge pass-tick ${due.join(" ")}` } });
      })
      .finally(() => {
        passTickRunning = false;
      });
  }, PASS_TICK_MS);
}

/** The server's own timers: the sweep, the passes, the export and the idle exit. */
interface TimerParts {
  handler: ReturnType<typeof createHandler>;
  sweeper: ReturnType<typeof buildSweeper>;
  exporter: ReturnType<typeof createExporter>;
  hold: ReturnType<typeof holdTracker>;
  liveExport: boolean;
}

function startTimers(life: ServeLife, parts: TimerParts, log: Logger): void {
  const { handler, sweeper, exporter, hold, liveExport } = parts;

  // sidebars ask `GET /sweep` and skip their own, so this is the one sweep; `claimSweep` keeps it to one per MERGE_SWEEP_MS
  setInterval(
    () =>
      sweepTick({
        exiting: () => life.exiting,
        workerFileGone,
        hold,
        shutdown: () => void life.shutdown(),
        tick: () => void sweeper.tick(),
        log,
      }),
    SWEEP_TICK_MS,
  );
  startPassBeat(life, log);

  if (liveExport) {
    setInterval(() => {
      // obd runs the export while its marker names it; a dead or stale marker hands it back
      if (!life.exiting && !readOwnedPasses(metaDir(), pidAlive).has("export")) {
        void exporter.tick();
      }
    }, EXPORT_TICK_MS);
  }

  setInterval(() => {
    if (handler.idleForMs() >= IDLE_EXIT_MS && !handler.busy()) void life.shutdown();
  }, 30_000);
}

/** Binds the socket (mode 0600) to the handler. */
function listen(sock: string, handler: ReturnType<typeof createHandler>) {
  const old = process.umask(0o177);

  // a refresh outlasts Bun's 10 s default idle timeout, so each request opts out of it
  const server = Bun.serve({
    unix: sock,
    fetch: (req, srv) => {
      srv.timeout(req, 0);

      return handler.handle(req);
    },
  });

  process.umask(old);

  try {
    chmodSync(sock, 0o600);
  } catch {
    // the socket is already 0600 from the umask set before Bun.serve
  }

  return server;
}

function startExporter(gate: RateGate, log: Logger) {
  return createExporter({
    historyAt: () => newestMtime(historyDir()),
    linksAt: () => newestMtime(linksDir()),
    run: (mode) => exportInChild(mode),
    ghPaused: () => gate.message() !== undefined,
    readStatus: () => readExportStatus(),
    writeStatus: (s) => writeExportStatus(s, exportStatusFile()),
    path: defaultExportPath(),
    now: Date.now,
    log,
  });
}

interface HandlerParts {
  gate: RateGate;
  gh: GhParts;
  wl: ReturnType<typeof buildWorklist>;
  sweeper: ReturnType<typeof buildSweeper>;
  exporter: ReturnType<typeof createExporter>;
  liveExport: boolean;
  life: ServeLife;
  behindObd: boolean;
  log: Logger;
}

function buildServerHandler(p: HandlerParts) {
  return createHandler({
    watchWake: wakeWatch,
    sweepStats: () => p.sweeper.stats(),
    sweepBusy: () => p.sweeper.busy,
    ...refreshRoutes(p.gate, p.gh, p.wl),
    ...ghRoutes(p.gate, p.gh),
    exportStats: () => (p.liveExport ? p.exporter.stats() : { off: "perf.live-export is false" }),
    workspaceExists: (ws) => ws in readState().workspaces,
    cacheFileAt: (ws) => readTopCache(ws).at,
    views: realViewReaders(),
    obView,
    agentSpawn: realAgentSpawn,
    log: p.log,
    version: overbridgeVersion(),
    buildTime: overbridgeBuildTime(),
    workerFileGone,
    onVersionMismatch: () => void p.life.shutdown(),
    onPublish: p.behindObd ? (key: string) => void call("POST", "/events/publish", { timeoutMs: 500, body: JSON.stringify({ key }) }) : undefined,
  });
}

/** A second obd exits at once; one already there keeps its place. */
function frontWithObd(behindObd: boolean, log: Logger): void {
  const obd = behindObd ? obdBinary() : undefined;

  if (!obd) return;
  spawnObd(obd);
  log(`fronted by ${obd}`);
}

function startGuards(handler: ReturnType<typeof createHandler>, behindObd: boolean, log: Logger) {
  // obd watches the meta dir itself while it fronts this server: a second watch would publish every change twice
  const guiWatch = behindObd ? () => undefined : startGuiWatch(metaDir(), (key) => handler.publish(key), log);

  // a hung server answers nothing and cannot notice: a watchdog thread kills it and starts a replacement
  const watchdog = startWatchdog({ stopMarker: stoppingFile(), restart: ["sh", "-c", 'sleep 1; exec "$@"', "sh", ...selfCommand(), "serve"] });

  return { guiWatch, watchdog };
}

function serverLog(): Logger {
  const logger = startLogging("server");

  return (line) => {
    consoleLog(line);
    logger.info(line);
  };
}

interface ShutdownParts {
  handler: ReturnType<typeof createHandler>;
  exporter: ReturnType<typeof createExporter>;
  server: ReturnType<typeof listen>;
  stopWatchdog: () => void;
  stopGuiWatch: () => void;
  files: Parameters<typeof releaseServerFiles>[0];
}

function makeShutdown(life: ServeLife, p: ShutdownParts): () => Promise<void> {
  return async () => {
    if (life.exiting) return;
    life.exiting = true;
    p.handler.drain();

    // finish what runs, then go: the next client call starts the new version; an export cut short would leave its temporary file
    while (p.handler.busy() || p.exporter.busy) await Bun.sleep(100);
    p.stopWatchdog();
    p.stopGuiWatch();

    // nothing the machine-pressure loop stopped stays stopped
    try {
      resumeAll();
    } catch {
      // the watchdog sh it started resumes them in the end
    }

    p.handler.closeStreams();
    await p.server.stop();

    releaseServerFiles(p.files);

    process.exit(0);
  };
}

interface ServeIdentity {
  stem: string;
  behindObd: boolean;
  pid: string;
  log: Logger;
}

async function runServer(id: ServeIdentity): Promise<void> {
  const { stem, behindObd, pid, log } = id;
  const front = () => frontWithObd(behindObd, log);
  const sock = socketPath(undefined, stem);
  rmSync(sock, { force: true });
  // a stop that is over (this is a new server) must not stop the watchdog from restarting this one
  rmSync(stoppingFile(), { force: true });
  const life: ServeLife = { exiting: false, shutdown: () => Promise.resolve() };
  // a rate-limit reply pauses every gh key until GitHub's reset: they serve what they hold and say why
  const gate = new RateGate({ lookupReset: ghResetLookup, log });

  // keeps the stats export current for readers; offline between the hourly runs that read `gh`; `perf.live-export: false` turns it off
  const liveExport = rootPerf().liveExport;
  const exporter = startExporter(gate, log);
  const gh = buildGh(gate, log);
  const wl = buildWorklist(gate);
  const sweepRefresh = { run: (_ws: string): Promise<void> => Promise.resolve() };
  const sweeper = buildSweeper(log, (ws) => sweepRefresh.run(ws));

  const handler = buildServerHandler({ gate, gh, wl, sweeper, exporter, liveExport, life, behindObd, log });
  sweepRefresh.run = async (ws) => {
    const got = await handler.refresh(ws);

    // a stale value served over a failed refresh is a failure here: the sweep must not judge that workspace from it
    if (got.error) throw markReported(new Error(got.error));
  };

  const server = listen(sock, handler);

  if (!behindObd) {
    const watchCfg = loadRootLayers().watch;

    if (watchCfg.enabled && watchCfg.webhooks.enabled) log("watch.webhooks is enabled but the webhook receiver lives in obd: install obd, or the server gets no deliveries");
  }

  const boundInode = inodeOf(sock);
  const hold = holdTracker(() => serverHold({ pidInFile: readServerPid(stem), pid: process.pid, socketInode: inodeOf(sock), boundInode }));
  log(`serving on ${sock}`);

  front();

  const stops = startGuards(handler, behindObd, log);

  life.shutdown = makeShutdown(life, { handler, exporter, server, stopWatchdog: stops.watchdog, stopGuiWatch: stops.guiWatch, files: { sock, pidFile: pid, boundInode, pid: process.pid } });

  process.on("SIGTERM", () => void life.shutdown());
  process.on("SIGINT", () => void life.shutdown());
  startTimers(life, { handler, sweeper, exporter, hold, liveExport }, log);
  await new Promise<void>(() => undefined);
}

/** `overbridge serve`: runs until idle, killed, its code is removed, or a client of a newer version calls. */
export async function serve(): Promise<void> {
  mkdirSync(metaDir(), { recursive: true });
  const log = serverLog();

  // behind obd this server serves under server-ts.*, and obd owns server.sock and server.pid
  const stem = serveStem();
  const behindObd = stem === UPSTREAM_STEM;
  const pid = pidFile(stem);

  const front = () => frontWithObd(behindObd, log);

  if (!takePidFile(pid, pidAlive)) {
    log("server already running");
    // an obd that died leaves this server up: a client's retry must bring the front back
    front();

    return;
  }

  await runServer({ stem, behindObd, pid, log });
}
