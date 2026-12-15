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

const aheadOf = (dir: string) => (branch: string): number | undefined => {
  const def = run(["git", "symbolic-ref", "--short", "refs/remotes/origin/HEAD"], { cwd: dir });
  const base = def.ok && def.stdout ? def.stdout : "origin/main";
  const ref = run(["git", "rev-parse", "--verify", "--quiet", "refs/remotes/origin/" + branch], { cwd: dir }).ok ? "origin/" + branch : branch;
  const n = run(["git", "rev-list", "--count", base + ".." + ref], { cwd: dir });

  return n.ok && /^\d+$/.test(n.stdout) ? Number(n.stdout) : undefined;
};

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
  const config = loadRepoConfig(dir);
  const pm = config.projectManagement;
  let result: BriefResult;

  if (!pm) {
    result = { ok: false, step: "item", error: dir + ": no project-management in overbridge.yml", done: [], next: "overbridge config show" };
  } else {
    const gh = defaultGhDeps();

    const deps: BriefDeps = {
      provider: providerFor(pm, dir),
      slug: slugOfDir(dir),
      ask: async (req) => (await gh.send(req)) ?? runGhRequest(new GhBulk({ run: (await import("./pr-batch")).ghRun }), req),
      branches: () => branchesHere(dir),
      claims: claimsOf,
      self: currentWorkspace(),
      fresh: values.fresh === true,
      unique: config.branch.unique,
      ahead: aheadOf(dir),
    };

    result = await buildBrief(id, deps);
  }

  console.log(JSON.stringify(result));

  return result.ok ? 0 : 1;
}
