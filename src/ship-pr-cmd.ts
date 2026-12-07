import { parseArgs } from "node:util";
import { failureOf } from "./pr-status";
import { OverbridgeError } from "./util";

const COMMIT_USAGE = "usage: overbridge commit --paths <a,b,...> -F <message file>";
const SHIP_USAGE = "usage: overbridge pr ship [--base <branch>] [--ready] [--title <title>] [-F <body file>] [--dry-run]";

const parse = (args: string[], usage: string) => {
  try {
    return parseArgs({
      args,
      options: { paths: { type: "string", multiple: true }, file: { type: "string", short: "F" }, base: { type: "string" }, title: { type: "string" }, ready: { type: "boolean" }, "dry-run": { type: "boolean" }, ws: { type: "string" } },
      allowPositionals: true,
      strict: true,
    });
  } catch {
    throw new OverbridgeError(usage);
  }
};

/** A step that threw is data too: the same `{ok:false, step, error, done, next}` every deterministic step prints, exit 0. */
async function printed(step: string, next: string, go: () => Promise<object> | object): Promise<number> {
  let result: object;

  try {
    result = await go();
  } catch (e) {
    result = failureOf(step, e instanceof Error ? e.message : String(e), next);
  }

  console.log(JSON.stringify(result));

  return 0;
}

/** `overbridge commit --paths a,b -F msg`. */
export async function commitCommand(args: string[]): Promise<number> {
  const { values, positionals } = parse(args, COMMIT_USAGE);

  if (positionals.length > 0 || values.file === undefined) throw new OverbridgeError(COMMIT_USAGE);
  const paths = (values.paths ?? []).flatMap((p) => p.split(",")).map((p) => p.trim()).filter(Boolean);
  const file = values.file;

  return printed("commit", COMMIT_USAGE.replace("usage: ", ""), async () => (await import("./commit-run")).commitRun(paths, file));
}

/** `overbridge pr ship`. */
export async function prShipCommand(args: string[]): Promise<number> {
  const { values, positionals } = parse(args, SHIP_USAGE);

  if (positionals.length > 1) throw new OverbridgeError(SHIP_USAGE);

  return printed("ship", "overbridge ship prepare", async () => (await import("./pr-ship-run")).prShipRun({ base: values.base, ready: values.ready === true, title: values.title, bodyFile: values.file, dryRun: values["dry-run"] === true }));
}
