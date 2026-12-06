import { parseArgs } from "node:util";
import { type BriefClaim, type BriefDeps, buildBrief, type BriefResult } from "./item-brief";
import { GhBulk } from "./gh-bulk";
import { runGhRequest } from "./gh-bulk-api";
import { defaultGhDeps } from "./gh-bulk-run";
import { currentWorkspace } from "./paths";
import { providerFor } from "./pm";
import { loadRepoConfig } from "./project-config";
import { slugOfDir } from "./repo-slug";
import { readState } from "./state";
import { OverbridgeError, run } from "./util";

export const BRIEF_USAGE = "usage: overbridge item brief <id> [--fresh]   the item, comments, lineage, PRs, claim and branch as one JSON document";

const claimsOf = (): BriefClaim[] =>
  Object.entries(readState().workspaces).flatMap(([ws, w]) => Object.entries(w.repos).flatMap(([repo, c]) => (c.branch ? [{ ws, repo, branch: c.branch }] : [])));

const branchesHere = (dir: string): string[] => {
  const out = run(["git", "for-each-ref", "--format=%(refname:short)", "refs/heads", "refs/remotes/origin"], { cwd: dir });

  return out.ok ? out.stdout.split("\n").filter(Boolean) : [];
};

/** `overbridge item brief`: print the brief as one line of JSON; exit 1 when a step failed (the JSON then says which and what to run). */
export async function itemBrief(argv: string[]): Promise<number> {
  const { values, positionals } = parseArgs({ args: argv, allowPositionals: true, strict: true, options: { fresh: { type: "boolean" } } });
  const id = positionals[0];

  if (id === undefined || positionals.length > 1) throw new OverbridgeError(BRIEF_USAGE);
  const dir = run(["git", "rev-parse", "--show-toplevel"]).stdout || process.cwd();
  const pm = loadRepoConfig(dir).projectManagement;
  let result: BriefResult;

  if (!pm) {
    result = { ok: false, step: "item", error: dir + ": no project-management in overbridge.yml", done: [], next: "overbridge config show" };
  } else {
    const gh = defaultGhDeps();
    const local = new GhBulk({ run: (await import("./pr-batch")).ghRun });

    const deps: BriefDeps = {
      provider: providerFor(pm, dir),
      slug: slugOfDir(dir),
      ask: async (req) => (await gh.send(req)) ?? runGhRequest(local, req),
      branches: () => branchesHere(dir),
      claims: claimsOf,
      self: currentWorkspace(),
      fresh: values.fresh === true,
    };

    result = await buildBrief(id, deps);
  }

  console.log(JSON.stringify(result));

  return result.ok ? 0 : 1;
}
