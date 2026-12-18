import { parseArgs } from "node:util";
import { agentModsRefusal, ancestorNames } from "./mods";
import { REVIEW_TRIGGERS, type ReviewTrigger } from "./history";
import type { StatsOptions } from "./review-run";
import type { OutcomeSets } from "./review-summary";
import { ReviewEvent } from "./review-post";
import { OverbridgeError } from "./util";

const USAGE = `usage: overbridge review plan [--base <ref>] [--out <dir>] [--trigger ship-pr|review-pr|manual]
       overbridge review aggregate <dir> [--own | --theirs]
       overbridge review coderabbit <dir>
       overbridge review status <dir>
       overbridge review mark
       overbridge review outcome <dir> [--fixed <ids>] [--skipped <ids>] [--confirmed <ids>] [--contradicted <ids>]
       overbridge review hold <dir> [--summary <text>]
       overbridge review show [--ws <name>]
       overbridge review toggle <id>...|all [--keep | --drop] [--ws <name>]
       overbridge review post [--request-changes] [--dry-run] [--force] [--ws <name>]
       overbridge review approve [--with-comments] [--dry-run] [--force] [--ws <name>]
       overbridge review dismiss [--ws <name>]
       overbridge review stats [--days <n>] [--repo <name>] [--ws <name>] [--json]`;

/** The window `review stats` reads when `--days` is not given. */
const DEFAULT_STATS_DAYS = 30;

type Values = ReturnType<typeof parseReview>["values"];

type Run = typeof import("./review-run");

/** What a subcommand prints, or undefined when its arguments do not fit it. */
type Handler = (values: Values, pos: string[], run: Run) => string | undefined | Promise<string | undefined>;

function parseReview(rest: string[]) {
  return parseArgs({
    args: rest,
    options: { base: { type: "string" }, out: { type: "string" }, own: { type: "boolean" }, theirs: { type: "boolean" }, days: { type: "string" }, trigger: { type: "string" }, fixed: { type: "string" }, skipped: { type: "string" }, confirmed: { type: "string" }, contradicted: { type: "string" }, repo: { type: "string" }, json: { type: "boolean" }, summary: { type: "string" }, ws: { type: "string" }, keep: { type: "boolean" }, drop: { type: "boolean" }, "dry-run": { type: "boolean" }, force: { type: "boolean" }, "request-changes": { type: "boolean" }, "with-comments": { type: "boolean" } },
    allowPositionals: true,
    strict: true,
  });
}

function planText(values: Values, run: Run): string {
  const trigger = REVIEW_TRIGGERS.find((t): t is ReviewTrigger => t === values.trigger);

  if (values.trigger !== undefined && !trigger) throw new OverbridgeError(`--trigger ${values.trigger}: expected ${REVIEW_TRIGGERS.join(", ")}`);

  return JSON.stringify(run.reviewPlan(values.base, values.out, trigger));
}

function outcomeText(values: Values, dir: string, run: Run): string {
  const ids = (v: string | undefined) => (v ? v.split(",").map((s) => s.trim()).filter(Boolean) : undefined);
  const sets: OutcomeSets = {};
  const fixed = ids(values.fixed);
  const skipped = ids(values.skipped);
  const confirmed = ids(values.confirmed);
  const contradicted = ids(values.contradicted);

  if (fixed) sets.fixed = fixed;

  if (skipped) sets.skipped = skipped;

  if (confirmed) sets.confirmed = confirmed;

  if (contradicted) sets.contradicted = contradicted;

  return run.reviewOutcome(dir, sets);
}

function postText(sub: string, values: Values, run: Run): string {
  const approve = sub === "approve";
  const event = approve ? ReviewEvent.Approve : values["request-changes"] ? ReviewEvent.RequestChanges : ReviewEvent.Comment;

  return run.reviewPost(values.ws, { event, withComments: approve ? values["with-comments"] === true : true, dryRun: values["dry-run"] === true, force: values.force === true });
}

function statsText(values: Values, run: Run): string {
  const days = values.days === undefined ? DEFAULT_STATS_DAYS : Number(values.days);

  if (!Number.isInteger(days) || days <= 0) {
    throw new OverbridgeError(`--days ${values.days}: expected a whole number of days above 0`);
  }

  const opts: StatsOptions = { json: values.json === true };

  if (values.repo) opts.repo = values.repo;

  if (values.ws) opts.ws = values.ws;

  return run.reviewStatsText(days, opts);
}

type Factory = (sub: string) => Handler;

const HANDLERS = new Map<string, Factory>(Object.entries<Factory>({
  plan: () => (values, pos, run) => (pos.length === 0 ? planText(values, run) : undefined),
  aggregate: () => (values, pos, run) => (pos.length === 1 && !(values.own && values.theirs) ? JSON.stringify(run.reviewAggregate(pos[0] ?? "", values.own ? true : values.theirs ? false : undefined)) : undefined),
  status: () => async (_v, pos) => {
    if (pos.length !== 1) return undefined;
    const { reviewStatus } = await import("./review-status");

    return JSON.stringify(reviewStatus(pos[0] ?? ""));
  },
  coderabbit: () => async (_v, pos) => {
    if (pos.length !== 1) return undefined;
    const { reviewCoderabbitCommand } = await import("./coderabbit-run");

    return await reviewCoderabbitCommand(pos[0] ?? "");
  },
  outcome: () => (values, pos, run) => (pos.length === 1 ? outcomeText(values, pos[0] ?? "", run) : undefined),
  hold: () => (values, pos, run) => (pos.length === 1 ? run.reviewHold(pos[0] ?? "", values.summary ?? "") : undefined),
  show: () => (values, pos, run) => (pos.length === 0 ? run.reviewShow(values.ws) : undefined),
  toggle: () => (values, pos, run) => (pos.length > 0 && !(values.keep && values.drop) ? run.reviewToggle(values.ws, pos, values.keep ? true : values.drop ? false : undefined) : undefined),
  post: (sub) => (values, pos, run) => (pos.length === 0 ? postText(sub, values, run) : undefined),
  approve: (sub) => (values, pos, run) => (pos.length === 0 ? postText(sub, values, run) : undefined),
  dismiss: () => (values, pos, run) => (pos.length === 0 ? run.reviewDismiss(values.ws) : undefined),
  stats: () => (values, pos, run) => (pos.length === 0 ? statsText(values, run) : undefined),
  mark: () => (_v, pos, run) => (pos.length === 0 ? run.reviewMark() : undefined),
}));

/** `overbridge review`: the deterministic parts of the mob-review panel. Resolves the exit code. */
export async function reviewCommand(args: string[]): Promise<number> {
  const [sub, ...rest] = args;
  const { values, positionals } = parseReview(rest);

  // only the user sends, changes or drops held feedback: an agent can clear CLAUDECODE, not the claude process above it
  if (["post", "approve", "toggle", "dismiss"].includes(sub ?? "") && agentModsRefusal(process.env, ancestorNames())) {
    throw new OverbridgeError("posting, approving and dismissing a review are the user's: run this from a terminal outside Claude");
  }

  const run = await import("./review-run");
  const make = HANDLERS.get(sub ?? "");
  const out = await make?.(sub ?? "")(values, positionals, run);

  if (out === undefined) throw new OverbridgeError(USAGE);
  console.log(out);

  return 0;
}
