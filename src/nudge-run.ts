import { isIceboxed, isRemoving, type State, type WorkspaceState } from "./state";
import { isOrchestrationTab } from "./orchestration";
import type { AgentState } from "./agent-state";
import type { MainBreak, MainRole, NudgeLayer, NudgeRecord } from "./nudge";
import { draftHoldOf, mainBreakOf } from "./ci-hold";
import { decideNudge, duplicatesOf, type Holder, needHash, needsOf, nudgeMessage, recordSent, routeMainFix, withoutMainOnly } from "./nudge";
import type { PrRow } from "./pr-rows";
import type { WatchConfig } from "./project-config";
import type { StackLayer } from "./stack";
import { errorMessage } from "./util";
import { findWatchKey, isPaused, isResting, matchWatchKey, watchKey } from "./watch";

/** What the nudge reads and does; part of `WatchDeps`, optional there so a tick without them nudges no one. */
export interface NudgeDeps {
  state: () => State;
  agent: (ws: string) => { state: AgentState | undefined };
  slug: (repo: string) => string | undefined;
  now: () => number;
  update: (fn: (s: State) => void) => void;
  log: (line: string) => void;
  /** The layers of the stack `branch` is in, bottom to top; undefined when it is in none. */
  stackLayers?: (repo: string, branch: string) => StackLayer[] | undefined;
  /** The failing checks on each repo's default branch, by `owner/name`; a repo it cannot read is absent. */
  mainRed?: (slugs: string[]) => Map<string, MainBreak>;
  /** Type `prompt` into the live agent of `ws`; throws when it cannot. Never reopens a tab or recreates a workspace. */
  nudge?: (ws: string, prompt: string) => void;
  /** Thaw an iceboxed workspace. */
  thaw?: (ws: string) => void;
}

/** What a tick's nudges did. */
export interface NudgeReport {
  nudged: { key: string; ws: string; prompt: string; outcome: string }[];
  /** Units whose same need-set was sent `nudge-max` times: not nagged again, flagged in @prs. */
  stuck: { key: string; ws: string; needs: string }[];
  thawed: string[];
  /** Workspaces that duplicate another one's PRs, with the one they duplicate. */
  duplicates: { ws: string; of: string }[];
}

export const emptyNudgeReport = (): NudgeReport => ({ nudged: [], stuck: [], thawed: [], duplicates: [] });

/** A workspace's PRs in one repo (a stack, bottom to top, or its one PR). */
interface Unit {
  ws: string;
  w: WorkspaceState;
  slug: string;
  prs: number[];
  key: string;
}

/** The `State.nudges` key of a workspace's PRs in one repo. */
export const nudgeKey = (ws: string, slug: string, bottom: number): string => `${ws}:${watchKey(slug, bottom)}`;

const sameSlug = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

/** Every claim of every workspace the watch may talk to, as a unit; stack layers widen it, bottom to top. */
function unitsOf(deps: NudgeDeps, state: State): Unit[] {
  return Object.entries(state.workspaces).flatMap(([ws, w]) => {
    if (w.review || isOrchestrationTab(ws) || isRemoving(w)) return [];

    return Object.entries(w.repos).flatMap(([repo, c]) => {
      const slug = deps.slug(repo);

      if (!slug || (!c.branch && c.pr === undefined)) return [];
      const layers = c.branch ? deps.stackLayers?.(repo, c.branch) : undefined;
      const prs = layers?.length ? layers.flatMap((l) => (l.pr !== undefined ? [l.pr] : [])) : c.pr !== undefined ? [c.pr] : [];

      return prs.length ? [{ ws, w, slug, prs, key: nudgeKey(ws, slug, prs[0]!) }] : [];
    });
  });
}

/** Units no other workspace's PRs cover: a duplicate holder is reported, never nudged. */
function dedupe(deps: NudgeDeps, state: State, units: Unit[], report: NudgeReport): Unit[] {
  const dropped = new Set<Unit>();

  for (const slug of new Set(units.map((u) => u.slug.toLowerCase()))) {
    const mine = units.filter((u) => u.slug.toLowerCase() === slug);

    const holders: Holder[] = mine.map((u) => ({
      ws: u.ws,
      prs: new Set(u.prs),
      idle: isResting(deps.agent(u.ws).state),
      watched: Object.values(state.watching ?? {}).some((e) => e.ws === u.ws && sameSlug(e.slug, u.slug) && u.prs.includes(e.pr)),
    }));

    // one holder per workspace and repo: the same workspace holding two units of one repo is not a duplicate of itself
    for (const [ws, of] of duplicatesOf(holders)) {
      mine.filter((u) => u.ws === ws).forEach((u) => dropped.add(u));
      report.duplicates.push({ ws, of });
    }
  }

  return units.filter((u) => !dropped.has(u));
}

/** Whether the watch may act on this PR: not paused from @prs, not stopped with `watch rm`. */
function nudgeable(state: State, slug: string, pr: number): boolean {
  const key = findWatchKey(state.watching, slug, pr);
  const entry = key ? state.watching?.[key] : undefined;

  return !(entry && isPaused(entry)) && !matchWatchKey(state.unwatched ?? [], slug, pr);
}

const rowOf = (rows: readonly PrRow[], slug: string, pr: number) => rows.find((r) => !r.merged && r.number === pr && sameSlug(r.repo, slug));

/** The newest `firedAt` among the watch entries of `unit`'s PRs (ms). */
const lastFiredMs = (state: State, unit: Unit): number =>
  Math.max(0, ...unit.prs.map((pr) => findWatchKey(state.watching, unit.slug, pr)).flatMap((k) => (k && state.watching?.[k]?.firedAt ? [Date.parse(state.watching[k]!.firedAt!)] : [])));

/** A layer with the failing checks of its PR, which `withoutMainOnly` reads. */
type PlannedLayer = NudgeLayer & { failing: string[] };

interface Planned {
  unit: Unit;
  layers: PlannedLayer[];
  /** Failing checks of the unit's PRs that are also red on the default branch. */
  shared: string[];
}

/**
 * Nudge each idle workspace whose PRs have needs: one message per workspace and repo, listing every layer of a stack bottom
 * to top. A busy, iceboxed, departing or just-woken workspace, a paused or opted-out PR and a need-set sent lately are left alone.
 * `sent` are the workspaces a trigger already messaged this tick.
 */
export function nudgeTick(deps: NudgeDeps, read: { rows: readonly PrRow[] }, config: WatchConfig, report: NudgeReport, sent: ReadonlySet<string>, tickRed?: Map<string, MainBreak>): void {
  if (!config.nudge || !deps.nudge) return;

  const state = deps.state();
  const now = deps.now();
  const nowIso = new Date(now).toISOString();
  const units = dedupe(deps, state, unitsOf(deps, state), report);

  const layersOf = (u: Unit) => u.prs.flatMap((pr) => (nudgeable(state, u.slug, pr) ? [{ pr, row: rowOf(read.rows, u.slug, pr) }] : [])).flatMap((l) => (l.row ? [{ pr: l.pr, row: l.row }] : []));
  const failingSlugs = [...new Set(units.filter((u) => layersOf(u).some((l) => l.row.ci === "failure" && l.row.failing?.length)).map((u) => u.slug))];
  const red = tickRed ?? (failingSlugs.length ? (deps.mainRed?.(failingSlugs) ?? new Map<string, MainBreak>()) : new Map<string, MainBreak>());
  const mainOf = (slug: string) => mainBreakOf(red, slug);

  const planned: Planned[] = units.map((unit) => {
    const main = mainOf(unit.slug);
    const reds = new Set(main?.failing ?? []);
    const layers = layersOf(unit).map((l) => ({ pr: l.pr, url: l.row.url, row: l.row }));
    const shared = [...new Set(layers.flatMap((l) => (l.row.failing ?? []).filter((f) => reds.has(f))))].toSorted();

    return { unit, shared, layers: layers.map((l) => ({ pr: l.pr, url: l.url, needs: needsOf(l.row, main, draftHoldOf(l.row, now, config.draftHoldHours)), failing: l.row.failing ?? [] })) };
  });

  // one workspace per repo fixes a break on the default branch; the others leave it
  const fixers = new Map<string, string>();
  const mainFix: Record<string, string> = {};

  for (const slug of red.keys()) {
    const candidates = planned.flatMap((p) => (sameSlug(p.unit.slug, slug) && p.shared.length ? [{ ws: p.unit.ws, pr: Math.min(...p.unit.prs) }] : []));
    const prior = Object.entries(state.mainFix ?? {}).find(([s]) => sameSlug(s, slug))?.[1];
    const fixer = candidates.length ? routeMainFix(candidates, prior) : undefined;

    if (fixer) {
      fixers.set(slug.toLowerCase(), fixer);
      mainFix[slug] = fixer;
    }
  }

  if (JSON.stringify(mainFix) !== JSON.stringify(state.mainFix ?? {}) && (failingSlugs.length || Object.keys(state.mainFix ?? {}).length)) {
    deps.update((s) => {
      if (Object.keys(mainFix).length) s.mainFix = mainFix;
      else delete s.mainFix;
    });
  }

  const live = new Set<string>();

  for (const p of planned) {
    live.add(p.unit.key);
    nudgeUnit(deps, state, p, { red, fixers, config, report, sent, now, nowIso });
  }

  // a unit that no longer exists leaves no record behind
  const gone = Object.keys(state.nudges ?? {}).filter((k) => !live.has(k));

  if (gone.length) {
    deps.update((s) => {
      for (const k of gone) delete s.nudges?.[k];
    });
  }
}

interface Ctx {
  red: Map<string, MainBreak>;
  fixers: Map<string, string>;
  config: WatchConfig;
  report: NudgeReport;
  sent: ReadonlySet<string>;
  now: number;
  nowIso: string;
}

function nudgeUnit(deps: NudgeDeps, state: State, p: Planned, ctx: Ctx): void {
  const { unit } = p;
  const fixer = ctx.fixers.get(unit.slug.toLowerCase());
  const main = [...ctx.red].find(([s]) => sameSlug(s, unit.slug))?.[1];

  // the checks only the default branch broke are not this PR's to fix, unless this is the workspace routed to fix it
  const layers: PlannedLayer[] = p.layers.map((l) => (fixer === unit.ws ? l : { ...l, needs: withoutMainOnly(l.needs, l, main) }));

  const hash = needHash(layers);
  const needy = layers.filter((l) => l.needs.length);
  const rec = state.nudges?.[unit.key];

  if (!needy.length) {
    if (rec) deps.update((s) => void delete s.nudges?.[unit.key]);

    return;
  }

  if (isIceboxed(unit.w)) {
    if (ctx.config.nudgeThaw && deps.thaw && !ctx.report.thawed.includes(unit.ws)) {
      try {
        deps.thaw(unit.ws);
        ctx.report.thawed.push(unit.ws);
        deps.log(`${unit.key}: thawed ${unit.ws} to nudge it next tick`);
      } catch (e) {
        deps.log(`${unit.key}: could not thaw ${unit.ws}: ${errorMessage(e)}`);
      }
    }

    return;
  }

  // never a busy agent, one a trigger just messaged, or one woken lately
  if (ctx.sent.has(unit.ws) || !isResting(deps.agent(unit.ws).state) || ctx.now - lastFiredMs(state, unit) < ctx.config.nudgeCooldownMinutes * 60_000) return;

  const decision = decideNudge(rec, hash, ctx.now, { cooldownMinutes: ctx.config.nudgeCooldownMinutes, maxNudges: ctx.config.nudgeMax });
  const prs = unit.prs.map((pr) => watchKey(unit.slug, pr));

  if (decision.act === "hold") return;

  if (decision.act === "flag") {
    ctx.report.stuck.push({ key: unit.key, ws: unit.ws, needs: needy.flatMap((l) => l.needs.map((n) => n.text)).join("; ") });

    if (!rec?.flagged) {
      deps.update((s) => {
        const current = s.nudges?.[unit.key];

        if (current) s.nudges = { ...s.nudges, [unit.key]: { ...current, flagged: ctx.nowIso, prs } };
      });
      deps.log(`${unit.key}: still needs the same after ${rec?.count} nudges; flagged in @prs, not nudged again`);
    }

    return;
  }

  const role = mainRole(unit.ws, fixer, p.shared, main);
  const prompt = nudgeMessage(layers, role);
  let outcome: string;

  try {
    deps.nudge!(unit.ws, prompt);
    outcome = `nudged ${unit.ws} (${needy.length} PR${needy.length === 1 ? "" : "s"} with needs)`;
    deps.update((s) => {
      s.nudges = { ...s.nudges, [unit.key]: { ...recordSent(rec, hash, ctx.nowIso), prs } };
    });
  } catch (e) {
    outcome = `failed: ${errorMessage(e)}; retrying after ${ctx.config.nudgeCooldownMinutes}m`;
    deps.update((s) => {
      const failed: NudgeRecord = { hash: rec?.hash ?? hash, at: rec?.at ?? ctx.nowIso, count: rec?.count ?? 0, prs, failedAt: ctx.nowIso };

      if (rec?.flagged) failed.flagged = rec.flagged;
      s.nudges = { ...s.nudges, [unit.key]: failed };
    });
  }

  deps.log(`${unit.key}: ${outcome}`);
  ctx.report.nudged.push({ key: unit.key, ws: unit.ws, prompt, outcome });
}

function mainRole(ws: string, fixer: string | undefined, shared: readonly string[], main: MainBreak | undefined): MainRole | undefined {
  if (!fixer || !main || !shared.length) return undefined;

  return fixer === ws ? { role: "fixer", checks: shared, branch: main.branch } : { role: "other", fixer, checks: shared, branch: main.branch };
}
