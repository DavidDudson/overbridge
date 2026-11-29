import { parseArgs } from "node:util";
import { OverbridgeError } from "./util";

const USAGE = `usage: overbridge review plan [--base <ref>] [--out <dir>]
       overbridge review aggregate <dir> [--own | --theirs]
       overbridge review mark`;

/** `overbridge review`: the deterministic parts of the mob-review panel. Resolves the exit code. */
export async function reviewCommand(args: string[]): Promise<number> {
  const [sub, ...rest] = args;

  const { values, positionals } = parseArgs({
    args: rest,
    options: { base: { type: "string" }, out: { type: "string" }, own: { type: "boolean" }, theirs: { type: "boolean" } },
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

  if (sub === "mark" && positionals.length === 0) {
    console.log(run.reviewMark());

    return 0;
  }

  throw new OverbridgeError(USAGE);
}
