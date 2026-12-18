import { describe, expect, test } from "bun:test";
import { frontmatter } from "../src/persona-guard";
import { Mode, PanelSource, planReview, selectPanel, type PersonaFile, type PlanDeps, type PlanInput } from "../src/review-plan";
import { OverbridgeError, type RunResult } from "../src/util";
import { changedFiles } from "../src/persona-guard";

const ok = (stdout = ""): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });
const bad = (stdout = ""): RunResult => ({ ok: false, code: 1, stdout, stderr: "" });

const persona = (name: string, front: string, source: PanelSource = PanelSource.Built): PersonaFile => ({ name, source, path: `/p/${name}/SKILL.md`, front: frontmatter(`---\n${front}\n---\n`) });

const BUILT_IN = [
  persona("security", 'guard-files: ["**/*.ts"]'),
  persona("shell", 'guard-paths: ["**/*.sh"]\njudge-hunks: true\npanel-model: sonnet'),
  persona("pr-size", "guard-min-lines: 400\npanel-model: sonnet"),
  persona("ac-check", "guard-item: true"),
];

const PATCH = ["diff --git a/src/a.ts b/src/a.ts", "--- a/src/a.ts", "+++ b/src/a.ts", "@@ -1 +1 @@", "-old", "+new", ""].join("\n");

interface World {
  /** Answers by the command's joined args (git or gh); the first key a command starts with wins. */
  answers?: Record<string, RunResult>;
  stackBelow?: string;
  item?: string;
  reviewed?: string;
  local?: PersonaFile[];
}

function fake(w: World = {}) {
  const calls: string[] = [];
  const written = new Map<string, string>();

  const answers = new Map<string, RunResult>(Object.entries({
    "rev-parse --abbrev-ref HEAD": ok("feat/x"),
    "rev-parse HEAD^{tree}": ok("tree1"),
    "rev-parse HEAD": ok("abcdef1234567"),
    "rev-list --count origin/main..HEAD": ok("2"),
    "rev-list --count HEAD..origin/main": ok("0"),
    "diff --name-only": ok("src/a.ts"),
    "diff --stat": ok(" src/a.ts | 2 +-\n 1 file changed, 1 insertion(+), 1 deletion(-)"),
    "diff --merge-base": ok(PATCH.trimEnd()),
    "config user.email": ok("me@x"),
    "merge-base origin/main HEAD": ok("mb"),
    "log --format=%ae": ok("me@x\nme@x"),
    "status --porcelain": ok(""),
    ...w.answers,
  }));

  const answer = (kind: string) => (args: string[]): RunResult => {
    const line = args.join(" ");
    calls.push(`${kind} ${line}`);
    const key = [...answers.keys()].toSorted((a, b) => b.length - a.length).find((k) => line.startsWith(k));

    return key === undefined ? ok() : (answers.get(key) ?? ok());
  };

  const deps: PlanDeps = {
    git: answer("git"),
    gh: (args) => (args[0] === "pr" ? (w.answers?.["gh pr view"] ?? bad()) : ok()),
    write: (file, text) => void written.set(file, text),
    mkdir: () => {},
    tmp: "/tmp",
    builtIn: BUILT_IN,
    local: w.local ?? [],
    itemId: () => w.item,
    stackBelow: () => w.stackBelow,
    worktreeTree: () => "wt-tree",
    reviewedTree: () => w.reviewed,
  };

  return { deps, calls, written };
}

const input: PlanInput = { defaultBranch: "main", review: { exclude: [] } };

describe("planReview", () => {
  test("a branch on main: writes the diff once, picks the panel by guards, and records the plan", () => {
    const f = fake();
    const plan = planReview(input, f.deps);
    expect(plan.scope).toMatchObject({ base: "origin/main", mode: Mode.Branch, files: 1, branch: "feat/x", head: "abcdef1234567", tree: "tree1", dir: "/tmp/mob-feat-x-abcdef1" });
    expect(plan.size).toEqual({ lines: 2, split: false });
    const big = ["diff --git a/src/a.ts b/src/a.ts", "--- a/src/a.ts", "+++ b/src/a.ts", "@@ -1,200 +1,200 @@", ...Array.from({ length: 200 }, (_, i) => `-old${i}`), ...Array.from({ length: 200 }, (_, i) => `+new${i}`)].join("\n");
    expect(planReview(input, fake({ answers: { "diff --merge-base": ok(big) } }).deps).size).toEqual({ lines: 400, split: true });
    expect(plan.scope.stat).toContain("1 file changed");
    expect(f.written.get("/tmp/mob-feat-x-abcdef1/files.txt")).toBe("src/a.ts\n");
    expect(f.written.get("/tmp/mob-feat-x-abcdef1/diff.patch")).toContain("+new");
    expect(f.written.has("/tmp/mob-feat-x-abcdef1/plan.json")).toBe(true);
    expect(plan.personas.map((p) => p.name)).toEqual(["security"]);
    expect(plan.skipped).toEqual([
      { name: "ac-check", reason: "no work item resolves for this branch" },
      { name: "pr-size", reason: "only 2 changed lines (needs 400)" },
      { name: "shell", reason: "no changed file matches its guard" },
    ]);
    expect(plan.own).toBe(true);
    expect(plan.behind).toBeUndefined();
    expect(plan.alreadyReviewed).toBe(false);
    expect(plan.panel).toBe("guards");
    expect(f.calls).toContain("git fetch origin main --quiet");
  });

  test("someone else's commit makes the branch not own", () => {
    const f = fake({ answers: { "log --format=%ae": ok("me@x\nthem@y") } });
    expect(planReview(input, f.deps).own).toBe(false);
  });

  test("a PR on another base is diffed against it, and its Copilot comments are saved", () => {
    const f = fake({ answers: { "gh pr view": ok(JSON.stringify({ number: 7, url: "https://github.com/o/r/pull/7", baseRefName: "feat/base", isDraft: false })), "rev-list --count origin/feat/base..HEAD": ok("1"), "merge-base origin/feat/base HEAD": ok("mb") } });
    const gh = f.deps.gh;

    f.deps.gh = (args) => {
      if (args[0] === "api") return ok(`{"path":"src/a.ts","line":3,"body":"x"}`);

      return gh(args);
    };

    const plan = planReview(input, f.deps);
    expect(plan.scope.base).toBe("origin/feat/base");
    expect(plan.pr?.number).toBe(7);
    expect(plan.copilot).toBe(2);
    expect(f.written.get("/tmp/mob-feat-x-abcdef1/copilot.jsonl")).toContain('"line":3');
  });

  test("with no PR, the branch below in the stack is the base, used as the local branch", () => {
    const f = fake({ stackBelow: "feat/below", answers: { "rev-list --count feat/below..HEAD": ok("1"), "merge-base feat/below HEAD": ok("mb") } });
    expect(planReview(input, f.deps).scope.base).toBe("feat/below");
    expect(f.calls.some((c) => c.startsWith("git fetch"))).toBe(false);
  });

  test("a named base wins over the PR and the stack", () => {
    const f = fake({ stackBelow: "feat/below", answers: { "rev-list --count origin/dev..HEAD": ok("1"), "merge-base origin/dev HEAD": ok("mb") } });
    expect(planReview({ ...input, base: "origin/dev" }, f.deps).scope.base).toBe("origin/dev");
  });
});

describe("planReview, working tree and behind", () => {
  test("no commits ahead and a dirty tree reviews the working tree", () => {
    const f = fake({ answers: { "rev-list --count origin/main..HEAD": ok("0"), "status --porcelain": ok(" M src/a.ts"), "diff mb wt-tree": ok(PATCH.trimEnd()) } });
    const plan = planReview(input, f.deps);
    expect(plan.scope.mode).toBe(Mode.WorkingTree);
    expect(plan.scope.dir).toBe("/tmp/mob-feat-x-abcdef1-wt");
    expect(plan.scope.tree).toBe("wt-tree");
    expect(plan.own).toBe(true);
    expect(f.calls.find((c) => c.startsWith("git diff --name-only"))).toBe("git diff --name-only mb wt-tree");
  });

  test("a failed scope command is an error carrying stderr, not an empty plan", () => {
    const failing = (key: string) => fake({ answers: { [key]: { ok: false, code: 128, stdout: "", stderr: "fatal: bad revision" } } });
    expect(() => planReview(input, failing("rev-list --count origin/main..HEAD").deps)).toThrow("fatal: bad revision");
    expect(() => planReview(input, failing("diff --name-only").deps)).toThrow("fatal: bad revision");
    expect(() => planReview(input, failing("diff --merge-base").deps)).toThrow(OverbridgeError);
    const wt = { "rev-list --count origin/main..HEAD": ok("0"), "status --porcelain": ok(" M a") };
    expect(() => planReview(input, fake({ answers: { ...wt, "merge-base origin/main HEAD": { ok: false, code: 1, stdout: "", stderr: "no merge base" } } }).deps)).toThrow("no merge base");
  });

  test("working tree: a failed snapshot is an error, never the HEAD tree", () => {
    const f = fake({ reviewed: "tree1", answers: { "rev-list --count origin/main..HEAD": ok("0"), "status --porcelain": ok(" M a") } });
    f.deps.worktreeTree = () => undefined;
    expect(() => planReview(input, f.deps)).toThrow("snapshot");
  });

  test("an empty diff is reported as empty", () => {
    const f = fake({ answers: { "diff --name-only": ok(""), "diff --merge-base": ok("") } });
    expect(planReview(input, f.deps).empty).toBe(true);
  });

  test("behind: counts the commits and says when a merge would leave a clearly smaller diff", () => {
    const f = fake({
      answers: {
        "rev-list --count HEAD..origin/main": ok("5"),
        "diff --numstat --merge-base origin/main HEAD": ok("100\t50\ta.ts\n-\t-\tbin.png"),
        "merge-tree --write-tree origin/main HEAD": ok("treeX\nmore"),
        "diff --numstat origin/main treeX": ok("10\t5\ta.ts"),
      },
    });

    expect(planReview(input, f.deps).behind).toEqual({ count: 5, lines: 150, afterMerge: 15, mergeSmaller: true, conflicts: false });
  });

  test("behind with merge conflicts is flagged", () => {
    const f = fake({ answers: { "rev-list --count HEAD..origin/main": ok("1"), "diff --numstat": ok("1\t1\ta.ts"), "merge-tree --write-tree origin/main HEAD": bad("treeX") } });
    expect(planReview(input, f.deps).behind).toMatchObject({ count: 1, conflicts: true, mergeSmaller: false });
  });

  test("a tree already marked reviewed is reported", () => {
    expect(planReview(input, fake({ reviewed: "tree1" }).deps).alreadyReviewed).toBe(true);
    expect(planReview(input, fake({ reviewed: "other" }).deps).alreadyReviewed).toBe(false);
  });

  test("a work item enables its persona", () => {
    expect(planReview(input, fake({ item: "12" }).deps).personas.map((p) => p.name)).toContain("ac-check");
  });
});

describe("selectPanel", () => {
  const files = changedFiles(PATCH, ["src/a.ts", "run.sh"]);
  const none = { exclude: [] };

  test("models: built-in default unless it asks for sonnet; a local persona is sonnet unless it says default; judge marks hunk-judged ones", () => {
    const local = [persona("house", 'guard-files: ["**/*.ts"]', PanelSource.Local), persona("lead", 'guard-files: ["**/*.ts"]\npanel-model: default', PanelSource.Local), persona("bare", "name: x", PanelSource.Local)];
    const panel = selectPanel(none, BUILT_IN, local, files, false);
    const byName = Object.fromEntries(panel.personas.map((p) => [p.name, p]));
    expect(byName.security?.model).toBe("default");
    expect(byName.shell).toMatchObject({ model: "sonnet", judge: true });
    expect(byName.house?.model).toBe("sonnet");
    expect(byName.lead?.model).toBe("default");
    // a local persona with no guard has no machine guard: it always runs and judges for itself
    expect(byName.bare).toMatchObject({ judge: true, source: "local" });
  });

  test("a local persona replaces the built-in of the same name", () => {
    const local = [persona("security", 'guard-files: ["**/*.nope"]', PanelSource.Local)];
    const panel = selectPanel(none, BUILT_IN, local, files, false);
    expect(panel.personas.some((p) => p.name === "security")).toBe(false);
    expect(panel.skipped.find((s) => s.name === "security")?.reason).toBe("no changed file matches its guard");
  });

  test("review.personas picks the candidates, review.exclude drops after, and a typo is an error", () => {
    const panel = selectPanel({ personas: ["security", "shell"], exclude: ["shell"] }, BUILT_IN, [], files, false);
    expect(panel.from).toBe("config");
    expect(panel.personas.map((p) => p.name)).toEqual(["security"]);
    expect(panel.skipped).toEqual([{ name: "shell", reason: "review.exclude" }]);
    expect(() => selectPanel({ personas: ["secuirty"], exclude: [] }, BUILT_IN, [], files, false)).toThrow(OverbridgeError);
  });

  test("an addendum rides with the persona it extends and never runs alone", () => {
    const local = [persona("team-security", "extends: security", PanelSource.Local), persona("team-ghost", "extends: ghost", PanelSource.Local)];
    const panel = selectPanel(none, BUILT_IN, local, files, false);
    expect(panel.personas.find((p) => p.name === "security")?.addenda).toEqual(["/p/team-security/SKILL.md"]);
    expect(panel.personas.some((p) => p.name.startsWith("team-"))).toBe(false);
    expect(panel.skipped).toContainEqual({ name: "team-ghost", reason: "extends ghost, which is not a persona" });
  });

  test("an addendum's own guard widens when its persona runs; review.exclude drops the addendum", () => {
    const local = [persona("team-ac", 'extends: ac-check\nguard-paths: ["**/*.sh"]\njudge-hunks: true', PanelSource.Local)];
    const widened = selectPanel(none, BUILT_IN, local, files, false).personas.find((p) => p.name === "ac-check");
    expect(widened).toMatchObject({ judge: true, addenda: ["/p/team-ac/SKILL.md"] });
    const excluded = selectPanel({ exclude: ["team-ac"] }, BUILT_IN, local, files, false);
    expect(excluded.personas.some((p) => p.name === "ac-check")).toBe(false);
    expect(excluded.skipped).toContainEqual({ name: "team-ac", reason: "review.exclude" });
  });

  test("an addendum whose extends is malformed is skipped, never run as a reviewer", () => {
    const panel = selectPanel(none, BUILT_IN, [persona("team-x", "extends: Not A Name", PanelSource.Local)], files, false);
    expect(panel.personas.some((p) => p.name === "team-x")).toBe(false);
    expect(panel.skipped).toContainEqual({ name: "team-x", reason: "extends: expected a persona name" });
  });

  test("a retired built-in name in review.personas or review.exclude means its successor", () => {
    const builtIn = [...BUILT_IN, persona("readability", 'guard-files: ["**/*.ts"]')];
    const picked = selectPanel({ personas: ["comments", "naming", "security", "pr-size"], exclude: [] }, builtIn, [], files, false);
    expect(picked.personas.map((p) => p.name)).toEqual(["readability", "security"]);
    // excluding one of the three merged into readability keeps it; excluding all three drops it
    expect(selectPanel({ exclude: ["typing"] }, builtIn, [], files, false).personas.map((p) => p.name)).toContain("readability");
    expect(selectPanel({ exclude: ["comments", "naming", "typing"] }, builtIn, [], files, false).skipped).toContainEqual({ name: "readability", reason: "review.exclude" });
    // an addendum for a merged persona rides with its successor
    const old = [persona("team-comments", "extends: comments", PanelSource.Local)];
    expect(selectPanel(none, builtIn, old, files, false).personas.find((p) => p.name === "readability")?.addenda).toEqual(["/p/team-comments/SKILL.md"]);
    // a local persona that still has the old name is used as it is
    const local = [persona("comments", 'guard-files: ["**/*.ts"]', PanelSource.Local)];
    expect(selectPanel({ personas: ["comments"], exclude: [] }, builtIn, local, files, false).personas.map((p) => p.name)).toEqual(["comments"]);
  });

  test("code-review runs unless excluded", () => {
    expect(selectPanel(none, BUILT_IN, [], files, false).codeReview).toBe(true);
    expect(selectPanel({ exclude: ["code-review"] }, BUILT_IN, [], files, false).codeReview).toBe(false);
  });

  test("coderabbit-cli is on the panel unless disabled or excluded, and an explicit personas list leaves it out unless it names it or enabled is true", () => {
    const on = (c: Parameters<typeof selectPanel>[0]) => selectPanel(c, BUILT_IN, [], files, false).coderabbit;
    expect(on(none)).toBe(true);
    expect(on({ exclude: [], coderabbit: { enabled: false } })).toBe(false);
    expect(on({ exclude: ["coderabbit-cli"] })).toBe(false);
    expect(on({ personas: ["security"], exclude: [] })).toBe(false);
    expect(on({ personas: ["security", "coderabbit-cli"], exclude: [] })).toBe(true);
    expect(on({ personas: ["security"], exclude: [], coderabbit: { enabled: true } })).toBe(true);
    // naming it in personas is not an unknown persona, and it is never spawned as one
    expect(selectPanel({ personas: ["security", "coderabbit-cli"], exclude: [] }, BUILT_IN, [], files, false).personas.map((p) => p.name)).toEqual(["security"]);
  });
});
