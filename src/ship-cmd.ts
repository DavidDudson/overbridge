import { parseArgs } from "node:util";
import { OverbridgeError } from "./util";

const SHIP_USAGE = "usage: overbridge ship prepare";
const SYNC_USAGE = "usage: overbridge sync-main [--rebase]";

const parse = (args: string[], usage: string) => {
  try {
    return parseArgs({ args, options: { rebase: { type: "boolean" } }, allowPositionals: true, strict: true });
  } catch {
    throw new OverbridgeError(usage);
  }
};

/** `overbridge ship prepare`: ship-pr's state, as one JSON blob. */
export async function shipCommand(args: string[]): Promise<number> {
  const { positionals } = parse(args, SHIP_USAGE);

  if (positionals.join(" ") !== "prepare") throw new OverbridgeError(SHIP_USAGE);
  const { shipPrepare } = await import("./ship-run");
  console.log(JSON.stringify(shipPrepare()));

  return 0;
}

/** `overbridge sync-main [--rebase]`: JSON result; exit 0 when the branch is current, merged or rebased. */
export async function syncMainCommand(args: string[]): Promise<number> {
  const { values, positionals } = parse(args, SYNC_USAGE);

  if (positionals.length > 0) throw new OverbridgeError(SYNC_USAGE);
  const { syncMainRun } = await import("./ship-run");
  const result = syncMainRun(values.rebase === true);
  console.log(JSON.stringify(result));

  return result.status === "refused" || result.status === "conflict" ? 1 : 0;
}
