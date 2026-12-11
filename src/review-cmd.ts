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

/** `overbridge review`: the deterministic parts of the mob-review panel. Resolves the exit code. */
export async function reviewCommand(args: string[]): Promise<number> {
  const [sub, ...rest] = args;

  const { values, positionals } = parseArgs({
    args: rest,
    options: { base: { type: "string" }, out: { type: "string" }, own: { type: "boolean" }, theirs: { type: "boolean" }, days: { type: "string" }, trigger: { type: "string" }, fixed: { type: "string" }, skipped: { type: "string" }, confirmed: { type: "string" }, contradicted: { type: "string" }, repo: { type: "string" }, json: { type: "boolean" }, summary: { type: "string" }, ws: { type: "string" }, keep: { type: "boolean" }, drop: { type: "boolean" }, "dry-run": { type: "boolean" }, force: { type: "boolean" }, "request-changes": { type: "boolean" }, "with-comments": { type: "boolean" } },
    allowPositionals: true,
    strict: true,
  });

  // only the user sends, changes or drops held feedback: an agent can clear CLAUDECODE, not the claude process above it
  if (["post", "approve", "toggle", "dismiss"].includes(sub ?? "") && agentModsRefusal(process.env, ancestorNames())) {
    throw new OverbridgeError("posting, approving and dismissing a review are the user's: run this from a terminal outside Claude");
  }

  const run = await import("./review-run");

  if (sub === "plan" && positionals.length === 0) {
    const trigger = REVIEW_TRIGGERS.find((t): t is ReviewTrigger => t === values.trigger);

    if (values.trigger !== undefined && !trigger) throw new OverbridgeError(`--trigger ${values.trigger}: expected ${REVIEW_TRIGGERS.join(", ")}`);
    console.log(JSON.stringify(run.reviewPlan(values.base, values.out, trigger)));

    return 0;
  }

  if (sub === "aggregate" && positionals.length === 1 && !(values.own && values.theirs)) {
    const own = values.own ? true : values.theirs ? false : undefined;
    console.log(JSON.stringify(run.reviewAggregate(positionals[0] ?? "", own)));

    return 0;
  }

  if (sub === "status" && positionals.length === 1) {
    const { reviewStatus } = await import("./review-status");
    console.log(JSON.stringify(reviewStatus(positionals[0] ?? "")));

    return 0;
  }

  if (sub === "coderabbit" && positionals.length === 1) {
    const { reviewCoderabbitCommand } = await import("./coderabbit-run");
    console.log(await reviewCoderabbitCommand(positionals[0] ?? ""));

    return 0;
  }

  if (sub === "outcome" && positionals.length === 1) {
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
    console.log(run.reviewOutcome(positionals[0] ?? "", sets));

    return 0;
  }

  if (sub === "hold" && positionals.length === 1) {
    console.log(run.reviewHold(positionals[0] ?? "", values.summary ?? ""));

    return 0;
  }

  if (sub === "show" && positionals.length === 0) {
    console.log(run.reviewShow(values.ws));

    return 0;
  }

  if (sub === "toggle" && positionals.length > 0 && !(values.keep && values.drop)) {
    console.log(run.reviewToggle(values.ws, positionals, values.keep ? true : values.drop ? false : undefined));

    return 0;
  }

  if ((sub === "post" || sub === "approve") && positionals.length === 0) {
    const approve = sub === "approve";
    const event = approve ? ReviewEvent.Approve : values["request-changes"] ? ReviewEvent.RequestChanges : ReviewEvent.Comment;
    console.log(run.reviewPost(values.ws, { event, withComments: approve ? values["with-comments"] === true : true, dryRun: values["dry-run"] === true, force: values.force === true }));

    return 0;
  }

  if (sub === "dismiss" && positionals.length === 0) {
    console.log(run.reviewDismiss(values.ws));

    return 0;
  }

  if (sub === "stats" && positionals.length === 0) {
    const days = values.days === undefined ? DEFAULT_STATS_DAYS : Number(values.days);

    if (!Number.isInteger(days) || days <= 0) {
      throw new OverbridgeError(`--days ${values.days}: expected a whole number of days above 0`);
    }

    const opts: StatsOptions = { json: values.json === true };

    if (values.repo) opts.repo = values.repo;

    if (values.ws) opts.ws = values.ws;
    console.log(run.reviewStatsText(days, opts));

    return 0;
  }

  if (sub === "mark" && positionals.length === 0) {
    console.log(run.reviewMark());

    return 0;
  }

  throw new OverbridgeError(USAGE);
}
