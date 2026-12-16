import { chmodSync, existsSync, mkdirSync, rmSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { NAME_RE, metaDir, selfCommand } from "./paths";
import { pidAlive } from "./proc";
import { Cache, type CacheStats, errorText, type Served } from "./server-cache";
import { helloFrame } from "./gui-model";
import { startGuiWatch } from "./gui-watch-run";
import { realViewReaders } from "./gui-views-run";
import { type ViewReaders, viewOf } from "./gui-views";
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
import { isRelevant, obdOwnsReceiver, startWebhooks } from "./webhook-run";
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
import { type PrListCache, type PrListKind, readPrList } from "./prlist-data";
import { cachedClaimedPrs, prefetchFor, slugsOfWorkspace } from "./server-prs";
import { GhBulk, type GhBulkPolicy } from "./gh-bulk";
import { type GhReply, type GhRequest, requestProblem, runGhRequest } from "./gh-bulk-api";
import { defaultGhBulkConfig, loadRootLayers, type RustMode } from "./project-config";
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
export const CLAIMED_TTL_MS = 5_000;

export const TOP_TTL_MS = 60_000;
export const TOP_STALE_MS = 10 * 60_000;

/** The perf views are cheap to build, so they are rebuilt often; a stale set is served while one builds. */
export const PERF_TTL_MS = 5_000;
export const PERF_STALE_MS = 60_000;

/** Long enough to share one read between callers that ask together, short of the panes' 60 s refresh. */
export const PRLIST_TTL_MS = 30_000;
export const PRLIST_STALE_MS = 30 * 60_000;

/** How often the server checks whether the sweep is due. */
export const SWEEP_TICK_MS = 5_000;
export const IDLE_EXIT_MS = 10 * 60_000;

/** Refreshes running at once: each runs `gh` calls of its own. */
export const MAX_REFRESHES = 4;

/** One PR from the shared batch: null when GitHub has no such PR, undefined when the batch cut it short; `error` when it is stale. */
export interface BatchedPrView {
  view: PrView | null | undefined;
  error?: string;
}

/** What a write touched: a repo, or every repo of a workspace, and the items it named. */
export interface GhInvalidation {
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
  /** The readers behind `GET /view/<path>`, the GUI's JSON view models. Absent: the route answers 404. */
  views?: ViewReaders;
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

/** The routes, apart from the socket, so tests call them directly. */
export function createHandler(deps: HandlerDeps) {
  const now = deps.now ?? Date.now;
  const report = deps.log ?? (() => undefined);

  const onCacheError = (key: string, e: Error) => {
    report(`${key}: ${e.message}`);
    reportError("server.cache", e, { what: key.replace(/[^:]*$/, "").slice(0, -1) || key.split(":")[0] });
  };

  const cache = new Cache<TopCache>({ maxInFlight: MAX_REFRESHES, now, onError: onCacheError });
  const perf = new Cache<number>({ maxInFlight: 1, now, onError: onCacheError });
  const lists = new Cache<number>({ maxInFlight: 2, now, onError: onCacheError });
  const events = createEvents(deps.onPublish);
  /** Ends each open event stream; a stream the client drops removes itself. */
  const streams = new Set<() => void>();
  let lastWorklistAt = 0;
  const startedAt = now();
  let lastRequestAt = now();
  let draining = false;

  /** One workspace's top refresh through the shared cache: single flight, TTL, backoff, the in-flight cap. */
  function refreshWs(ws: string, force: boolean) {
    return cache.get(`top:${ws}`, async () => {
      const built = await deps.refreshTop(ws, { force });
      // the cache file is written by now, so a pane that reads it on this event sees the new value
      events.publish(`top:${ws}`);

      return built;
    }, {
      ttlMs: TOP_TTL_MS,
      staleMs: TOP_STALE_MS,
      force,
      // a cache file older than the TTL (rewritten, deleted or never written) is refreshed even when the entry is young
      expired: now() - deps.cacheFileAt(ws) >= TOP_TTL_MS,
    });
  }

  /** `GET /events`: a stream that stays open, with a heartbeat so both ends can tell the other is gone. */
  function eventStream(): Response {
    const enc = new TextEncoder();
    let cleanup = () => {};

    const body = new ReadableStream<Uint8Array>({
      start(controller) {
        const send = (frame: string) => controller.enqueue(enc.encode(frame));
        const unsubscribe = events.subscribe(send);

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
          streams.delete(close);
          // idle exit counts from the last stream closing, not from when it opened hours ago
          lastRequestAt = now();
        }

        cleanup = end;
        streams.add(close);
        send(helloFrame());
        send(CONNECTED_FRAME);
      },
      cancel() {
        cleanup();
      },
    });

    return new Response(body, { headers: { "content-type": "text/event-stream", "cache-control": "no-cache", connection: "keep-alive" } });
  }

  async function handle(req: Request): Promise<Response> {
    lastRequestAt = now();
    const url = new URL(req.url);
    const theirs = req.headers.get(VERSION_HEADER);

    // `/status` reads no worker, so it keeps answering and `overbridge server status` still works until the server exits
    if (url.pathname !== "/status" && deps.workerFileGone?.()) {
      // an upgrade deleted this server's files, so every worker it starts fails: go, and the caller's next call starts the installed version
      if (!draining) {
        report(WORKER_GONE_MESSAGE);
        draining = true;
        deps.onVersionMismatch();
      }

      return json(503, { error: "server code was removed by an upgrade; restarting" });
    }

    if (theirs && theirs !== deps.version) {
      // only a client of a newer build may replace this server, so builds running side by side (an older pane that
      // outlived an upgrade, a dev checkout) cannot keep killing each other's server
      if (shouldReplace({ version: theirs, buildTime: parseBuildTime(req.headers.get(BUILD_HEADER) ?? undefined) }, { version: deps.version, buildTime: deps.buildTime })) {
        draining = true;
        deps.onVersionMismatch();
      }

      return json(409, { error: "version mismatch", server: deps.version, client: theirs });
    }

    if (req.method === "GET" && url.pathname === "/status") {
      const status: StatusBody = { version: deps.version, pid: process.pid, uptimeMs: now() - startedAt, draining, subscribers: events.count, ...cache.stats(), perf: perf.stats() };

      if (deps.prBatch) status.prBatch = deps.prBatch();

      if (deps.ghStats) status.ghBulk = deps.ghStats();

      if (deps.prContextStats) status.prContext = deps.prContextStats();

      if (deps.worklistStats) status.worklist = deps.worklistStats();

      if (deps.sweepStats) status.sweep = deps.sweepStats();

      if (deps.exportStats) {
        status.export = deps.exportStats();
      }

      if (deps.rateStats) status.rateLimit = deps.rateStats();

      return json(200, status);
    }

    if (req.method === "GET" && url.pathname === "/events") {
      return eventStream();
    }

    if (req.method === "GET" && url.pathname.startsWith("/view/") && deps.views) {
      try {
        const reply = viewOf(url.pathname.slice("/view/".length), deps.views);

        return json(reply.status, reply.body);
      } catch (e) {
        return failed(url.pathname, e);
      }
    }

    if (req.method === "GET" && url.pathname === "/sweep" && deps.sweepStats) {
      // a sidebar asks this to learn the server runs the sweep, so it skips its own
      return json(200, { owner: true, ...deps.sweepStats() });
    }

    if (req.method === "POST" && url.pathname === "/refresh/perf") {
      const got = perf.get("perf", async () => {
        const at = await deps.refreshPerf();
        events.publish("perf");
        events.publish("stats");

        return at;
      }, { ttlMs: PERF_TTL_MS, staleMs: PERF_STALE_MS, force: url.searchParams.get("force") === "1", swr: true });

      if (url.searchParams.get("async") === "1") {
        got.catch(() => undefined);

        return json(202, { queued: "perf" });
      }

      try {
        const { served, error } = await got;

        return json(200, servedBody(served, error));
      } catch (e) {
        return failed(url.pathname, e);
      }
    }

    // obd's webhook receiver says a delivery moved a listed PR: the cached list is old, and the watch should look now
    if (req.method === "POST" && url.pathname === "/watch/expire") {
      lists.expire("prlist:prs");

      return json(200, { ok: true });
    }

    if (req.method === "POST" && url.pathname === "/watch/wake" && deps.watchWake) {
      deps.watchWake();

      return json(200, { ok: true });
    }

    if (req.method === "POST" && url.pathname === "/refresh/worklist" && deps.refreshWorklist) {
      try {
        const at = await deps.refreshWorklist(url.searchParams.get("force") === "1");

        // the worklist refresher serves its own cache, so only a new build is a change
        if (at !== lastWorklistAt) {
          lastWorklistAt = at;
          events.publish("worklist");
        }

        return json(200, { served: at });
      } catch (e) {
        return failed(url.pathname, e);
      }
    }

    if (req.method === "GET" && url.pathname === "/pr-checks" && deps.prView) {
      const repo = url.searchParams.get("repo") ?? "";
      const pr = Number(url.searchParams.get("pr"));
      const head = url.searchParams.get("head") ?? undefined;

      if (!/^[\w.-]+\/[\w.-]+$/.test(repo) || !Number.isInteger(pr) || pr <= 0 || (head !== undefined && !/^[0-9a-f]{40}$/.test(head))) {
        return json(400, { error: "pass repo=<owner/name>, pr=<number> and optionally head=<commit sha>" });
      }

      try {
        const { view, error } = await deps.prView(repo, pr, head);
        // no `view` is a PR the batch cut short (too many checks or threads): the client reads it from GitHub itself
        const body = view === undefined ? {} : { view };

        return json(200, error ? { ...body, error } : body);
      } catch (e) {
        return failed(url.pathname, e);
      }
    }

    if (req.method === "GET" && url.pathname === "/pr-context" && deps.prContext) {
      const repo = url.searchParams.get("repo") ?? "";
      const pr = Number(url.searchParams.get("pr"));

      if (!/^[\w.-]+\/[\w.-]+$/.test(repo) || !Number.isInteger(pr) || pr <= 0) return json(400, { error: "pass repo=<owner/name> and pr=<number>" });

      try {
        return json(200, await deps.prContext(repo, pr, url.searchParams.get("fresh") === "1"));
      } catch (e) {
        return failed(url.pathname, e);
      }
    }

    if (req.method === "POST" && url.pathname === "/gh/read" && deps.ghRead) {
      let request: GhRequest;

      try {
        // SAFETY: shape-checked by `requestProblem` below
        request = JSON.parse(await req.text()) as GhRequest;
      } catch {
        return json(400, { error: "body must be a JSON request" });
      }

      const problem = requestProblem(request);

      if (problem) return json(400, { error: problem });

      try {
        return json(200, await deps.ghRead(request));
      } catch (e) {
        return failed(url.pathname, e);
      }
    }

    if (req.method === "POST" && url.pathname === "/ci/logs" && deps.ciLogs) {
      const parsed = parseLogsRequest(await req.text());

      if ("problem" in parsed) return json(400, { error: parsed.problem });

      try {
        return json(200, await deps.ciLogs(parsed.request));
      } catch (e) {
        return failed(url.pathname, e);
      }
    }

    if (req.method === "POST" && url.pathname === "/gh/invalidate" && deps.ghInvalidate) {
      const repo = url.searchParams.get("repo") ?? undefined;
      const ws = url.searchParams.get("ws") ?? undefined;
      const numbers = (url.searchParams.get("numbers") ?? "").split(",").map(Number).filter((n) => Number.isInteger(n) && n > 0);

      if (repo !== undefined && !/^[\w.-]+\/[\w.-]+$/.test(repo)) return json(400, { error: "repo must be owner/name" });

      if (ws !== undefined && !NAME_RE.test(ws)) return json(400, { error: "ws is not a workspace name" });

      const scope: GhInvalidation = {};

      if (repo) scope.repo = repo;

      if (ws) scope.ws = ws;

      if (numbers.length) scope.numbers = numbers;

      return json(200, { touched: deps.ghInvalidate(scope) });
    }

    const list = /^\/refresh\/prlist\/(prs|reviews)$/.exec(url.pathname);

    if (req.method === "POST" && list && deps.refreshPrList) {
      const kind = list[1] === "prs" ? "prs" : "reviews";
      const refreshList = deps.refreshPrList;
      const force = url.searchParams.get("force") === "1";

      try {
        const { served, error } = await lists.get(`prlist:${kind}`, async () => {
          const at = await refreshList(kind, force);
          events.publish(`prlist:${kind}`);
          events.publish(`prs:${kind}`);

          return at;
        }, { ttlMs: PRLIST_TTL_MS, staleMs: PRLIST_STALE_MS, force });

        return json(200, servedBody(served, error));
      } catch (e) {
        return failed(url.pathname, e);
      }
    }

    const top = /^\/refresh\/top\/([^/]+)$/.exec(url.pathname);

    if (req.method === "POST" && top) {
      let ws: string;

      try {
        ws = decodeURIComponent(top[1]!);
      } catch {
        return json(400, { error: "bad workspace name" });
      }

      if (!NAME_RE.test(ws) || !deps.workspaceExists(ws)) return json(404, { error: `no workspace ${ws}` });
      const force = url.searchParams.get("force") === "1";
      const got = refreshWs(ws, force);

      if (url.searchParams.get("async") === "1") {
        got.catch(() => undefined);

        return json(202, { queued: ws });
      }

      try {
        const { served, error } = await got;

        return json(200, servedBody(served, error, ws));
      } catch (e) {
        return failed(url.pathname, e);
      }
    }

    return json(404, { error: "not found" });
  }

  return {
    handle,
    /** Refresh `ws` as the sweep does: through the cache, so a pane's refresh and the sweep's share one fetch. */
    refresh: (ws: string) => refreshWs(ws, false),
    stats: () => cache.stats(),
    /** Zero while a pane holds an event stream: the server stays up as long as someone is watching. */
    idleForMs: () => (events.count > 0 ? 0 : now() - lastRequestAt),
    subscribers: () => events.count,
    streamCount: () => streams.size,
    /** Publish a change from outside the routes (the sweep, tests). */
    publish: (key: string) => events.publish(key),
    /** Mark the server as draining, so `GET /status` shows it while running work finishes. */
    drain: () => {
      draining = true;
    },
    /** End every event stream, so a client reconnects to whichever server runs next. */
    closeStreams: () => [...streams].forEach((close) => close()),
    /** Count the cached @prs or reviews refresh as old: a webhook said it changed. */
    expireList: (kind: PrListKind) => lists.expire(`prlist:${kind}`),
    busy: () => cache.busy || perf.busy || lists.busy || (deps.prBusy?.() ?? false) || (deps.worklistBusy?.() ?? false) || (deps.sweepBusy?.() ?? false),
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
export interface RefreshOptions {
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
export const refreshInWorker = (ws: string, prefetched: PrefetchedPrs = {}, o: RefreshOptions = {}): Promise<TopCache> =>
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
export const refreshPerfInWorker = (timeoutMs = 30_000): Promise<number> =>
  workerJob("./server-perf-worker.ts", {}, { timeoutMs, label: "perf refresh", fallback: "perf refresh failed", pick: (r) => r.at });

/** Write the stats export with `ob stats export`, a child process: it reads every workspace's history, which must not stall the server. Resolves with the lines written. */
export async function exportInChild(mode: ExportMode, timeoutMs = 120_000): Promise<ExportResult> {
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
export const workerCall = <T, Message extends object>(file: string, message: Message, timeoutMs = 120_000): Promise<T> =>
  workerJob(file, message, {
    timeoutMs,
    label: file,
    fallback: "job failed",
    // SAFETY: the caller names T for this worker file; the worker's reply value is not checked here, so T is the caller's contract with that worker
    pick: (r) => r.value as T | undefined,
  });

/** `rust.server` from the root config; `off` when it cannot be read, so a broken config keeps the TS server on its own socket. */
function serverRustMode(): RustMode {
  try {
    return loadRootLayers().rust.server;
  } catch {
    return "off";
  }
}

/** `overbridge serve`: runs until idle, killed, its code is removed, or a client of a newer version calls. */
export async function serve(): Promise<void> {
  mkdirSync(metaDir(), { recursive: true });
  const logger = startLogging("server");

  const log = (line: string) => {
    consoleLog(line);
    logger.info(line);
  };

  // behind obd this server serves under server-ts.*, and obd owns server.sock and server.pid
  const stem = serveStem(serverRustMode());
  const behindObd = stem === UPSTREAM_STEM;
  const pid = pidFile(stem);

  // a second obd exits at once; one already there keeps its place
  const front = () => {
    const obd = behindObd ? obdBinary() : undefined;

    if (!obd) return;
    spawnObd(obd);
    log(`fronted by ${obd}`);
  };

  if (!takePidFile(pid, pidAlive)) {
    log("server already running");
    // an obd that died leaves this server up: a client's retry must bring the front back
    front();

    return;
  }

  const sock = socketPath(undefined, stem);
  rmSync(sock, { force: true });
  // a stop that is over (this is a new server) must not stop the watchdog from restarting this one
  rmSync(stoppingFile(), { force: true });
  let exiting = false;
  // a rate-limit reply pauses every gh key until GitHub's reset: they serve what they hold and say why
  const gate = new RateGate({ lookupReset: ghResetLookup, log });

  // keeps the stats export current for readers; offline between the hourly runs that read `gh`; `perf.live-export: false` turns it off
  const liveExport = rootPerf().liveExport;

  const exporter = createExporter({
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

  // set while a forced worklist refresh that the gate let through is running: its board reads call `gh` despite the pause
  let worklistForced = false;

  const worklist = createWorklistRefresher({
    plan: () => workerCall("./server-worklist-worker.ts", { kind: "plan" }),
    read: async (source) => {
      const paused = source.kind === "github" && !worklistForced ? gate.message() : undefined;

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

  let refreshForSweep: (ws: string) => Promise<void> = () => Promise.resolve();

  const sweeper = createSweeper({
    claim: claimSweep,
    stale: staleCandidates,
    refresh: (ws) => refreshForSweep(ws),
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

  const wakeWatch = () => {
    try {
      withState((s) => {
        s.watchAt = Math.min(s.watchAt ?? 0, Date.now() - WATCH_TICK_MS);
      });
    } catch (e) {
      reportError("server.webhooks", e, { what: "wake the watch" });
    }
  };

  const handler = createHandler({
    watchWake: wakeWatch,
    sweepStats: () => sweeper.stats(),
    sweepBusy: () => sweeper.busy,
    refreshWorklist: async (force) => {
      worklistForced = force && gate.allowForced();
      let r;

      try {
        r = await worklist.refresh(force);
      } finally {
        worklistForced = false;
      }

      // a failed planning job serves the last timestamp with `error`; the file was not rebuilt, so the route must not answer 200
      if (r.error) throw new Error(r.error);

      return r.value;
    },
    worklistStats: () => worklist.stats(),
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
    worklistBusy: () => worklist.busy,
    rateStats: () => gate.stats(),
    refreshTop: async (ws, o) => {
      // a forced refresh (the user's `r`) goes past a pause once, to learn whether the limit is still on; every call that sees one feeds the gate
      const forced = o?.force === true && gate.allowForced();

      const prefetched = await prefetchFor(ws, batcher, { force: forced });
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
    prBatch: () => batcher.stats(),
    prView: async (repo, pr, head) => {
      const { prs, error } = await batcher.get(repo, [pr], { heads: head ? { [pr]: head } : {} });

      return error ? { view: prs[pr], error } : { view: prs[pr] };
    },
    prBusy: () => batcher.busy,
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
    refreshPerf: refreshPerfInWorker,
    exportStats: () => (liveExport ? exporter.stats() : { off: "perf.live-export is false" }),
    workspaceExists: (ws) => ws in readState().workspaces,
    cacheFileAt: (ws) => readTopCache(ws).at,
    views: realViewReaders(),
    log,
    version: overbridgeVersion(),
    buildTime: overbridgeBuildTime(),
    workerFileGone,
    onVersionMismatch: () => void shutdown(),
    onPublish: behindObd ? (key: string) => void call("POST", "/events/publish", { timeoutMs: 500, body: JSON.stringify({ key }) }) : undefined,
  });

  refreshForSweep = async (ws) => {
    const got = await handler.refresh(ws);

    // a stale value served over a failed refresh is a failure here: the sweep must not judge that workspace from it
    if (got.error) throw markReported(new Error(got.error));
  };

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

  const rootLayers = loadRootLayers();
  const watchCfg = rootLayers.watch;

  // webhooks follow the watch: with it off there is nothing to wake; with rust.server on, obd binds the port instead
  const webhooks = startWebhooks(watchCfg.enabled && !obdOwnsReceiver(behindObd, rootLayers.rust) ? watchCfg.webhooks : { ...watchCfg.webhooks, enabled: false }, {
    invalidate: (repo, numbers) => {
      ghBulk.invalidate(repo, numbers.length ? numbers : undefined);
      contextStore.invalidate(repo, numbers.length ? numbers : undefined);
    },
    expireList: () => handler.expireList("prs"),
    relevant: (repo) => isRelevant(repo, new Set(readPrList("prs").rows.map((r) => r.repo.toLowerCase())), watchCfg.enabled ? loadRootLayers().githubOrgs : []),
    wake: wakeWatch,
    log,
  });

  const boundInode = inodeOf(sock);
  const hold = holdTracker(() => serverHold({ pidInFile: readServerPid(stem), pid: process.pid, socketInode: inodeOf(sock), boundInode }));
  log(`serving on ${sock}`);

  front();

  const stopGuiWatch = startGuiWatch(metaDir(), (key) => handler.publish(key), log);

  // a hung server answers nothing and cannot notice: a watchdog thread kills it and starts a replacement
  const stopWatchdog = startWatchdog({ stopMarker: stoppingFile(), restart: ["sh", "-c", 'sleep 1; exec "$@"', "sh", ...selfCommand(), "serve"] });

  async function shutdown() {
    if (exiting) return;
    exiting = true;
    handler.drain();

    // finish what runs, then go: the next client call starts the new version; an export cut short would leave its temporary file
    while (handler.busy() || exporter.busy) await Bun.sleep(100);
    stopWatchdog();
    stopGuiWatch();

    // nothing the machine-pressure loop stopped stays stopped
    try {
      resumeAll();
    } catch {
      // the watchdog sh it started resumes them in the end
    }

    handler.closeStreams();
    await webhooks?.stop();
    await server.stop();

    releaseServerFiles({ sock, pidFile: pid, boundInode, pid: process.pid });

    process.exit(0);
  }

  process.on("SIGTERM", () => void shutdown());
  process.on("SIGINT", () => void shutdown());
  // sidebars ask `GET /sweep` and skip their own, so this is the one sweep; `claimSweep` keeps it to one per MERGE_SWEEP_MS
  setInterval(
    () =>
      sweepTick({
        exiting: () => exiting,
        workerFileGone,
        hold,
        shutdown: () => void shutdown(),
        tick: () => void sweeper.tick(),
        log,
      }),
    SWEEP_TICK_MS,
  );
  // usage, reclaim, reap and priority share one beat: each tick starts one child that runs the passes now due,
  // so they read one process list. A child still running is skipped over, never stacked.
  const lastPass: Partial<Record<PassName, number>> = {};
  let passTickRunning = false;
  setInterval(() => {
    if (exiting) return;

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

  if (liveExport) {
    setInterval(() => {
      // obd runs the export while its marker names it; a dead or stale marker hands it back
      if (!exiting && !readOwnedPasses(metaDir(), pidAlive).has("export")) {
        void exporter.tick();
      }
    }, EXPORT_TICK_MS);
  }

  setInterval(() => {
    if (handler.idleForMs() >= IDLE_EXIT_MS && !handler.busy()) void shutdown();
  }, 30_000);
  await new Promise<void>(() => undefined);
}
