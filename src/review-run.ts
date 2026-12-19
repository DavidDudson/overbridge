import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { getRepo } from "./config";
import { defaultBranch } from "./git";
import { currentWorkspace, expandRootDir, metaDir, packageRoot, repoOf } from "./paths";
import { frontmatter } from "./persona-guard";
import { HARNESS_SUBAGENT_CAP } from "./project-config";
import { loadRepoConfig, loadRootLayers } from "./config-read";
import { providerFor } from "./pm/registry";
import { aggregate, type Aggregate, type AggregateInput, type PlanLike } from "./review-aggregate";
import { type PersonaFile, type Plan, PanelSource, planReview, type PlanDeps, type PlanInput } from "./review-plan";
import { localStacks, stackOf } from "./stack";
import { fail, isRecord, isString, run } from "./util";
import { worktreeTree } from "./turn-snapshot";
import { type HistoryStore, historyStore, type ReviewRecord, type ReviewTrigger } from "./history";
import { type ReviewFilter, statsReport, type WsReview } from "./review-metrics";
import { PANEL_LOOKBACK_MS, panelsOf } from "./review-enrich";
import { type OutcomeSets, panelSummary } from "./review-summary";
import type { PriceTable } from "./prices";
import { rootPerf } from "./perf-deps";
import { recordReviewFindings, recordReviewFixed, recordReviewMarked } from "./progress-facts";
import { holdFindings, keptFindings, readHeld, toggled, writeHeld } from "./review-held";
import { dismissReview, postHeld, realGh, reviewTarget, type PostOptions } from "./review-post";
import { readState, ReviewStatus, withState } from "./state";
import { type Disposition, findingsStats, renderFindingsStats, resolve } from "./findings";
import { findingsStore } from "./findings-store";
import { type PanelMeta, panelRecords } from "./findings-panel";
import { findingsToFix, outcomeRecord, type PlanFacts, reviewRecord, runId } from "./review-stats";
import { changedRanges, type CurrentPanel, INFER_MAX_AGE_MS, inferOutcomes, openIds, pendingFindings, previousPanel } from "./review-infer";

/** The real git, `gh`, disk and persona folders for `overbridge review`. */

/** The built-in personas: `persona-*` skills beside `mob-review` in the installed package. */
export function builtInPersonas(root = packageRoot()): PersonaFile[] {
  const dir = join(root, "plugin-review", "skills");

  if (!existsSync(dir)) return [];

  return readdirSync(dir)
    .filter((d) => d.startsWith("persona-") && existsSync(join(dir, d, "SKILL.md")))
    .toSorted()
    .map((d) => ({ name: d.slice("persona-".length), source: PanelSource.Built, path: join(dir, d, "SKILL.md"), front: frontmatter(readFileSync(join(dir, d, "SKILL.md"), "utf8")) }));
}

/** Repo-local personas: `<dir>/<name>/SKILL.md` or `<dir>/<name>.md`. The folder may not exist. */
export function localPersonas(dir: string): PersonaFile[] {
  if (!existsSync(dir)) return [];

  return readdirSync(dir)
    .toSorted()
    .flatMap((entry): PersonaFile[] => personaAt(dir, entry));
}

/** The personas in the root config's `persona-dirs`: only `persona-*` entries, since such a folder may hold other skills. */
export function sharedPersonas(dirs: readonly string[]): PersonaFile[] {
  return dirs.flatMap((dir) =>
    existsSync(dir)
      ? readdirSync(dir)
          .filter((e) => e.startsWith("persona-"))
          .toSorted()
          .flatMap((entry) => personaAt(dir, entry))
      : [],
  );
}

function personaAt(dir: string, entry: string): PersonaFile[] {
  const file = entry.endsWith(".md") ? join(dir, entry) : join(dir, entry, "SKILL.md");

  if (!existsSync(file)) {
    return [];
  }

  const name = entry.endsWith(".md") ? entry.slice(0, -".md".length) : entry;

  return [{ name: name.replace(/^persona-/, ""), source: PanelSource.Local, path: file, front: frontmatter(readFileSync(file, "utf8")) }];
}

const reviewedFile = () => join(metaDir(), "review", `${currentWorkspace() ?? "none"}.json`);

/** The trees marked reviewed, by worktree directory. */
function readReviewed(): Record<string, string> {
  try {
    const parsed: unknown = JSON.parse(readFileSync(reviewedFile(), "utf8"));

    return isRecord(parsed) ? Object.fromEntries(Object.entries(parsed).flatMap(([k, v]): [string, string][] => (isString(v) ? [[k, v]] : []))) : {};
  } catch {
    return {};
  }
}

/** The repo's worktree root, from the current directory. */
export function repoDir(): string {
  const dir = run(["git", "rev-parse", "--show-toplevel"]).stdout;

  return dir || fail("run overbridge review from inside a repo worktree");
}

/** Marks a folder this tool made, so a later plan knows its `*.json` are its own to clear. */
export const OUT_MARKER = ".overbridge-review";

/** Make or reuse a review folder. A folder with the marker is cleared of `*.json`; any other non-empty folder is refused. */
export function prepareOutDir(d: string): void {
  if (existsSync(d)) {
    const entries = readdirSync(d);

    if (entries.includes(OUT_MARKER)) {
      // a plan for the same commit reuses this folder: persona results from an earlier run must not reach the aggregate
      for (const f of entries) if (f.endsWith(".json")) rmSync(join(d, f));
    } else if (entries.length > 0) {
      fail(`--out ${d} must be empty or a previous review folder (it has no ${OUT_MARKER} marker); refusing to clear its files`);
    }
  }

  mkdirSync(d, { recursive: true, mode: 0o700 });
  writeFileSync(join(d, OUT_MARKER), "", { mode: 0o600 });
}

/** `review plan`: print the plan as JSON. */
export function reviewPlan(base: string | undefined, out: string | undefined, trigger?: ReviewTrigger): Plan {
  const dir = repoDir();
  const repo = repoOf(dir);
  const config = loadRepoConfig(dir);
  const git = (args: string[]) => run(["git", ...args], { cwd: dir });
  const pm = config.projectManagement;

  const deps: PlanDeps = {
    git,
    gh: (args) => run(["gh", ...args], { cwd: dir }),
    write: (file, text) => writeFileSync(file, text, { mode: 0o600 }),
    mkdir: prepareOutDir,
    tmp: process.env.TMPDIR || tmpdir(),
    builtIn: builtInPersonas(),
    local: [...sharedPersonas(loadRootLayers().personaDirs.map((d) => expandRootDir(d))), ...localPersonas(join(dir, config.review.localDir))],
    itemId: () => {
      const branch = git(["rev-parse", "--abbrev-ref", "HEAD"]).stdout;

      return pm ? providerFor(pm, dir).idFromBranch(branch) : undefined;
    },
    stackBelow: (branch) => {
      const layers = (repo ? stackOf(localStacks(repo), branch) : undefined)?.layers ?? [];
      const at = layers.findIndex((l) => l.branch === branch);

      return at > 0 ? layers[at - 1]?.branch : undefined;
    },
    worktreeTree: () => worktreeTree(dir),
    reviewedTree: () => readReviewed()[dir],
  };

  const input: PlanInput = { defaultBranch: repo ? defaultBranch(getRepo(repo)) : "main", review: config.review };

  if (base) input.base = base;

  if (out) input.out = out;

  if (trigger) input.trigger = trigger;
  const gate = loadRootLayers().agentGate;
  input.parallel = Math.min(HARNESS_SUBAGENT_CAP, config.review.maxParallel || (gate.enabled ? gate.maxRunning : HARNESS_SUBAGENT_CAP));
  const plan = planReview(input, deps);
  const ws = currentWorkspace();

  // a plan that finds the tree already reviewed, or nothing to review, ends the run here: record it, apart from the panels that ran
  if (ws && config.review.record && (plan.alreadyReviewed || plan.empty)) {
    appendHistory(ws, reviewRecord(plan, [], { own: plan.own, at: Date.now(), repo, status: plan.alreadyReviewed ? "mark-reused" : "skipped" }));
  }

  return plan;
}

/** Append a review record; a history that cannot be written loses the stats, not the review. */
function appendHistory(ws: string, record: ReviewRecord): void {
  try {
    historyStore().append(ws, record);
  } catch (e) {
    console.error(`overbridge review: could not record the panel in ${ws}'s history (${e instanceof Error ? e.message : String(e)}); review stats will not count it`);
  }
}

/** Keep every finding of the panel, full text included, in the findings store; losing them loses the stats, never the review. */
function recordFindings(ws: string, result: Aggregate, outputs: readonly { file: string; text: string }[], plan: PlanFacts | undefined, repo: string | undefined): void {
  try {
    const meta: PanelMeta = { ws };
    const run = plan?.startedAt === undefined ? undefined : runId(plan.startedAt, plan.scope?.branch, plan.scope?.head);

    if (repo) meta.repo = repo;

    if (plan?.pr?.number !== undefined) meta.pr = plan.pr.number;

    if (plan?.scope?.branch) meta.branch = plan.scope.branch;

    if (run) meta.run = run;
    findingsStore().append(ws, panelRecords(result, outputs, meta, Date.now()));
  } catch (e) {
    console.error(`overbridge review: could not record the findings (${e instanceof Error ? e.message : String(e)}); findings stats will not count this panel`);
  }
}

/** `review aggregate <dir>`: merge the persona outputs in `dir`, with the plan in `dir/plan.json`. */
export function reviewAggregate(dir: string, own: boolean | undefined): Aggregate {
  const read = (name: string) => (existsSync(join(dir, name)) ? readFileSync(join(dir, name), "utf8") : "");
  const planText = read("plan.json");
  const plan: (PlanLike & PlanFacts & { own?: boolean }) | undefined = planText ? JSON.parse(planText) : undefined;
  const skip = new Set(["plan.json", "aggregate.json"]);

  const outputs = readdirSync(dir)
    .filter((f) => f.endsWith(".json") && !skip.has(f))
    .toSorted()
    .map((file) => ({ file, text: read(file), mtimeMs: statSync(join(dir, file)).mtimeMs }));

  const input: AggregateInput = { outputs, copilot: read("copilot.jsonl"), own: own ?? plan?.own ?? false };

  if (plan) input.plan = plan;
  const result = aggregate(input);
  result.summary = panelSummary(result, { dir, own: input.own, copilotBodies: result.copilotBodies });
  writeFileSync(join(dir, "aggregate.json"), `${JSON.stringify(result)}\n`);
  const ws = currentWorkspace();

  if (ws) {
    const top = run(["git", "rev-parse", "--show-toplevel"]).stdout;

    const record = reviewRecord(plan, result.tally, { own: input.own, at: Date.now(), repo: top ? repoOf(top) : undefined });

    // a panel whose outputs did not parse says nothing about the code, so the bar keeps its last review
    if (!result.unparsed.length && record.reviewers.length) {
      recordReviewFindings(ws, findingsToFix(record), record.at);
    }

    // the report is already written
    if (!top || loadRepoConfig(top).review.record) {
      inferPreviousOutcomes(ws, record, top);
      appendHistory(ws, record);
      recordFindings(ws, result, outputs, plan, record.repo);
    }
  }

  return result;
}

const INFERRED_NOTE = "inferred: its lines changed before the next panel on this branch";

function inferPreviousOutcomes(ws: string, current: ReviewRecord, top: string): void {
  if (!top || current.run === undefined || current.tree === undefined) {
    return;
  }

  try {
    const now = Date.now();
    const records = historyStore().read(ws, now - INFER_MAX_AGE_MS);
    const panel: CurrentPanel = { run: current.run, tree: current.tree };

    if (current.repo !== undefined) {
      panel.repo = current.repo;
    }

    if (current.branch !== undefined) {
      panel.branch = current.branch;
    }

    const previous = previousPanel(records, panel, now);
    // a finding this panel still reports open is not resolved, whatever changed around it
    const stillOpen = openIds(current);
    const pending = previous ? pendingFindings(previous, records).filter((p) => !stillOpen.has(p.id)) : [];

    if (!previous?.run || !previous.tree || pending.length === 0) {
      return;
    }

    const diff = run(["git", "diff", "--no-color", "--no-renames", "-U0", previous.tree, current.tree], { cwd: top });

    if (!diff.ok) {
      return;
    }

    const sets = inferOutcomes(pending, changedRanges(diff.stdout));
    const outcomes = outcomeRecord(previous.run, new Set(pending.map((p) => p.id)), sets, now);
    // dispositions first: the history outcome is what marks a finding decided, so a failed write here leaves it pending for the next panel
    findingsStore().append(ws, sets.fixed.map((id): Disposition => ({ kind: "disposition", at: now, ws, id, outcome: "actioned", note: INFERRED_NOTE, by: "review-inferred" })));
    historyStore().append(ws, { ...outcomes, inferred: true });
  } catch (e) {
    console.error(`overbridge review: could not infer the previous panel's outcomes (${e instanceof Error ? e.message : String(e)})`);
  }
}

/** `review outcome <dir>`: record what became of the panel's findings, named by the ids in `dir/aggregate.json`. */
export function reviewOutcome(dir: string, sets: OutcomeSets): string {
  const ws = currentWorkspace();

  if (!ws) fail("review outcome runs in a workspace");
  const read = (name: string) => (existsSync(join(dir, name)) ? readFileSync(join(dir, name), "utf8") : "");

  const parse = <T>(name: string): T | undefined => {
    try {
      return read(name) ? JSON.parse(read(name)) : undefined;
    } catch (e) {
      return fail(`${join(dir, name)} is not valid JSON (${e instanceof Error ? e.message : String(e)})`);
    }
  };


  const plan = parse<PlanFacts>("plan.json");
  const agg = parse<Aggregate>("aggregate.json");

  if (!plan?.startedAt || !agg) fail(`${dir} has no plan.json and aggregate.json from this panel: run review plan and aggregate first`);
  const known = new Set(agg.findings.map((f) => f.id));
  const record = outcomeRecord(runId(plan.startedAt, plan.scope?.branch, plan.scope?.head), known, sets, Date.now());

  if (record.outcomes.length === 0) fail("name at least one finding: --fixed, --skipped, --confirmed or --contradicted, each a comma-separated list of ids");
  const top = run(["git", "rev-parse", "--show-toplevel"]).stdout;

  if (!top || loadRepoConfig(top).review.record) historyStore().append(ws, record);

  // a finding the apply step fixed is an actioned finding; a skipped one needs a reason, which `findings dispose` takes
  try {
    const now = Date.now();
    findingsStore().append(ws, (sets.fixed ?? []).filter((id) => known.has(id)).map((id): Disposition => ({ kind: "disposition", at: now, ws, id, outcome: "actioned", note: "fixed in the mob-review apply step", by: "review-outcome" })));
  } catch (e) {
    console.error(`overbridge review: could not record the fixed findings (${e instanceof Error ? e.message : String(e)})`);
  }

  const fixed = new Set(sets.fixed ?? []).size;

  if (fixed > 0) recordReviewFixed(ws, fixed);

  return `recorded ${record.outcomes.length} outcome(s)`;
}

/** Every workspace's review records at or after `since`. */
export const reviewRecords = (store: HistoryStore, since: number, prices?: PriceTable, names = store.workspaces()): WsReview[] => names.flatMap((ws) => panelsOf(ws, store.read(ws, since - PANEL_LOOKBACK_MS), prices).filter((p) => p.record.at >= since));

const DAY_MS = 24 * 60 * 60 * 1000;

export interface StatsOptions {
  repo?: string;
  ws?: string;
  json?: boolean;
}

/** `review stats`: every workspace's panels over the last `days`, as a table. */
export function reviewStatsText(days: number, opts: StatsOptions = {}, now = Date.now()): string {
  const since = now - days * DAY_MS;
  const filter: ReviewFilter = { since };

  if (opts.repo) filter.repo = opts.repo;

  if (opts.ws) filter.ws = opts.ws;

  const text = statsReport(reviewRecords(historyStore(), since, rootPerf().prices), days, filter, opts.json === true);

  if (opts.json === true) return text;
  const { findings, links } = resolve(findingsStore().all(), since);
  const mine = findings.filter((f) => (opts.repo === undefined || f.repo === opts.repo) && (opts.ws === undefined || f.ws === opts.ws));

  return mine.length ? `${text}\n\n${renderFindingsStats(findingsStats(mine, links), days)}` : text;
}

/** `review hold <dir>`: keep the panel's aggregated findings for the user to post, and mark the review environment ready. Posts nothing. */
export function reviewHold(dir: string, summary: string): string {
  const ws = currentWorkspace();
  const review = ws ? readState().workspaces[ws]?.review : undefined;

  if (!ws || !review) fail("review hold runs in a review environment (a workspace the review tick opened)");

  const file = join(dir, "aggregate.json");

  if (!existsSync(file)) fail(`${file} not found: run overbridge review aggregate ${dir} first`);

  const agg: Aggregate = JSON.parse(readFileSync(file, "utf8"));
  const rev = run(["git", "rev-parse", "HEAD"], { cwd: repoDir() });
  const head = rev.stdout.trim();

  if (!head) fail(`could not read the PR head: ${rev.stderr.trim() || "git rev-parse failed"}`);
  writeHeld(ws, holdFindings(agg.findings, { slug: review.slug, pr: review.pr, head, at: new Date().toISOString(), summary }));

  withState((s) => {
    const w = s.workspaces[ws];

    if (w?.review) w.review = { ...w.review, status: ReviewStatus.Ready, head };
  });

  return `held ${agg.findings.length} finding(s) for ${review.slug}#${review.pr}; nothing was posted`;
}

/** `review show`: the held findings, one line each, marked `x` when they would be sent. */
export function reviewShow(wsOpt: string | undefined): string {
  const ws = reviewTarget(wsOpt);
  const held = readHeld(ws);

  if (!held) return `nothing is held for ${ws}`;

  const lines = held.findings.map((f) => `[${f.keep ? "x" : " "}] ${f.id} ${f.severity} ${f.file}:${f.line} ${f.summary}`);

  return [`${held.slug}#${held.pr} (${keptFindings(held).length}/${held.findings.length} will be sent)`, held.summary, ...lines].filter(Boolean).join("\n");
}

/** `review toggle`: flip the findings named (or all), or set them with `keep`. */
export function reviewToggle(wsOpt: string | undefined, ids: string[], keep: boolean | undefined): string {
  const ws = reviewTarget(wsOpt);
  const held = readHeld(ws);

  if (!held) fail(`nothing is held for ${ws}`);

  const all = ids.length === 1 && ids[0] === "all";
  const numbers = all ? [] : ids.map(Number);

  if (!all && numbers.some((n) => !held.findings.some((f) => f.id === n))) fail(`unknown finding in ${ids.join(" ")}`);
  writeHeld(ws, toggled(held, all ? "all" : numbers, keep));

  return reviewShow(ws);
}

/** `review post` and `review approve`: send the held review. The user runs these. */
export function reviewPost(wsOpt: string | undefined, opts: PostOptions): string {
  const ws = reviewTarget(wsOpt);
  const r = postHeld(ws, opts, realGh);

  return opts.dryRun ? `${r.message}\n${JSON.stringify(r.payload, null, 2)}` : r.message;
}

/** `review dismiss`: stop reviewing this PR. */
export function reviewDismiss(wsOpt: string | undefined): string {
  const ws = reviewTarget(wsOpt);
  const refusal = dismissReview(ws);

  return refusal ?? `dismissed ${ws}`;
}

/** `review mark`: record that the worktree's tree, as it is now, has been reviewed and its fixes applied. */
export function reviewMark(): string {
  const dir = repoDir();
  const tree = run(["git", "rev-parse", "HEAD^{tree}"], { cwd: dir }).stdout;
  const dirty = run(["git", "status", "--porcelain"], { cwd: dir }).stdout !== "";
  const snapshot = dirty ? worktreeTree(dir) : undefined;

  // a failed snapshot must not mark the HEAD tree: that would hide the unreviewed edits
  if (dirty && !snapshot) fail("could not snapshot the working tree (git failed or timed out); rerun review mark");
  const marked = snapshot ?? tree;
  const file = reviewedFile();
  mkdirSync(join(file, ".."), { recursive: true });
  const tmp = `${file}.${process.pid}.tmp`;
  writeFileSync(tmp, `${JSON.stringify({ ...readReviewed(), [dir]: marked })}\n`);
  renameSync(tmp, file);
  const ws = currentWorkspace();

  if (ws) {
    recordReviewMarked(ws);
  }

  return `${basename(dir)}: tree ${marked.slice(0, 7)} marked reviewed`;
}
