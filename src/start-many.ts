import { availableParallelism } from "node:os";
import { readQueue } from "./check-queue";
import { getRepo } from "./config";
import { removeWorkspace } from "./commands";
import { barePath, NAME_RE, selfCommand } from "./paths";
import { providerFor } from "./pm";
import { readPressureState } from "./pressure-state";
import { readState } from "./state";
import { committedConfig } from "./committed-config";
import { fail, spawnCwd } from "./util";

/**
 * `overbridge start <repo> --many <id>...`: one `overbridge start` per item, in parallel up to a cap that follows the
 * machine-pressure state, one table of outcomes, and no half-made workspace left by a failure. Pure scheduling over
 * injected deps: the real ones spawn `overbridge start` children and read `<meta>/pressure.json`.
 */

/** What the machine-pressure loop says, as far as `start --many` cares. The loop itself is not imported. */
export interface PressureView {
  /** Highest rung of the current episode: 0 none, 1 deprioritised, 2 stopped, 3 killed. */
  level: number;
  /** Passes in a row over a limit. */
  hot: number;
  /** Workspaces the loop has stopped. */
  asleep: number;
}

/** The rungs of the pressure loop's ladder, as `PressureView.level` carries them. */
export const PressureLevel = { None: 0, Deprioritised: 1, Stopped: 2, Killed: 3 } as const;

export const calmPressure = (): PressureView => ({ level: 0, hot: 0, asleep: 0 });

/** How many starts may run at once: `max` when calm, one while the machine is hot, none (wait) once the loop stopped or killed something. */
export function capFor(max: number, p: PressureView): number {
  if (p.level >= PressureLevel.Stopped || p.asleep > 0) return 0;

  if (p.level >= PressureLevel.Deprioritised || p.hot > 0) return Math.min(1, max);

  return max;
}

export const OutcomeStatus = { Started: "started", Failed: "failed", Skipped: "skipped" } as const;

export type OutcomeStatus = (typeof OutcomeStatus)[keyof typeof OutcomeStatus];

export interface Outcome {
  id: string;
  status: OutcomeStatus;
  /** The workspace `start` printed, when it started. */
  workspace?: string;
  /** Why it failed or was skipped; for a refused claim, the line naming the workspace that holds it. */
  detail?: string;
  /** A workspace the failed start left behind and cleanup removed. */
  cleaned?: string;
}

export interface StartResult {
  code: number;
  stdout: string;
  stderr: string;
}

export interface ManyDeps {
  /** Run `start` for one id. Never throws: a crash is a non-zero result. */
  startOne: (id: string) => Promise<StartResult>;
  pressure: () => PressureView;
  /** The workspace `start` would name for `id`; undefined when it cannot be known. */
  nameOf: (id: string) => string | undefined;
  /** Workspace names that exist now. */
  workspaces: () => ReadonlySet<string>;
  /** Remove a half-made workspace. */
  remove: (name: string) => void;
  sleep: (ms: number) => Promise<void>;
  now: () => number;
  /** Checks waiting for a turn in the check queue now. Unset: the queue is not looked at. */
  queueWaiting?: () => number;
}

export interface ManyOptions {
  /** Hard cap on parallel starts. */
  max: number;
  /** How long to wait for the pressure to clear before the rest are skipped. */
  waitMs: number;
  pollMs?: number;
  /** Least time between two launches, so a batch does not queue every new agent's first checks at once; 0 launches back to back. */
  staggerMs?: number;
  /** Hold a launch while more than this many checks wait in the check queue; 0 or unset never holds. The hold ends after `waitMs`, so a stuck queue slows a batch but never skips it. */
  maxQueueWaiting?: number;
}

/** Checks that may wait in the queue before `start --many` holds its next launch: each new agent adds checks, so a deep queue only gets deeper. */
export const DEFAULT_MAX_QUEUE_WAITING = 6;

/** The line that names the claim a refusal came from, else the last line of the output. */
export function failureDetail(r: StartResult): string {
  const lines = `${r.stderr}\n${r.stdout}`.split("\n").map((l) => l.trim()).filter(Boolean);
  const claim = lines.find((l) => /claimed by workspace|already exists on origin|not found in/.test(l));

  return (claim ?? lines.at(-1) ?? `exit ${r.code}`).replace(/^(error|overbridge): ?/i, "");
}

export function parseIds(ids: readonly string[]): string[] {
  if (!ids.length) fail("--many needs at least one item id");
  const dup = ids.find((id, i) => ids.indexOf(id) !== i);

  if (dup) fail(`${dup} is listed twice in --many`);

  return [...ids];
}

/**
 * Start every id, at most `capFor` at a time (re-read before each launch, so a machine that turns hot slows the rest
 * and one that is stopped or killed something holds them for `waitMs`, after which they are skipped). A failure
 * never stops the others; the workspace it may have left half-made, if it did not exist before, is removed.
 */
export async function startMany(ids: readonly string[], deps: ManyDeps, o: ManyOptions): Promise<Outcome[]> {
  const before = new Set(deps.workspaces());
  const out: Outcome[] = ids.map((id) => ({ id, status: OutcomeStatus.Skipped }));
  const running = new Set<Promise<void>>();
  const poll = o.pollMs ?? 1000;
  let next = 0;
  let waitedFrom: number | undefined;
  let lastLaunchMs: number | undefined;
  const staggerMs = o.staggerMs ?? 0;
  const maxWaiting = o.maxQueueWaiting ?? 0;
  let queueHeldFrom: number | undefined;

  const launch = (i: number) => {
    const id = ids[i]!;

    const p = deps
      .startOne(id)
      .catch((e): StartResult => ({ code: 1, stdout: "", stderr: e instanceof Error ? e.message : String(e) }))
      .then((r) => {
        try {
          out[i] = settle(id, r, before, deps);
        } catch (e) {
          // an unreadable state file must cost this row, not the whole batch's outcomes
          out[i] = { id, status: OutcomeStatus.Failed, detail: e instanceof Error ? e.message : String(e) };
        }
      })
      .finally(() => running.delete(p));

    running.add(p);
  };

  while (next < ids.length) {
    const cap = Math.min(o.max, capFor(o.max, deps.pressure()));

    if (running.size < cap) {
      waitedFrom = undefined;
      const gapLeftMs = lastLaunchMs === undefined ? 0 : lastLaunchMs + staggerMs - deps.now();

      // the gap only spaces launches out: it is not a pressure wait, and the first start never pays it
      if (gapLeftMs > 0) {
        await deps.sleep(Math.min(gapLeftMs, poll));
        continue;
      }

      // a deep check queue holds the next launch (never the first), up to waitMs, then the batch goes on: this is courtesy, not a gate
      if (maxWaiting > 0 && lastLaunchMs !== undefined && deps.queueWaiting) {
        const waiting = deps.queueWaiting();

        queueHeldFrom ??= deps.now();

        if (waiting > maxWaiting && deps.now() - queueHeldFrom < o.waitMs) {
          await deps.sleep(poll);
          continue;
        }
      }

      queueHeldFrom = undefined;
      lastLaunchMs = deps.now();
      launch(next++);
      continue;
    }

    if (running.size > 0) {
      await Promise.race([...running, deps.sleep(poll)]);
      continue;
    }

    // nothing running and the machine says wait
    waitedFrom ??= deps.now();

    if (deps.now() - waitedFrom >= o.waitMs) {
      for (let i = next; i < ids.length; i++) out[i] = { id: ids[i]!, status: OutcomeStatus.Skipped, detail: "machine under pressure; not started" };
      break;
    }

    await deps.sleep(poll);
  }

  await Promise.all(running);

  return out;
}

function settle(id: string, r: StartResult, before: ReadonlySet<string>, deps: ManyDeps): Outcome {
  if (r.code === 0) {
    const workspace = r.stdout.split("\n").map((l) => l.trim()).filter(Boolean).at(-1);

    const started: Outcome = { id, status: OutcomeStatus.Started };

    if (workspace) started.workspace = workspace;

    return started;
  }

  const outcome: Outcome = { id, status: OutcomeStatus.Failed, detail: failureDetail(r) };
  const name = deps.nameOf(id);

  // a start that died after creating its workspace (a killed child) must not leave it; one that existed before is not ours
  if (name && !before.has(name) && deps.workspaces().has(name)) {
    try {
      deps.remove(name);
      outcome.cleaned = name;
    } catch (e) {
      outcome.detail += `; could not remove half-made ${name}: ${e instanceof Error ? e.message : String(e)}`;
    }
  }

  return outcome;
}

/** The one table `start --many` prints. */
export function renderOutcomes(rows: readonly Outcome[]): string {
  const w = Math.max(2, ...rows.map((r) => r.id.length));

  const lines = rows.map((r) => {
    const what = r.status === OutcomeStatus.Started ? `started ${r.workspace ?? ""}`.trim() : `${r.status}: ${r.detail ?? ""}${r.cleaned ? ` (removed half-made ${r.cleaned})` : ""}`;

    return `${r.id.padEnd(w)}  ${what}`;
  });

  const n = (s: OutcomeStatus) => rows.filter((r) => r.status === s).length;

  return [...lines, `${n(OutcomeStatus.Started)} started, ${n(OutcomeStatus.Failed)} failed, ${n(OutcomeStatus.Skipped)} skipped`].join("\n");
}

/** The pressure loop's state file as a `PressureView`; a missing or unreadable one is calm. */
export function pressureFromState(): PressureView {
  const s = readPressureState();

  return { level: s.level, hot: s.hot, asleep: s.asleep.length };
}

const START_TIMEOUT_MS = 10 * 60_000;

/** Seconds between two launches of `start --many` unless `--stagger-seconds` says otherwise. */
export const DEFAULT_STAGGER_SECONDS = 10;

/** Parallel starts: the CPUs left over for `overbridge start`, at most 4. */
export const defaultMax = () => Math.max(1, Math.min(4, Math.floor(availableParallelism() / 2)));

/** The real deps: each start is its own `overbridge start` child, so the state lock and git do the serialising. */
export function realManyDeps(repo: string, extra: string[], provider = () => providerFor(committedConfig(getRepo(repo)).projectManagement ?? fail(`${repo}: no project-management`), barePath(repo))): ManyDeps {
  let p: ReturnType<typeof providerFor> | undefined;

  const nameOf = (id: string) => {
    try {
      p ??= provider();
      const n = p.workspaceName(id, repo);

      return NAME_RE.test(n) ? n : undefined;
    } catch {
      return undefined;
    }
  };

  return {
    async startOne(id) {
      const child = Bun.spawn({ cmd: [...selfCommand(), "start", repo, id, ...extra], cwd: spawnCwd(), stdin: "ignore", stdout: "pipe", stderr: "pipe" });
      // a child that hangs would hold the whole batch
      const timer = setTimeout(() => child.kill(), START_TIMEOUT_MS);
      const [stdout, stderr, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
      clearTimeout(timer);

      return { code, stdout, stderr: code === 0 ? stderr : `${stderr}\nstart did not finish in ${START_TIMEOUT_MS / 60_000} minutes or was killed`.trim() };
    },
    pressure: pressureFromState,
    queueWaiting: () => readQueue().waiting.length,
    nameOf,
    workspaces: () => new Set(Object.keys(readState().workspaces)),
    // not forced: a half-made workspace has nothing to lose, and one with work in it is left and reported
    remove: (name) => removeWorkspace(name, false),
    sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
    now: () => Date.now(),
  };
}
