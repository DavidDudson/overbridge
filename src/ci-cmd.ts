import { parseArgs } from "node:util";
import * as cmd from "./commands";
import { loadRepoConfig } from "./project-config";
import { metaDir } from "./paths";
import { OverbridgeError } from "./util";

const USAGE = `usage: overbridge ci wait [repo] [--pr n] [--gates <regex>] [--interval <s>] [--timeout <s>] [--no-rerun]
       overbridge ci rerun [repo] [--pr n] --check <name>
       overbridge ci logs [repo] [--pr n | --run id] [--failed] [--tail n]`;

const seconds = (v: string | undefined, fallback: number, flag: string): number => {
  if (v === undefined) return fallback;
  const n = Number(v);

  if (!Number.isFinite(n) || n <= 0) throw new OverbridgeError(`${flag} takes a number of seconds, not '${v}'`);

  return n;
};

/** `overbridge ci`: `wait` blocks on a PR's checks, `rerun` reruns one failed check within the flake budget. Resolves the exit code. */
export async function ciCommand(args: string[]): Promise<number> {
  const [sub, ...rest] = args;

  const { values, positionals } = parseArgs({
    args: rest,
    options: { ws: { type: "string" }, pr: { type: "string" }, gates: { type: "string" }, interval: { type: "string" }, timeout: { type: "string" }, "no-rerun": { type: "boolean" }, check: { type: "string" }, run: { type: "string" }, tail: { type: "string" }, failed: { type: "boolean" } },
    allowPositionals: true,
    strict: true,
  });

  if (positionals.length > 1) throw new OverbridgeError(USAGE);
  const out = (text: string) => void process.stdout.write(text);

  if (sub === "wait") {
    const target = cmd.prChecksTarget(positionals[0], values.pr, values.ws);
    const gates = values.gates === undefined ? loadRepoConfig(target.dir).ci.gates : [values.gates];
    const { ciWaitMain } = await import("./ci-wait-run");

    return ciWaitMain({ target, gates, intervalMs: seconds(values.interval, 30, "--interval") * 1000, timeoutMs: seconds(values.timeout, 45 * 60, "--timeout") * 1000, rerun: !values["no-rerun"], meta: metaDir() }, out);
  }

  if (sub === "rerun") {
    if (values.check === undefined) throw new OverbridgeError(USAGE);
    const target = cmd.prChecksTarget(positionals[0], values.pr, values.ws);
    const { ciRerunMain } = await import("./ci-wait-run");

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
