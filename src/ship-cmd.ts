import { parseArgs } from "node:util";
import { OverbridgeError } from "./util";

const SHIP_USAGE = "usage: overbridge ship prepare";
const SYNC_USAGE = "usage: overbridge sync-main [--rebase]";
const FLEET_USAGE = "usage: overbridge fleet [--state busy,idle,...]\n       overbridge fleet send <ws,ws,...> -- <text>   (also: overbridge send --many <ws,ws,...> -- <text>)";
const STACK_USAGE = "usage: overbridge stack verify [--fix] [--below <branch>,<branch>]\n       overbridge stack sync [--continue]";

const parse = (args: string[], usage: string) => {
  try {
    return parseArgs({ args, options: { rebase: { type: "boolean" }, fix: { type: "boolean" }, below: { type: "string" }, continue: { type: "boolean" } }, allowPositionals: true, strict: true });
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

/** `overbridge fleet` and `fleet send`: one JSON line; exit 0 whenever it ran, a send that reached nobody exits 1. */
export async function fleetCommand(args: string[]): Promise<number> {
  const i = args.indexOf("--");
  const head = i < 0 ? args : args.slice(0, i);

  const parsed = (() => {
    try {
      return parseArgs({ args: head, options: { state: { type: "string" }, json: { type: "boolean" } }, allowPositionals: true, strict: true });
    } catch {
      throw new OverbridgeError(FLEET_USAGE);
    }
  })();

  const [word, list, ...extra] = parsed.positionals;

  if (word === "send") {
    // before `--` every word is a workspace name; with no `--` the first word is the list and the rest is the text
    const names = i < 0 ? list : [list, ...extra].join(",");
    const text = i < 0 ? extra.join(" ") : args.slice(i + 1).join(" ");

    if (!names || !text || parsed.values.state !== undefined) throw new OverbridgeError(FLEET_USAGE);
    const { fleetSendRun } = await import("./fleet-run");
    const result = fleetSendRun(names, text);
    console.log(JSON.stringify(result));

    return result.sent > 0 ? 0 : 1;
  }

  if (word !== undefined || i >= 0) throw new OverbridgeError(FLEET_USAGE);
  const { fleetRun } = await import("./fleet-run");
  console.log(JSON.stringify(fleetRun((parsed.values.state ?? "").split(",").filter(Boolean))));

  return 0;
}

/** `overbridge stack verify`: JSON result; exit 1 when a push would not be safe. */
export async function stackCommand(args: string[]): Promise<number> {
  const { values, positionals } = parse(args, STACK_USAGE);

  // a stop is data with the next command, as in `pr sync`: exit 0 whenever it ran
  if (positionals.join(" ") === "sync" && values.fix !== true && values.below === undefined) {
    const { stackSyncRun } = await import("./stack-sync-run");
    const { failureOf } = await import("./pr-status");

    try {
      console.log(JSON.stringify(stackSyncRun(values.continue === true)));
    } catch (e) {
      console.log(JSON.stringify(failureOf("target", e instanceof Error ? e.message : String(e), "overbridge stack sync")));
    }

    return 0;
  }

  if (positionals.join(" ") !== "verify" || values.continue === true) throw new OverbridgeError(STACK_USAGE);
  const { stackVerifyBelow } = await import("./stack-verify-run");
  const result = stackVerifyBelow(values.fix === true, values.below?.split(",").filter(Boolean));
  console.log(JSON.stringify(result));

  return result.ok ? 0 : 1;
}
