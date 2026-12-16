/**
 * Records the TypeScript orchestrator guard (`src/guard-orchestrator.ts`) as golden fixtures for the Rust port (`crates/ob-guard/src/orchestrator.rs`):
 * what it blocks, allows or advises for each call from an orchestration tab.
 * Run: `bun tools/record-orchestrator-fixtures.ts`. The Rust test reads `proto/fixtures/orchestrator/cases.json`;
 * `test/orchestrator-fixtures.test.ts` fails when it no longer matches what this code records.
 */
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import type { HookInput } from "../src/guard";
import { checkOrchestrator } from "../src/guard-orchestrator";
import type { NativePolicy } from "../src/native-tools";

export const FIXTURE = join(import.meta.dir, "../proto/fixtures/orchestrator/cases.json");

/** The root and home the cases run under: neither exists, so no symlink changes a path. */
const ROOT = "/w";
const HOME = "/home/u";

type Native = Pick<NativePolicy, "mode" | "allow" | "loaded">;

interface OrchestratorCtx {
  root: string;
  home: string;
  native?: Native;
}

interface Case {
  name: string;
  input: HookInput;
  native?: Native;
}

const bash = (command: string, native?: Native): Case => {
  const name = "bash " + (command.replaceAll("\n", "\\n") || "(empty)") + (native ? " " + native.mode + (native.loaded ? " loaded" : "") : "");
  const made: Case = { name, input: { hook_event_name: "PreToolUse", cwd: ROOT, tool_name: "Bash", tool_input: { command } } };

  if (native) made.native = native;

  return made;
};

const tool = (name: string | undefined, tool_input?: Record<string, string>): Case => {
  const input: HookInput = { hook_event_name: "PreToolUse", cwd: ROOT };

  if (name !== undefined) input.tool_name = name;

  if (tool_input) input.tool_input = tool_input;

  return { name: "tool " + (name ?? "(none)") + (tool_input ? " " + Object.values(tool_input).join(" ") : ""), input };
};

const COMMANDS = [
  "ls", "ls | rg foo", "git status && git log", "git push", "git -c a=b log", "git -C /x status", "git --no-pager log", "git --git-dir=/x log", "git --bare status", "git", "git branch", "git branch -d x", "git branch --list", "git branch -a",
  "git tag v1", "git tag -l", "git remote", "git remote -v", "git remote add o u", "git stash", "git stash list", "git stash show", "git worktree list", "git worktree add x", "git fetch origin", "git fetch origin a:b", "git config --get x", "git config user.name x",
  "git reflog", "git reflog show", "git reflog expire", "git log --oneline", "git commit -m x", "gh pr view 1", "gh pr merge 1", "gh pr", "gh", "gh issue list", "gh issue create", "gh api repos/x", "gh api -X POST x", "gh api -X get x", "gh api x -f a=b",
  "gh api --method=DELETE x", "gh api x --method", "gh api x --input f", "gh search issues x", "gh auth status", "gh auth login", "gh stack view", "gs view", "gs push", "overbridge status", "overbridge", "overbridge start app 1", "overbridge checkout app x",
  "overbridge relaunch --no-code-mode", "overbridge relaunch --env A=b", "overbridge relaunch -- x", "overbridge item view 1", "overbridge item create", "overbridge logs tail", "overbridge guard propose --why x", "overbridge guard apply a", "ws status", "ws rm x",
  "rg --pre x foo", "rg --pre=x foo", "rg foo", "find . -delete", "find . -name x", "find . -execdir x", "fd -x rm", "fd x", "sort -o f x", "sort --output=f x", "sort x", "echo hi > f", "echo hi >> f", "echo hi >/dev/null", "echo hi > /dev/nullx", "ls 2>&1", "ls 2>/dev/null",
  "ls >&2", "echo $(date)", "echo `date`", "echo \"`date`\"", "echo '`date`'", "cat <(ls)", "cat >(ls)", "cat < f", "cat <> f", "echo 'a", "echo \"a", "FOO=1 ls", "FOO=1", "FOO=1 BAR=2 rm x", "/usr/bin/ls", "/usr/bin/git push", "rm -rf x", "ls; rm x", "ls && rm x", "ls || rm x", "ls & rm x",
  "ls\nrm x", "ls\n\nls", "", "   ", "echo \"a\\\"b\"", "echo 'a;b' | wc", "echo héllo ünï > f", "echo 日本語 | wc", "echo a\\ b", "echo a\\", "ls -l", "ls -l", "echo \"a\\\\b\"", "cd /w && ls", "bun test", "cat /w/config.yml", "cat /w/config.yml; rm /w/config.yml", "rm /w/config.yml", "sed -i x /w/config.yml",
  "echo x > /w/config.yml", "ls /w/other-config.yml", "git status; rm config.yml", "rm /w/../w/config.yml", "rm ~/config.yml", "overbridge check app -- x", "jq . f | head -1",
];

const NATIVE_COMMANDS = ["overbridge status", "overbridge item view 5", "ws start app 1", "overbridge check app -- ls", "overbridge status; overbridge item view 5", "ls"];
const NATIVES: Native[] = [{ mode: "nudge", allow: [], loaded: true }, { mode: "ban", allow: [], loaded: true }, { mode: "ban", allow: [], loaded: false }, { mode: "ban", allow: ["status"], loaded: true }, { mode: "off", allow: [], loaded: true }];

const TOOLS_PLAIN = ["Read", "Glob", "Grep", "LS", "LSP", "WebFetch", "WebSearch", "ToolSearch", "AskUserQuestion", "TodoWrite", "Agent", "Task", "Skill", "EnterPlanMode", "ExitPlanMode", "BashOutput", "REPL", "Poll", "ListAgents", "SendMessage", "ListMcpResourcesTool", "ReadMcpResourceTool", "Write", "Edit", "MultiEdit", "NotebookEdit", "WebFetchX", "Foo", "TaskStop", "mcp__overbridge__status", "mcp__overbridge__start", "mcp__overbridge__rm", "mcp__overbridge__checkout", "mcp__overbridge__item_create", "mcp__overbridge__nope", "mcp__github__get_issue", "mcp__github__search_code", "mcp__github__create_issue", "mcp__github__Get_Issue", "mcp__x__list", "mcp__x__listing_things", "mcp__x__relist", "mcp__easel__chart", ""];

const PLANS = ROOT + "/.overbridge/orchestration/plans";

const FILE_CASES: [string, string][] = [
  ["Write", PLANS + "/p.md"], ["Edit", PLANS + "/p.md"], ["MultiEdit", PLANS + "/sub/p.md"], ["NotebookEdit", PLANS + "/p.ipynb"], ["Write", PLANS + "/../x.md"], ["Write", PLANS], ["Write", ROOT + "/x.md"], ["Write", "/home/u/x"], ["Write", "~/x"], ["Write", "plans.md"],
  ["Write", ROOT + "/config.yml"], ["Edit", ROOT + "/config.yml"], ["MultiEdit", "config.yml"], ["NotebookEdit", ROOT + "/config.yml"], ["Write", ROOT + "/../w/config.yml"], ["Read", ROOT + "/config.yml"], ["Write", ""],
];

export function cases(): Case[] {
  return [
    ...COMMANDS.map((c) => bash(c)),
    ...NATIVES.flatMap((n) => NATIVE_COMMANDS.map((c) => bash(c, n))),
    ...TOOLS_PLAIN.map((t) => tool(t === "" ? undefined : t)),
    tool("Bash"),
    ...FILE_CASES.map(([t, p]) => tool(t, { file_path: p })),
  ];
}

export function record() {
  const saved = { root: process.env.OVERBRIDGE_ROOT, home: process.env.HOME };

  process.env.OVERBRIDGE_ROOT = ROOT;
  process.env.HOME = HOME;

  try {
    return cases().map((c) => {
      const advice: string[] = [];
      const native = c.native && { policy: { ...c.native, who: "orchestrator" as const }, advise: (t: string) => advice.push(t) };
      const reason = checkOrchestrator(c.input, native);
      const expect = reason !== undefined ? { verdict: "block", reason } : advice.length ? { verdict: "nudge", context: advice.join("\n") } : { verdict: "allow" };

      const ctx: OrchestratorCtx = { root: ROOT, home: HOME };

      if (c.native) ctx.native = c.native;

      return { name: c.name, input: c.input, ctx, expect };
    });
  } finally {
    if (saved.root === undefined) delete process.env.OVERBRIDGE_ROOT;
    else process.env.OVERBRIDGE_ROOT = saved.root;

    if (saved.home === undefined) delete process.env.HOME;
    else process.env.HOME = saved.home;
  }
}

if (import.meta.main) {
  const all = record();

  writeFileSync(FIXTURE, JSON.stringify(all, null, 2) + "\n");
  console.log("recorded " + all.length + " orchestrator cases in " + FIXTURE);
}
