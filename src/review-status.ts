import { existsSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { OverbridgeError } from "./util";

/** What a plan names as the panel: each persona, `code-review` when planned, `coderabbit-cli` when it is part of the panel. */
export interface StatusPlan {
  personas?: { name: string }[];
  codeReview?: boolean;
  coderabbit?: boolean;
}

export interface PanelStatus {
  expected: string[];
  done: string[];
  pending: string[];
  complete: boolean;
}

/** The reviewer outputs the plan expects, in panel order. */
export function expectedOutputs(plan: StatusPlan): string[] {
  return [...(plan.personas ?? []).map((p) => p.name), ...(plan.codeReview ? ["code-review"] : []), ...(plan.coderabbit ? ["coderabbit-cli"] : [])];
}

/** Which reviewers have written their `<name>.json` (`written` says whether a non-empty file exists). One call replaces a `test -s` or `ls | rg -c` poll. */
export function panelStatus(plan: StatusPlan, written: (name: string) => boolean): PanelStatus {
  const expected = expectedOutputs(plan);
  const done = expected.filter(written);
  const pending = expected.filter((n) => !done.includes(n));

  return { expected, done, pending, complete: expected.length > 0 && pending.length === 0 };
}

/** `review status <dir>`: read `dir/plan.json` and see which reviewer outputs exist. Throws when the plan is missing or unreadable. */
export function reviewStatus(dir: string): PanelStatus {
  const planFile = join(dir, "plan.json");

  if (!existsSync(planFile)) throw new OverbridgeError(`no plan.json in ${dir}: run \`overbridge review plan --out ${dir}\` first`);

  const rerun = `rerun \`overbridge review plan --out ${dir}\``;
  let plan: StatusPlan;

  try {
    // SAFETY: written by `review plan`; only the optional fields of StatusPlan are read, each checked by expectedOutputs
    plan = JSON.parse(readFileSync(planFile, "utf8")) as StatusPlan;
  } catch (e) {
    throw new OverbridgeError(`${planFile} is not valid JSON (${e instanceof Error ? e.message : String(e)}): ${rerun}`, { cause: e });
  }

  if (!plan || plan.constructor !== Object) throw new OverbridgeError(`${planFile} is not a plan object: ${rerun}`);

  return panelStatus(plan, (name) => {
    const file = join(dir, name + ".json");

    return existsSync(file) && statSync(file).size > 0;
  });
}
