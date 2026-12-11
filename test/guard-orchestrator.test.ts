import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { orchestrationPlansDir, root } from "../src/paths";
import { fromAgy } from "../src/agy-hook";
import { guardReason, type HookInput } from "../src/guard";
import { pickGuardLayers } from "../src/guard-config";
import { loadRootLayers } from "../src/project-config";
import type { JsonObject } from "../src/json";
import { checkOrchestrator, splitCommand, START_HINT } from "../src/guard-orchestrator";
import { ORCHESTRATOR_PROPOSE_HINT } from "../src/propose-hint";

const bash = (command: string): HookInput => ({ cwd: "/w", tool_name: "Bash", tool_input: { command } });
const tool = (tool_name: string, tool_input: JsonObject = {}): HookInput => ({ cwd: "/w", tool_name, tool_input });

describe("orchestrator: file and other tools", () => {
  test.each(["Write", "Edit", "MultiEdit", "NotebookEdit"])("blocks %s and says to start a workspace", (name) => {
    const reason = checkOrchestrator(tool(name, { file_path: "/w/ws1/app/x.ts" }));
    expect(reason).toContain("overbridge start");
    expect(reason).toContain(START_HINT);
  });

  test.each(["Write", "Edit", "MultiEdit"])("a refused %s of the root config.yml points at guard_propose; of a repo file it does not", (name) => {
    expect(checkOrchestrator(tool(name, { file_path: join(root(), "config.yml") }))).toContain(ORCHESTRATOR_PROPOSE_HINT);
    expect(checkOrchestrator(tool(name, { file_path: join(root(), "ws1/app/config.yml") }))).not.toContain(ORCHESTRATOR_PROPOSE_HINT);
  });

  test("proposals: the tools and the Bash forms that propose and read, never the user's decisions", () => {
    for (const t of ["guard_propose", "guard_draft", "guard_ls", "guard_show"]) expect(checkOrchestrator(tool("mcp__overbridge__" + t))).toBeUndefined();

    expect(checkOrchestrator(bash("overbridge guard propose --why x --diff y"))).toBeUndefined();
    expect(checkOrchestrator(bash("overbridge guard ls"))).toBeUndefined();

    for (const sub of ["apply 1234", "reject 1234"]) expect(checkOrchestrator(bash("overbridge guard " + sub))).toBeDefined();
  });

  test("a refused command naming the root config.yml points at guard_propose; a repo's config.yml does not", () => {
    expect(checkOrchestrator(bash("sd foo bar " + join(root(), "config.yml")))).toContain(ORCHESTRATOR_PROPOSE_HINT);
    expect(checkOrchestrator(bash("sd foo bar " + join(root(), "ws1/config.yml")))).not.toContain(ORCHESTRATOR_PROPOSE_HINT);
  });

  test.each(["Read", "Glob", "Grep", "LS", "WebFetch", "Agent", "Skill", "AskUserQuestion", "ListAgents", "SendMessage", "REPL", "Poll"])("allows %s", (name) => {
    expect(checkOrchestrator(tool(name, { file_path: "/w/ws2/app/secret" }))).toBeUndefined();
  });

  test("allows MCP reads and blocks MCP writes", () => {
    expect(checkOrchestrator(tool("mcp__atlassian__getJiraIssue"))).toBeUndefined();
    expect(checkOrchestrator(tool("mcp__atlassian__searchJiraIssuesUsingJql"))).toBeUndefined();
    expect(checkOrchestrator(tool("mcp__atlassian__createJiraIssue"))).toBeDefined();
    expect(checkOrchestrator(tool("mcp__atlassian__editJiraIssue"))).toBeDefined();
    expect(checkOrchestrator(tool("mcp__atlassian__transitionJiraIssue"))).toBeDefined();
  });

  test("overbridge's own tools: the orchestrator's rows only", () => {
    for (const t of ["status", "start", "send", "rm", "tab", "prs_triage", "cleanup"]) expect(checkOrchestrator(tool("mcp__overbridge__" + t))).toBeUndefined();

    for (const t of ["phase", "checkout", "pr_record", "item_create", "review_plan", "nonsense"]) expect(checkOrchestrator(tool("mcp__overbridge__" + t))).toBeDefined();
    expect(checkOrchestrator(tool("mcp__other__status"))).toBeDefined();
  });

  test("fails closed on a tool it does not know", () => {
    expect(checkOrchestrator(tool("SomeNewTool"))).toBeDefined();
    expect(checkOrchestrator({ cwd: "/w" })).toBeDefined();
  });
});

describe("orchestrator: plan-mode plans", () => {
  let tmp: string;
  const saved = process.env.OVERBRIDGE_ROOT;
  beforeAll(() => {
    tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-orch-plans-")));
    process.env.OVERBRIDGE_ROOT = tmp;
  });
  afterAll(() => {
    if (saved === undefined) delete process.env.OVERBRIDGE_ROOT;
    else process.env.OVERBRIDGE_ROOT = saved;
    rmSync(tmp, { recursive: true, force: true });
  });

  test.each(["Write", "Edit", "MultiEdit"])("allows %s inside its plans folder", (name) => {
    expect(checkOrchestrator(tool(name, { file_path: join(orchestrationPlansDir(), "p.md") }))).toBeUndefined();
  });

  test("blocks a write that escapes the plans folder, by `..` or another path", () => {
    const plans = orchestrationPlansDir();
    expect(checkOrchestrator(tool("Write", { file_path: join(plans, "..", "x.md") }))).toContain(START_HINT);
    expect(checkOrchestrator(tool("Write", { file_path: join(plans, "..", "..", "..", "ws1", "x.ts") }))).toContain(START_HINT);
    expect(checkOrchestrator(tool("Write", { file_path: "/home/u/.claude/plans/p.md" }))).toContain(START_HINT);
    expect(checkOrchestrator(tool("Write", {}))).toContain(START_HINT);
  });

  test("blocks sibling folders that only share the plans folder's name as a prefix", () => {
    const plans = orchestrationPlansDir();
    expect(checkOrchestrator(tool("Write", { file_path: join(`${plans}-evil`, "x.md") }))).toContain(START_HINT);
    expect(checkOrchestrator(tool("Write", { file_path: join(dirname(plans), "other", "x.md") }))).toContain(START_HINT);
  });

  test("resolves `~` and a path relative to the cwd", () => {
    const plans = orchestrationPlansDir();
    expect(checkOrchestrator({ cwd: plans, tool_name: "Write", tool_input: { file_path: "p.md" } })).toBeUndefined();
    expect(checkOrchestrator({ cwd: plans, tool_name: "Write", tool_input: { file_path: "../p.md" } })).toContain(START_HINT);
    expect(checkOrchestrator({ cwd: plans, tool_name: "Write", tool_input: { file_path: "~/p.md" } })).toContain(START_HINT);
  });

  describe("symlinks in the plans folder", () => {
    const plans = () => orchestrationPlansDir();
    beforeAll(() => mkdirSync(plans(), { recursive: true }));

    test("blocks a link to an existing file outside", () => {
      writeFileSync(join(tmp, "outside.md"), "");
      symlinkSync(join(tmp, "outside.md"), join(plans(), "live.md"));
      expect(checkOrchestrator(tool("Write", { file_path: join(plans(), "live.md") }))).toContain(START_HINT);
    });

    test("blocks a dangling link to a missing file outside", () => {
      symlinkSync(join(tmp, "missing", "elsewhere.md"), join(plans(), "dangling.md"));
      expect(checkOrchestrator(tool("Write", { file_path: join(plans(), "dangling.md") }))).toContain(START_HINT);
    });

    test("blocks a new file under a link to a directory outside", () => {
      mkdirSync(join(tmp, "outdir"));
      symlinkSync(join(tmp, "outdir"), join(plans(), "sub"));
      expect(checkOrchestrator(tool("Write", { file_path: join(plans(), "sub", "new.md") }))).toContain(START_HINT);
      expect(checkOrchestrator(tool("Write", { file_path: join(plans(), "sub", "a", "b.md") }))).toContain(START_HINT);
    });

    test("blocks a path below a dangling directory link", () => {
      symlinkSync(join(tmp, "nowhere"), join(plans(), "dangling-dir"));
      expect(checkOrchestrator(tool("Write", { file_path: join(plans(), "dangling-dir", "x.md") }))).toContain(START_HINT);
    });

    test("allows a link that stays inside the plans folder", () => {
      writeFileSync(join(plans(), "real.md"), "");
      symlinkSync(join(plans(), "real.md"), join(plans(), "alias.md"));
      expect(checkOrchestrator(tool("Write", { file_path: join(plans(), "alias.md") }))).toBeUndefined();
    });
  });

  test("NotebookEdit stays blocked even there", () => {
    expect(checkOrchestrator(tool("NotebookEdit", { file_path: join(orchestrationPlansDir(), "p.ipynb") }))).toContain(START_HINT);
  });
});

describe("orchestrator: bash", () => {
  test.each([
    "git commit -m x",
    "git push origin feat",
    "git switch main",
    "git checkout -b feat",
    "git reset --hard",
    "git stash",
    "git stash pop",
    "git branch feat",
    "git branch -D feat",
    "git tag v1",
    "git tag -a v1 -m x",
    "git config user.name x",
    "git remote add x y",
    "git worktree add ../x",
    "git fetch origin main:main",
    "git -c alias.st=!rm st",
    "gh pr create --fill",
    "gh pr merge 3",
    "gh pr edit 3 --title x",
    "gh issue create -t x",
    "gh issue edit 3",
    "gh issue comment 3 -b x",
    "gh api -X POST repos/u/r/issues",
    "gh api --method=PATCH repos/u/r/issues/1",
    "gh api repos/u/r/issues -f title=x",
    "gh stack push",
    "gs submit",
    "overbridge checkout app feat",
    "overbridge pr app",
    "overbridge worklist refresh",
    "overbridge worklist",
    "overbridge prs act merge u/r#3",
    "overbridge prs refresh",
    "overbridge history --json > out.json",
    "overbridge item create --title x",
    "overbridge item edit 3",
    "overbridge new x",
    "rm -rf x",
    "touch x",
    "mv a b",
    "bun test",
    "echo x > f",
    "echo x >> f",
    "cat a | tee f",
    "ls; rm f",
    "ls && rm f",
    "ls || rm f",
    "ls & rm f",
    "ls\nrm f",
    "x=$(rm f)",
    "echo `rm f`",
    "diff <(ls) <(ls a)",
    "find . -delete",
    "find . -exec rm {} ;",
    "fd x -x rm",
    "sort -o out in",
    "rg --pre ./run x",
    "echo 'unterminated",
    "FOO=1 rm x",
    "/bin/rm x",
    "xargs rm",
    "sed -i s/a/b/ f",
  ])("blocks: %s", (cmd) => {
    expect(checkOrchestrator(bash(cmd))).toContain("overbridge start");
  });

  test.each([
    "git status",
    "git -C app log --oneline -5",
    "git --no-pager diff main...HEAD",
    "git show HEAD:README.md",
    "git branch",
    "git branch -a",
    "git branch --list 'feat/*'",
    "git tag -l",
    "git remote -v",
    "git stash list",
    "git worktree list",
    "git config --get user.name",
    "git fetch origin",
    "git rev-parse --abbrev-ref HEAD",
    "gh pr list --search 90 --state open",
    "gh pr view 83 --comments",
    "gh pr checks 83",
    "gh issue view 90 --json title,body",
    "gh api repos/u/r/pulls/3",
    "gh api -X GET repos/u/r/pulls",
    "gh search issues orchestrator",
    "gh stack view",
    "overbridge status --all",
    "overbridge ahead --json",
    "overbridge whoami",
    "overbridge ps --json",
    "overbridge worktree ls",
    "overbridge worklist show",
    "overbridge prs triage --json",
    "overbridge repo ls",
    "overbridge item view 90",
    "overbridge config get commands.test",
    "overbridge start app 12",
    "overbridge start app 12 --agent agy",
    'overbridge send gh-app-12 "/pickup #3"',
    "overbridge relaunch gh-app-12 --no-code-mode --chrome",
    "overbridge model gh-app-12 opus",
    "overbridge model gh-app-12 default --force",
    "overbridge start app 12 --prompt 'file a ticket for X; then stop'",
    'overbridge start app --task file-x --prompt "file a ticket for X > Y"',
    "overbridge rm old-ws",
    "overbridge tab gh-app-12",
    "overbridge tab gh-app-12 --prompt 'carry on'",
    "overbridge go next",
    "overbridge cleanup --json",
    "overbridge history",
    "overbridge history --by repo --hours 168 --json",
    "overbridge history --hours 168 --json",
    "overbridge history --ws other --by commands",
    "overbridge cleanup --dry-run --json; overbridge rm ENG-1; overbridge rm ENG-2",
    "overbridge release app",
    "ws status",
    "cd /w/ws1/app && git log | head -5",
    "rg -n 'a|b' src 2>&1 | head",
    "ls /w > /dev/null 2>&1",
    "jq .x < file.json",
    "FOO=1 git status",
    "cat a | wc -l",
    "find . -name '*.ts'",
    "",
  ])("allows: %s", (cmd) => {
    expect(checkOrchestrator(bash(cmd))).toBeUndefined();
  });
});

describe("orchestrator: relaunch", () => {
  test.each(["overbridge relaunch ws1 -- --dangerously-skip-permissions", "overbridge relaunch ws1 --env NODE_OPTIONS=x", "overbridge relaunch ws1 --env=A=1"])("blocks: %s", (cmd) => {
    expect(checkOrchestrator(bash(cmd))).toContain("--env and agent arguments are for the user");
  });
});

describe("splitCommand", () => {
  test("keeps separators inside quotes", () => {
    expect(splitCommand(`rg 'a;b|c' && echo "x && y"`)).toEqual({ segments: [["rg", "a;b|c"], ["echo", "x && y"]] });
  });

  test("drops descriptor redirections", () => {
    expect(splitCommand("ls 2>&1 >/dev/null")).toEqual({ segments: [["ls"]] });
  });
});

describe("guardReason", () => {
  const layers = () => pickGuardLayers(loadRootLayers());
  const writeInWs = tool("Write", { file_path: "/nowhere/ws1/x.ts" });

  test("an orchestration tab gets the orchestrator guard wherever its cwd is", () => {
    expect(guardReason({ ...writeInWs, cwd: "/anywhere" }, { OVERBRIDGE_TAB: "@root", OVERBRIDGE_NAME: "" }, undefined, undefined, undefined, layers)).toContain(
      "overbridge start",
    );
  });

  test("a workspace Claude never gets the orchestrator guard, even with OVERBRIDGE_TAB inherited", () => {
    const reason = guardReason(bash("git commit -m x"), { OVERBRIDGE_TAB: "@root", OVERBRIDGE_NAME: "ws1" }, undefined, undefined, undefined, layers);
    expect(reason ?? "").not.toContain("orchestrator");
  });

  test("an agy call's own Cwd never picks the workspace: agy's cwd does", () => {
    const saved = process.env.OVERBRIDGE_NAME;
    process.env.OVERBRIDGE_NAME = "";
    mkdirSync(join(root(), "ws1"), { recursive: true });
    mkdirSync(join(root(), "ws2"), { recursive: true });

    try {
      const call = fromAgy({ hookEventName: "PreToolUse", cwd: join(root(), "ws1"), toolCall: { name: "run_workflow", args: { Script: "run()", Cwd: join(root(), "ws2") } } });
      expect(guardReason(call, {}, undefined, undefined, undefined, layers)).toContain("outside workspace ws1");
    } finally {
      process.env.OVERBRIDGE_NAME = saved;
    }
  });

  test("a loader that throws, or none, blocks a call inside a workspace", () => {
    const saved = process.env.OVERBRIDGE_NAME;
    process.env.OVERBRIDGE_NAME = "";
    mkdirSync(join(root(), "ws1"), { recursive: true });

    try {
      const call = { ...tool("Write", { file_path: join(root(), "ws1", "x.ts") }), cwd: join(root(), "ws1") };

      const broken = () => {
        throw new Error("bad config");
      };


      expect(() => guardReason(call, {}, undefined, undefined, undefined, broken)).toThrow("bad config");
      expect(() => guardReason(call, {})).toThrow("needs the root config");
    } finally {
      process.env.OVERBRIDGE_NAME = saved;
    }
  });

  test("outside any workspace and tab there is no guard", () => {
    const saved = process.env.OVERBRIDGE_NAME;
    process.env.OVERBRIDGE_NAME = "";

    try {
      expect(guardReason({ ...writeInWs, cwd: "/tmp/not-a-workspace" }, {}, undefined, undefined, undefined, layers)).toBeUndefined();
    } finally {
      process.env.OVERBRIDGE_NAME = saved;
    }
  });
});
