import { parseArgs } from "node:util";
import * as cmd from "./commands";
import { loadRepoConfig } from "./project-config";
import { metaDir } from "./paths";
import { OverbridgeError } from "./util";

const USAGE = `usage: overbridge ci wait [repo] [--pr n] [--gates <regex>] [--interval <s>] [--timeout <s>] [--no-rerun]
       overbridge ci rerun [repo] [--pr n] --check <name>`;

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
    options: { ws: { type: "string" }, pr: { type: "string" }, gates: { type: "string" }, interval: { type: "string" }, timeout: { type: "string" }, "no-rerun": { type: "boolean" }, check: { type: "string" } },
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

  throw new OverbridgeError(USAGE);
}
