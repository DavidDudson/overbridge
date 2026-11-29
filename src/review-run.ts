import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { getRepo } from "./config";
import { defaultBranch } from "./git";
import { currentWorkspace, metaDir, packageRoot, repoOf } from "./paths";
import { frontmatter } from "./persona-guard";
import { loadRepoConfig } from "./project-config";
import { providerFor } from "./pm/registry";
import { aggregate, type Aggregate, type AggregateInput, type PlanLike } from "./review-aggregate";
import { type PersonaFile, type Plan, PanelSource, planReview, type PlanDeps, type PlanInput } from "./review-plan";
import { localStacks, stackOf } from "./stack";
import { fail, isRecord, isString, run } from "./util";
import { worktreeTree } from "./turn-snapshot";

/** The real git, `gh`, disk and persona folders for `overbridge review`. */

/** The built-in personas: `persona-*` skills beside `mob-review` in the installed package. */
export function builtInPersonas(root = packageRoot()): PersonaFile[] {
  const dir = join(root, "plugin-review", "skills");

  if (!existsSync(dir)) return [];

  return readdirSync(dir)
    .filter((d) => d.startsWith("persona-") && existsSync(join(dir, d, "SKILL.md")))
    .toSorted()
    .map((d) => ({ name: d.slice("persona-".length), source: PanelSource.Built, path: join(dir, d, "SKILL.md"), front: frontmatter(readFileSync(join(dir, d, "SKILL.md"), "utf8")) }));
}

/** Repo-local personas: `<dir>/<name>/SKILL.md` or `<dir>/<name>.md`. The folder may not exist. */
export function localPersonas(dir: string): PersonaFile[] {
  if (!existsSync(dir)) return [];

  return readdirSync(dir)
    .toSorted()
    .flatMap((entry): PersonaFile[] => {
      const file = entry.endsWith(".md") ? join(dir, entry) : join(dir, entry, "SKILL.md");

      if (!existsSync(file)) return [];
      const name = entry.endsWith(".md") ? entry.slice(0, -".md".length) : entry;

      return [{ name: name.replace(/^persona-/, ""), source: PanelSource.Local, path: file, front: frontmatter(readFileSync(file, "utf8")) }];
    });
}

const reviewedFile = () => join(metaDir(), "review", `${currentWorkspace() ?? "none"}.json`);

/** The trees marked reviewed, by worktree directory. */
function readReviewed(): Record<string, string> {
  try {
    const parsed: unknown = JSON.parse(readFileSync(reviewedFile(), "utf8"));

    return isRecord(parsed) ? Object.fromEntries(Object.entries(parsed).flatMap(([k, v]): [string, string][] => (isString(v) ? [[k, v]] : []))) : {};
  } catch {
    return {};
  }
}

/** The repo's worktree root, from the current directory. */
export function repoDir(): string {
  const dir = run(["git", "rev-parse", "--show-toplevel"]).stdout;

  return dir || fail("run overbridge review from inside a repo worktree");
}

/** `review plan`: print the plan as JSON. */
export function reviewPlan(base: string | undefined, out: string | undefined): Plan {
  const dir = repoDir();
  const repo = repoOf(dir);
  const config = loadRepoConfig(dir);
  const git = (args: string[]) => run(["git", ...args], { cwd: dir });
  const pm = config.projectManagement;

  const deps: PlanDeps = {
    git,
    gh: (args) => run(["gh", ...args], { cwd: dir }),
    write: (file, text) => writeFileSync(file, text, { mode: 0o600 }),
    mkdir: (d) => {
      mkdirSync(d, { recursive: true, mode: 0o700 });

      // a plan for the same commit reuses this folder: persona results from an earlier run must not reach the aggregate
      for (const f of readdirSync(d)) if (f.endsWith(".json")) rmSync(join(d, f));
    },
    tmp: process.env.TMPDIR || tmpdir(),
    builtIn: builtInPersonas(),
    local: localPersonas(join(dir, config.review.localDir)),
    itemId: () => {
      const branch = git(["rev-parse", "--abbrev-ref", "HEAD"]).stdout;

      return pm ? providerFor(pm, dir).idFromBranch(branch) : undefined;
    },
    stackBelow: (branch) => {
      const layers = (repo ? stackOf(localStacks(repo), branch) : undefined)?.layers ?? [];
      const at = layers.findIndex((l) => l.branch === branch);

      return at > 0 ? layers[at - 1]?.branch : undefined;
    },
    worktreeTree: () => worktreeTree(dir),
    reviewedTree: () => readReviewed()[dir],
  };

  const input: PlanInput = { defaultBranch: repo ? defaultBranch(getRepo(repo)) : "main", review: config.review };

  if (base) input.base = base;

  if (out) input.out = out;

  return planReview(input, deps);
}

/** `review aggregate <dir>`: merge the persona outputs in `dir`, with the plan in `dir/plan.json`. */
export function reviewAggregate(dir: string, own: boolean | undefined): Aggregate {
  const read = (name: string) => (existsSync(join(dir, name)) ? readFileSync(join(dir, name), "utf8") : "");
  const planText = read("plan.json");
  const plan: (PlanLike & { own?: boolean }) | undefined = planText ? JSON.parse(planText) : undefined;
  const skip = new Set(["plan.json", "aggregate.json"]);

  const outputs = readdirSync(dir)
    .filter((f) => f.endsWith(".json") && !skip.has(f))
    .toSorted()
    .map((file) => ({ file, text: read(file) }));

  const input: AggregateInput = { outputs, copilot: read("copilot.jsonl"), own: own ?? plan?.own ?? false };

  if (plan) input.plan = plan;
  const result = aggregate(input);
  writeFileSync(join(dir, "aggregate.json"), `${JSON.stringify(result)}\n`);

  return result;
}

/** `review mark`: record that the worktree's tree, as it is now, has been reviewed and its fixes applied. */
export function reviewMark(): string {
  const dir = repoDir();
  const tree = run(["git", "rev-parse", "HEAD^{tree}"], { cwd: dir }).stdout;
  const dirty = run(["git", "status", "--porcelain"], { cwd: dir }).stdout !== "";
  const marked = (dirty ? worktreeTree(dir) : undefined) ?? tree;
  const file = reviewedFile();
  mkdirSync(join(file, ".."), { recursive: true });
  const tmp = `${file}.${process.pid}.tmp`;
  writeFileSync(tmp, `${JSON.stringify({ ...readReviewed(), [dir]: marked })}\n`);
  renameSync(tmp, file);

  return `${basename(dir)}: tree ${marked.slice(0, 7)} marked reviewed`;
}
