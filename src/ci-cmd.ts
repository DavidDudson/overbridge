import { parseArgs } from "node:util";
import * as cmd from "./commands";
import { metaDir } from "./paths";
import { OverbridgeError } from "./util";

const USAGE = `usage: overbridge ci rerun [repo] [--pr n] --check <name>
       overbridge ci logs [repo] [--pr n | --run id] [--failed] [--tail n]`;

/** Why nothing waits on CI: the watch wakes the workspace when it fails. */
export const NO_CI_WAIT = "nothing waits on CI: push and stop, and overbridge's watch brings the workspace back when CI fails, a conflict appears or a review bot comments. `overbridge pr-checks` (the `pr_checks` tool) reads the checks once";

/** `overbridge ci`: `rerun` reruns one failed check within the flake budget, `logs` prints failed runs' logs. Resolves the exit code. */
export async function ciCommand(args: string[]): Promise<number> {
  const [sub, ...rest] = args;

  if (sub === "wait") throw new OverbridgeError(NO_CI_WAIT);

  const { values, positionals } = parseArgs({
    args: rest,
    options: { ws: { type: "string" }, pr: { type: "string" }, check: { type: "string" }, run: { type: "string" }, tail: { type: "string" }, failed: { type: "boolean" } },
    allowPositionals: true,
    strict: true,
  });

  if (positionals.length > 1) throw new OverbridgeError(USAGE);
  const out = (text: string) => void process.stdout.write(text);

  if (sub === "rerun") {
    if (values.check === undefined) throw new OverbridgeError(USAGE);
    const target = cmd.prChecksTarget(positionals[0], values.pr, values.ws);
    const { ciRerunMain } = await import("./ci-rerun-run");

    return ciRerunMain(target, values.check, metaDir(), out);
  }

  if (sub === "logs") {
    const { DEFAULT_TAIL } = await import("./ci-logs");
    const { ciLogs, realCiLogsDeps } = await import("./ci-logs-run");
    const tail = values.tail === undefined ? DEFAULT_TAIL : Number(values.tail);

    if (!Number.isInteger(tail) || tail <= 0) throw new OverbridgeError(`--tail takes a number of lines, not '${values.tail}'`);

    if (values.run !== undefined) {
      if (!/^\d+$/.test(values.run) || values.pr !== undefined) throw new OverbridgeError("--run takes a run id and excludes --pr");
      const slug = cmd.slugForRun(positionals[0], values.ws);

      return ciLogs({ slug, run: values.run, tail }, realCiLogsDeps(undefined));
    }

    const target = cmd.prChecksTarget(positionals[0], values.pr, values.ws);

    return ciLogs({ target, slug: target.slug, tail }, realCiLogsDeps(target));
  }

  throw new OverbridgeError(USAGE);
}
