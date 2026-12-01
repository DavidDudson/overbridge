import { appendFileSync, existsSync } from "node:fs";
import { join } from "node:path";
import { type MuxHost, ancestry, byPidOf, orphanProcs, strayHosts } from "./proc-tree";
import { type Mux, MuxKind } from "./mux";
import { liveFromLog, type LiveSession, liveSessionOf, muxOf } from "./live-session";
import { metaDir, root, selfCommand, sessionName } from "./paths";
import { listProcInfo, pidAlive, type ProcInfo } from "./proc";
import { tryReadState } from "./state";
import { loadRootLayers } from "./project-config";
import { spawnCwd } from "./util";

/** How often the server runs a reap pass. */
export const REAP_PASS_MS = 60_000;

/** How long a process gets to exit on SIGTERM before SIGKILL. */
const TERM_GRACE_MS = 3_000;

/** What one pass found and stopped. */
export interface ReapReport {
  hosts: MuxHost[];
  orphans: { ws: string; pids: number[] }[];
}

export interface ReapDeps {
  procs: () => ProcInfo[] | undefined;
  root: string;
  /** The live session, or undefined when none was ever launched: stray sessions are then left alone. */
  live: () => LiveSession | undefined;
  /** Every workspace state lists; undefined when state cannot be read, which leaves orphans alone. */
  known: () => ReadonlySet<string> | undefined;
  folderExists: (ws: string) => boolean;
  /** Ends a stray session: tmux by `kill-session` (one server holds every session), zellij by its server pid. */
  stopHost: (host: MuxHost) => void;
  kill: (pids: readonly number[]) => void;
  self: number;
  dryRun: boolean;
}

/** One pass: end stray sessions and kill processes left by gone workspaces. */
export function reap(deps: ReapDeps): ReapReport | undefined {
  const procs = deps.procs();

  if (!procs) {
    return undefined;
  }

  const keep = new Set(ancestry(byPidOf(procs), deps.self).map((p) => p.pid));
  const live = deps.live();
  const hosts = live ? strayHosts({ procs, root: deps.root, session: live.session, liveKind: live.kind, liveReachable: live.reachable, isLiveExe: live.isLiveExe }).filter((h) => !keep.has(h.pid)) : [];
  const known = deps.known();
  const orphans = known ? orphanProcs({ procs, root: deps.root, known, folderExists: deps.folderExists, keep }) : [];

  if (!deps.dryRun) {
    hosts.forEach(deps.stopHost);
    deps.kill(orphans.flatMap((o) => o.pids));
  }

  return { hosts, orphans };
}

/** SIGTERM, then SIGKILL whatever is left after the grace. */
export function terminate(pids: readonly number[], graceMs = TERM_GRACE_MS) {
  const signal = (pid: number, sig: NodeJS.Signals) => {
    try {
      process.kill(pid, sig);
    } catch {
      // gone already, or not ours
    }
  };

  pids.forEach((pid) => signal(pid, "SIGTERM"));
  const end = Date.now() + graceMs;

  while (Date.now() < end && pids.some(pidAlive)) {
    Bun.sleepSync(100);
  }

  pids.filter(pidAlive).forEach((pid) => signal(pid, "SIGKILL"));
}

<<<<<<< HEAD
||||||| parent of 7e2d94e (feat(perf): add an htop-style process view)
/** zellij lists an exited session it can resurrect too; only one without `EXITED` has a server its CLI reaches. */
function zellijRunning(name: string): boolean {
  const r = Bun.spawnSync({ cmd: ["zellij", "list-sessions", "--no-formatting"], cwd: spawnCwd(), stdout: "pipe", stderr: "ignore" });

  return r.stdout
    .toString()
    .split("\n")
    .some((l) => l.split(" ")[0] === name && !l.includes("EXITED"));
}

const muxOf = (kind: MuxKind): Mux => (kind === MuxKind.Tmux ? tmuxMux() : zellijMux());

const launchLog = () => join(metaDir(), "launch.log");

function liveFromLog(): ReturnType<ReapDeps["live"]> {
  try {
    const launch = lastLaunch(readFileSync(launchLog(), "utf8"));

    return launch && { ...launch, reachable: launch.kind === MuxKind.Zellij ? zellijRunning(launch.session) : muxOf(launch.kind).sessionExists(launch.session) };
  } catch {
    return undefined;
  }
}

=======
/** zellij lists an exited session it can resurrect too; only one without `EXITED` has a server its CLI reaches. */
function zellijRunning(name: string): boolean {
  const r = Bun.spawnSync({ cmd: ["zellij", "list-sessions", "--no-formatting"], cwd: spawnCwd(), stdout: "pipe", stderr: "ignore" });

  return r.stdout
    .toString()
    .split("\n")
    .some((l) => l.split(" ")[0] === name && !l.includes("EXITED"));
}

const muxOf = (kind: MuxKind): Mux => (kind === MuxKind.Tmux ? tmuxMux() : zellijMux());

const launchLog = () => join(metaDir(), "launch.log");

/** The live session from `launch.log`, and whether its multiplexer reaches it; undefined when none was launched. */
export function liveFromLog(): ReturnType<ReapDeps["live"]> {
  try {
    const launch = lastLaunch(readFileSync(launchLog(), "utf8"));

    return launch && { ...launch, reachable: launch.kind === MuxKind.Zellij ? zellijRunning(launch.session) : muxOf(launch.kind).sessionExists(launch.session) };
  } catch {
    return undefined;
  }
}

>>>>>>> 7e2d94e (feat(perf): add an htop-style process view)
export function defaultReapDeps(o: { dryRun?: boolean; live?: ReapDeps["live"] } = {}): ReapDeps {
  const rootDir = root();

  return {
    procs: () => listProcInfo(),
    root: rootDir,
    live: o.live ?? liveFromLog,
    known: () => {
      const read = tryReadState();

      return read.fault ? undefined : new Set(Object.keys(read.state.workspaces));
    },
    folderExists: (ws) => existsSync(join(rootDir, ws)),
    stopHost: (host) => (host.kind === MuxKind.Tmux && host.session ? muxOf(MuxKind.Tmux).killSession(host.session) : terminate([host.pid])),
    kill: (pids) => terminate(pids),
    self: process.pid,
    dryRun: o.dryRun ?? false,
  };
}

/** One line per thing a pass stopped, in `reap.log`, so a process that vanished shows who ended it. */
function record(report: ReapReport) {
  const lines = [
    ...report.hosts.map((h) => `stray ${h.kind} session ${h.session ?? "?"} pid=${h.pid}`),
    ...report.orphans.map((o) => `gone workspace ${o.ws} pids=${o.pids.join(",")}`),
  ];

  try {
    lines.forEach((l) => appendFileSync(join(metaDir(), "reap.log"), `${new Date().toISOString()} ${l}\n`));
  } catch {
    // diagnostics only
  }
}

export function formatReap(report: ReapReport, dryRun: boolean): string {
  const verb = dryRun ? "would stop" : "stopped";

  const lines = [
    ...report.hosts.map((h) => `${verb} stray ${h.kind} session ${h.session ?? "?"} (server pid ${h.pid})`),
    ...report.orphans.map((o) => `${verb} ${o.pids.length} process${o.pids.length === 1 ? "" : "es"} of gone workspace ${o.ws} (${o.pids.join(", ")})`),
  ];

  return lines.length ? lines.join("\n") : "nothing to reap";
}

/** `overbridge reap [--dry-run]`: end stray sessions and kill processes of gone workspaces. */
export function reapCommand(args: readonly string[]): number {
  const unknown = args.filter((a) => a !== "--dry-run");

  // this command kills processes, so a typo or --help must not run it
  if (unknown.length) {
    console.error(`overbridge reap: unknown argument ${unknown.join(" ")}. Usage: overbridge reap [--dry-run]`);

    return 2;
  }

  const dryRun = args.includes("--dry-run");

  if (!dryRun && !loadRootLayers().reap) {
    console.log("reap is off (reap: false in the root config.yml)");

    return 0;
  }

  const report = reap(defaultReapDeps({ dryRun }));

  if (!report) {
    throw new Error("overbridge reap: could not list processes (ps failed or timed out); nothing was stopped");
  }

  if (!dryRun) {
    record(report);
  }

  console.log(formatReap(report, dryRun));

  return 0;
}

/** Run a pass in a detached child, so its `ps` and kills never hold up the server. Resolves to its exit code. */
export async function startReapPass(): Promise<number> {
  const proc = Bun.spawn({ cmd: [...selfCommand(), "reap"], cwd: spawnCwd(), stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });

  return proc.exited;
}

/** Stop the stray sessions `overbridge up` would leave beside the one it starts, for `liveKind`. */
export function reapForUp(mux: Mux, session = sessionName()) {
  if (!loadRootLayers().reap) {
    return;
  }

  const live = liveSessionOf(mux, session);
  const report = reap(defaultReapDeps({ live: () => live }));

  if (report && (report.hosts.length || report.orphans.length)) {
    record(report);
    console.log(formatReap(report, false));
  }
}
