import { parseArgs } from "node:util";
import { OverbridgeError } from "./util";

const USAGE = `usage: overbridge review plan [--base <ref>] [--out <dir>]
       overbridge review aggregate <dir> [--own | --theirs]
       overbridge review mark
       overbridge review hold <dir> [--summary <text>]
       overbridge review stats [--days <n>]`;

/** The window `review stats` reads when `--days` is not given. */
const DEFAULT_STATS_DAYS = 30;

/** `overbridge review`: the deterministic parts of the mob-review panel. Resolves the exit code. */
export async function reviewCommand(args: string[]): Promise<number> {
  const [sub, ...rest] = args;

  const { values, positionals } = parseArgs({
    args: rest,
    options: { base: { type: "string" }, out: { type: "string" }, own: { type: "boolean" }, theirs: { type: "boolean" }, days: { type: "string" }, summary: { type: "string" } },
    allowPositionals: true,
    strict: true,
  });

  const run = await import("./review-run");

  if (sub === "plan" && positionals.length === 0) {
    console.log(JSON.stringify(run.reviewPlan(values.base, values.out)));

    return 0;
  }

  if (sub === "aggregate" && positionals.length === 1 && !(values.own && values.theirs)) {
    const own = values.own ? true : values.theirs ? false : undefined;
    console.log(JSON.stringify(run.reviewAggregate(positionals[0] ?? "", own)));

    return 0;
  }

  if (sub === "hold" && positionals.length === 1) {
    console.log(run.reviewHold(positionals[0] ?? "", values.summary ?? ""));

    return 0;
  }

  if (sub === "stats" && positionals.length === 0) {
    const days = values.days === undefined ? DEFAULT_STATS_DAYS : Number(values.days);

    if (!Number.isInteger(days) || days <= 0) {
      throw new OverbridgeError(`--days ${values.days}: expected a whole number of days above 0`);
    }

    console.log(run.reviewStatsText(days));

    return 0;
  }

  if (sub === "mark" && positionals.length === 0) {
    console.log(run.reviewMark());

    return 0;
  }

  throw new OverbridgeError(USAGE);
}
