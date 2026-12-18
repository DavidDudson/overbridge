import { parseArgs } from "node:util";
import { OverbridgeError } from "./util";

const SHIP_USAGE = "usage: overbridge ship prepare";

const parse = (args: string[], usage: string) => {
  try {
    return parseArgs({ args, options: {}, allowPositionals: true, strict: true });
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

