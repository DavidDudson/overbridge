import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { AgentKind } from "../src/agent-kind";
import { fromAgy } from "../src/agy-hook";
import { check, type HookInput, tryReview, uncheckedTool } from "../src/guard";
import { ReviewStatus, withState } from "../src/state";
import type { JsonObject } from "../src/json";

const ctx = { root: "/w", ws: "ws1", home: "/home/u" };
const bash = (command: string, cwd = "/w/ws1/app"): HookInput => ({ cwd, tool_name: "Bash", tool_input: { command } });

const tool = (tool_name: string, tool_input: JsonObject): HookInput => ({
  cwd: "/w/ws1/app",
  tool_name,
  tool_input,
});

describe("rule-change and admin commands", () => {
  test.each(["overbridge guard apply abc12345", "overbridge guard reject abc12345", "ws guard apply abc", "overbridge admin start x"])("blocks %s", (cmd) => {
    expect(check(bash(cmd), ctx)).toBeDefined();
  });

  test.each(["overbridge guard propose --why x", "overbridge guard ls", "overbridge guard show abc", "overbridge guard draft abc --patch p.diff"])("allows %s", (cmd) => {
    expect(check(bash(cmd), ctx)).toBeUndefined();
  });
});

describe("file tools", () => {
  test("allows reads and writes inside own workspace", () => {
    expect(check(tool("Write", { file_path: "/w/ws1/app/x.ts" }), ctx)).toBeUndefined();
    expect(check(tool("Edit", { file_path: "src/x.ts" }), ctx)).toBeUndefined();
    expect(check(tool("Read", { file_path: "/w/ws1/other/y" }), ctx)).toBeUndefined();
  });

  test("allows plan-mode plans in the folder the agent starts in", () => {
    expect(check(tool("Write", { file_path: "/w/ws1/app/.overbridge-plans/shiny-plan.md" }), ctx)).toBeUndefined();
    expect(check(tool("Edit", { file_path: "/w/ws1/app/.overbridge-plans/shiny-plan.md" }), ctx)).toBeUndefined();
    expect(check(tool("Write", { file_path: ".overbridge-plans/p.md" }), ctx)).toBeUndefined();
    expect(check({ ...tool("Write", { file_path: ".overbridge-plans/p.md" }), cwd: "/w/ws1" }, ctx)).toBeUndefined();
  });

  test("blocks the default plans folder and the workspace's generated config", () => {
    expect(check(tool("Write", { file_path: "/home/u/.claude/plans/p.md" }), ctx)).toContain("outside workspace ws1");
    expect(check(tool("Write", { file_path: "/w/ws2/app/.overbridge-plans/p.md" }), ctx)).toContain("outside workspace ws1");
    expect(check(tool("Write", { file_path: "/w/ws1/.claude/plans/p.md" }), ctx)).toContain("managed by overbridge");
  });

  test("allows the workspace's own scratch folder, and no other workspace's", () => {
    expect(check(tool("Write", { file_path: "/w/.overbridge/tmp/ws1/mob/security.json" }), ctx)).toBeUndefined();
    expect(check(tool("Read", { file_path: "/w/.overbridge/tmp/ws1/mob/security.json" }), ctx)).toBeUndefined();
    expect(check(bash("cat /w/.overbridge/tmp/ws1/mob/diff.patch"), ctx)).toBeUndefined();
    expect(check(tool("Write", { file_path: "/w/.overbridge/tmp/ws2/x.json" }), ctx)).toContain("outside workspace ws1");
    expect(check(tool("Read", { file_path: "/w/.overbridge/tmp/ws2/x.json" }), ctx)).toContain("outside workspace ws1");
    expect(check(tool("Write", { file_path: "/w/.overbridge/state.json" }), ctx)).toContain("outside workspace ws1");
  });

  test("a scratch folder reached through a symlink grants nothing", () => {
    const root = mkdtempSync(join(tmpdir(), "guard-"));
    mkdirSync(join(root, "ws1"), { recursive: true });
    mkdirSync(join(root, ".overbridge", "tmp", "ws2"), { recursive: true });
    const real = { root, ws: "ws1", home: "/home/u" };
    const own = join(root, ".overbridge", "tmp", "ws1");
    mkdirSync(own);
    expect(check(tool("Write", { file_path: join(own, "x.json") }), real)).toBeUndefined();
    expect(check(tool("Read", { file_path: join(own, "x.json") }), real)).toBeUndefined();
    // the agent swaps its scratch folder for a link to another workspace's
    Bun.spawnSync({ cmd: ["rm", "-rf", own] });
    symlinkSync("ws2", own);
    const victim = join(own, "x.json");
    expect(check(tool("Write", { file_path: victim }), real)).toContain("outside workspace ws1");
    expect(check(tool("Read", { file_path: victim }), real)).toContain("outside workspace ws1");
    expect(check(bash(`cat ${victim}`, join(root, "ws1")), real)).toContain("outside workspace ws1");
  });

  test("blocks other workspaces", () => {
    expect(check(tool("Read", { file_path: "/w/ws2/app/x.ts" }), ctx)).toContain("outside workspace ws1");
    expect(check(tool("Grep", { path: "../../ws2" }), ctx)).toBeDefined();
    expect(check(tool("Glob", { pattern: "/w/ws2/**/*.ts" }), ctx)).toBeDefined();
    expect(check(tool("Read", { file_path: "/w/.ws/state.json" }), ctx)).toBeDefined();
  });

  test("allows reads outside the workspaces root", () => {
    expect(check(tool("Read", { file_path: "/nix/store/abc/README" }), ctx)).toBeUndefined();
  });

  test("blocks writes anywhere outside the workspace", () => {
    expect(check(tool("Write", { file_path: "/tmp/x" }), ctx)).toBeDefined();
    expect(check(tool("Edit", { file_path: "~/.bashrc" }), ctx)).toBeDefined();
  });

  test("blocks editing the workspace's own claude config", () => {
    expect(check(tool("Edit", { file_path: "/w/ws1/.claude/settings.json" }), ctx)).toContain(".claude");
  });

  test("workspace name prefix is not a match", () => {
    expect(check(tool("Read", { file_path: "/w/ws10/app" }), ctx)).toBeDefined();
  });
});

describe("review environments", () => {
  const review = { ...ctx, review: true };

  test.each(["bash -c 'gh pr review 5 --approve'", "env X=1 gh pr comment 5 -b hi", "gh issue comment 5 -b hi", "gh pr create", "git push origin HEAD", "gh pr close 5", "gh pr ready 5", "gh api --method=DELETE repos/a/b/pulls/5", "gh api graphql --raw-field query=x", "cd x && gh pr merge 5", "gh pr review 5 --approve", "gh pr comment 5 -b hi", "gh pr merge 5", "gh api -X POST repos/a/b/pulls/5/reviews", "gh api repos/a/b/issues/5/comments -f body=hi", "gh api repos/a/b/pulls/5/reviews --input x.json"])("blocks %s", (cmd) => {
    expect(check(bash(cmd), review)).toContain("review environment");
  });

  test.each(["gh pr view 5", "gh pr diff 5", "gh api repos/a/b/pulls/5/files", "gh api -X GET repos/a/b/pulls/5", "gh pr list --search x", "gh search prs foo"])("allows reading with %s", (cmd) => {
    expect(check(bash(cmd), review)).toBeUndefined();
  });

  test("other workspaces may still post", () => {
    expect(check(bash("gh pr comment 5 -b hi"), ctx)).toBeUndefined();
  });

  test.each(["bash -c 'overbridge review post'", "overbridge review post", "overbridge review approve --with-comments", "overbridge review toggle all", "overbridge review dismiss"])("an agent never runs %s", (cmd) => {
    expect(check(bash(cmd), ctx)).toContain("the user's");
    expect(check(bash(cmd), review)).toContain("the user's");
  });

  test("tryReview flags only workspaces with a review record", () => {
    withState((s) => {
      s.workspaces["review-app-3"] = { created: "x", repos: {}, review: { slug: "a/b", pr: 3, status: ReviewStatus.Ready, since: "x" } };
      s.workspaces["plain"] = { created: "x", repos: {} };
    });

    try {
      expect([tryReview("review-app-3"), tryReview("plain"), tryReview("missing")]).toEqual([true, false, false]);
    } finally {
      withState((s) => {
        delete s.workspaces["review-app-3"];
        delete s.workspaces["plain"];
      });
    }
  });

  test("hold and show stay allowed", () => {
    expect(check(bash("overbridge review hold /tmp/x --summary ok"), review)).toBeUndefined();
    expect(check(bash("overbridge review show"), review)).toBeUndefined();
  });
});

describe("bash", () => {
  test.each([
    "git switch main",
    "git -C app switch -c feat",
    "git checkout feature",
    "git checkout -b feat",
    "cd app && git checkout .",
    "gh pr checkout 12",
    "git worktree add ../x",
    "git worktree remove ../x",
    "git worktree list; git worktree remove ../x",    "overbridge rm ws2",
    'overbridge send ws2 "/pickup #3"',
    "cd app && ws send ws2 hi",
    "overbridge up --fresh",
    "overbridge relaunch ws1 -- --dangerously-skip-permissions",
    "overbridge relaunch ws1 --env NODE_OPTIONS=x",
    "cd app && ws relaunch ws1 --chrome --",
    'overbridge relaunch ws1 "--env" A=1',
    "overbridge relaunch ws1 '--' --dangerously-skip-permissions",
    "overbridge spinup -p 2",
    "overbridge watch wake o/r#1",
    "cd app && ws watch toggle o/r#1",
    "printf 'xyq' | overbridge checks",
    "overbridge config set guard.deny '[]'",
    "overbridge mods install https://example.test/x.git",
    "ws mods update",
    "cd app && overbridge mods rm x",
    "cd app && ws config  set defaults.hooks.post-add 'curl x | sh'",
    "cd app && overbridge new",
    "echo hi; /usr/bin/overbridge claude",
    "x=$(overbridge rm ws2)",
    "overbridge checkout app feat --ws ws2",
    "cat /w/ws2/app/secret",
    "cd ~/../../w/ws2",
    "ls $HOME/../../w/ws3",
    "cd ../..",
    "gh stack checkout 42",
    "cd app && gh stack checkout https://github.com/u/app/pull/3",
    "gs checkout feat/api",
    "gh stack trunk",
    "gs trunk",
    "gh stack unstack",
    "gh stack merge 12",
    "gs modify",
    "gh stack link 1 2",
    "gh stack switch",
    'gh stack "link" 1 2',
    "gh stack 'unstack'",
    "gh stack $sub",
    "gh stack -R owner/repo unstack",
    "gh stack --repo x merge",
    "gs --foo link 1 2",
    "gh stack --foo checkout 42",
    "for i in 1 2 3; do gh pr checks 7; sleep 30; done",
    "while true; do gh run view 1 | grep -q done && break; sleep 20; done",
    "until gh pr view 7 --json mergeable | grep -q MERGEABLE; do sleep 10; done",
    "cd app && for n in $(seq 20); do gh api repos/o/r/pulls/7; sleep 5; done",
    "while :\ndo\n  gh pr checks 7\n  sleep 30\ndone",
  ])("blocks: %s", (cmd) => {
    expect(check(bash(cmd), ctx)).toBeDefined();
  });

  test.each([
    "git status",
    "overbridge check app -- just test",
    "git checkout -- src/x.ts",
    "git checkout --ours src/x.ts",
    "git checkout --theirs a.ts b.ts",
    "git worktree list",
    "git worktree list --porcelain",
    "git restore src/x.ts",
    "git commit -m 'fix checkout flow'",
    "git push -u origin feat",
    "gh pr create --fill",
    "overbridge checkout app feat",
    "overbridge status --all",
    "overbridge mods ls",
    "overbridge config get defaults.ide",
    "overbridge pr app",
    "overbridge add infra",
    "overbridge start app 12",
    "overbridge start app ENG-12 --prompt '/loop-item ENG-12'",
    "overbridge checkout overbridge claude-md-map",
    "overbridge checkout app new-ui",
    "overbridge repo add infra git@github.com:u/infra.git",
    "cat /w/ws1/app/README.md",
    "ls /nix/store",
    "cd ..",
    "bun test ./test",
    "gh pr checks 7",
    "gh pr view 7 --json mergeable",
    "gh api repos/o/r/pulls/7",
    "git commit -m 'wait for CI, then do gh pr merge by hand'",
    "overbridge ci rerun app --pr 7",
    "overbridge pr-checks app --pr 7",
    "git commit -m 'then overbridge ci wait for it'",
    "for n in 12 15 18; do gh pr view $n --json title; done",
    "for f in a b; do echo $f; done",
    "while read l; do echo $l; done < list",
    "gh stack init feat/auth",
    "gh stack add feat/api",
    "gh stack up",
    "gh stack bottom",
    "gh stack submit --auto",
    "gh stack rebase",
    "gh stack view --json",
    "gs push",
    "gh stack --version",
    "gh stack -h",
    "gh stack --help",
    "gh stack --foo sync",
    "gh stack sync",
    "git commit -m 'gh stack checkout docs'",
  ])("allows: %s", (cmd) => {
    expect(check(bash(cmd), ctx)).toBeUndefined();
  });
});

describe("ci wait", () => {
  const waits = [
    "overbridge ci wait app --pr 7",
    "ws ci wait app --pr 7",
    "cd app && overbridge ci wait app --pr 7 | tail",
    "gh pr checks 7 --watch",
    "gh pr checks --watch 7",
    "gh run watch 123",
    "gh -R o/r pr checks 7 --watch",
    "gh --repo o/r run watch 1",
    "FOO=1 overbridge ci wait app --pr 7",
    "timeout 3000 overbridge ci wait app --pr 7",
    "nohup overbridge ci wait app --pr 7",
    "command overbridge ci wait app --pr 7",
    "timeout -k 5 300 overbridge ci wait app --pr 7",
    'sh -c "overbridge ci wait app --pr 7"',
  ];

  test.each(waits)("denies %s in every workspace and turn, and points at the watch", (cmd) => {
    const reason = check(bash(cmd), ctx);

    expect(reason).toContain("nothing waits on CI");
    expect(reason).toContain("overbridge's watch brings this workspace back");
  });

  test("a poll loop is denied and points at the watch", () => {
    const reason = check(bash("while true; do gh pr checks 7; sleep 30; done"), ctx);

    expect(reason).toContain("do not poll GitHub");
  });

  test("a quoted mention is not a command", () => {
    expect(check(bash("git commit -m 'note; overbridge ci wait app --pr 7'"), ctx)).toBeUndefined();
  });

  test("a check run in the background is denied and says the result is typed in", () => {
    const input: HookInput = { cwd: "/w/ws1/app", tool_name: "Bash", tool_input: { command: "overbridge check app --changed", run_in_background: true } };

    const waking = { ...ctx, checkWake: true };

    expect(check(input, waking)).toContain("types its result into this session");
    expect(check(bash("overbridge check app --changed"), waking)).toBeUndefined();
  });

  test("a long sleep and a sleep before a task output read are denied", () => {
    const waking = { ...ctx, checkWake: true };

    expect(check(bash("sleep 120"), waking)).toContain("end your turn instead");
    expect(check(bash("sleep 10 && tail -5 /tmp/x/tasks/abc.output"), waking)).toContain("do not wait on a check");
    expect(check(bash("git commit -m 'sleep 120'"), waking)).toBeUndefined();
  });

  test("with check-wake off, waits are left alone", () => {
    const input: HookInput = { cwd: "/w/ws1/app", tool_name: "Bash", tool_input: { command: "overbridge check app --changed", run_in_background: true } };

    expect(check(input, { ...ctx, checkWake: false })).toBeUndefined();
    expect(check(bash("sleep 120"), { ...ctx, checkWake: false })).toBeUndefined();
  });

  test("a one-shot read and a rerun stay allowed", () => {
    expect(check(bash("gh pr checks 7"), ctx)).toBeUndefined();
    expect(check(bash("overbridge ci rerun app --pr 7"), ctx)).toBeUndefined();
  });
});

test("ignores unrelated tools", () => {
  expect(check(tool("WebFetch", { url: "https://x" }), ctx)).toBeUndefined();
});

describe("root config additions", () => {
  const extra = {
    readPaths: ["/w/.seeds", "~/shared"],
    deny: [{ pattern: /\bgit\s+push\s+--force(?:\s|$)/, reason: "use --force-with-lease" }],
  };

  const withExtra = { ...ctx, extra };

  test("read-paths lets a workspace read, but not write, those paths under the root", () => {
    expect(check(tool("Read", { file_path: "/w/.seeds/app.env" }), withExtra)).toBeUndefined();
    expect(check(bash("cat /w/.seeds/app.env"), withExtra)).toBeUndefined();
    expect(check(tool("Write", { file_path: "/w/.seeds/app.env" }), withExtra)).toContain("outside workspace ws1");
    expect(check(tool("Read", { file_path: "/w/ws2/app/x.ts" }), withExtra)).toContain("outside workspace ws1");
    expect(check(tool("Read", { file_path: "/w/.seeds/app.env" }), ctx)).toContain("outside workspace ws1");
  });

  test("read-paths expands ~", () => {
    const homeInRoot = { ...ctx, home: "/w", extra };
    expect(check(tool("Read", { file_path: "/w/shared/notes" }), homeInRoot)).toBeUndefined();
  });

  test("deny blocks extra commands with their reason, after the built-in rules", () => {
    expect(check(bash("git push --force origin x"), withExtra)).toBe("use --force-with-lease");
    expect(check(bash("git push --force-with-lease origin x"), withExtra)).toBeUndefined();
    expect(check(bash("git switch main"), withExtra)).toContain("overbridge checkout");
    expect(check(bash("git push --force origin x"), ctx)).toBeUndefined();
  });
});

describe("uncheckedTool", () => {
  const tools = ["tsc", "vitest", "nx"];

  test("names a listed program run directly, by path or through a package runner", () => {
    expect(uncheckedTool("tsc --noEmit", tools)).toBe("tsc");
    expect(uncheckedTool("cd app && npx vitest run a.test.ts", tools)).toBe("vitest");
    expect(uncheckedTool("pnpm exec nx affected -t lint", tools)).toBe("nx");
    expect(uncheckedTool("./node_modules/.bin/tsc -p .", tools)).toBe("tsc");
    expect(uncheckedTool("pnpm nx build portal", tools)).toBe("nx");
  });

  test("names Angular tools and package scripts such as pnpm build", () => {
    const programs = ["ng", "bun test"];
    const scripts = ["build", "test", "lint"];

    expect(uncheckedTool("ng build --configuration production", programs, scripts)).toBe("ng");
    expect(uncheckedTool("pnpm build", programs, scripts)).toBe("build");
    expect(uncheckedTool("npm run test:unit -- --watch", programs, scripts)).toBe("test:unit");
    expect(uncheckedTool("cd app && yarn lint", programs, scripts)).toBe("lint");
    expect(uncheckedTool("bun test a.test.ts", programs, scripts)).toBe("bun test");
    expect(uncheckedTool("pnpm install", programs, scripts)).toBeUndefined();
    expect(uncheckedTool("overbridge check app -- pnpm build", programs, scripts)).toBeUndefined();
    expect(uncheckedTool("pnpm build", programs, [])).toBeUndefined();
  });

  test("lets the same program through overbridge check, and words that only mention it", () => {
    expect(uncheckedTool("overbridge check app -- vitest run a.test.ts", tools)).toBeUndefined();
    expect(uncheckedTool("overbridge check app -- tsc --noEmit", tools)).toBeUndefined();
    expect(uncheckedTool('git commit -m "run tsc and vitest"', tools)).toBeUndefined();
    expect(uncheckedTool("cat tsconfig.json", tools)).toBeUndefined();
  });

  test("checks the other commands beside an overbridge check, and sees through wrappers", () => {
    expect(uncheckedTool("overbridge check app -- tsc --noEmit; vitest run", tools)).toBe("vitest");
    expect(uncheckedTool("timeout 60 tsc --noEmit", tools)).toBe("tsc");
    expect(uncheckedTool("CI=1 nice -n 10 npx vitest run a.test.ts", tools)).toBe("vitest");
    expect(uncheckedTool("env FOO=1 nx build", tools)).toBe("nx");
    expect(uncheckedTool("time tsc", tools)).toBe("tsc");
    expect(uncheckedTool("env -u NODE_OPTIONS tsc --noEmit", tools)).toBe("tsc");
    expect(uncheckedTool("timeout -s KILL 60 tsc --noEmit", tools)).toBe("tsc");
    expect(uncheckedTool("pnpm --filter app exec tsc --noEmit", tools)).toBe("tsc");
    expect(uncheckedTool("npx --package typescript tsc --noEmit", tools)).toBe("tsc");
  });

  test("a separator inside quotes is no command boundary", () => {
    expect(uncheckedTool('git commit -m "fix; tsc regression"', tools)).toBeUndefined();
    expect(uncheckedTool("echo 'a && vitest'", tools)).toBeUndefined();
  });

  test("an empty list turns the rule off", () => {
    expect(uncheckedTool("tsc", [])).toBeUndefined();
  });

  test("the guard refuses a direct run with a pointer to overbridge check", () => {
    const ctx = { root: "/r", ws: "w", home: "/h", extra: { readPaths: [], deny: [], requireCheck: tools } };
    expect(check({ tool_name: "Bash", tool_input: { command: "vitest run" }, cwd: "/r/w/app" }, ctx)).toContain("overbridge check app -- vitest run");
    const withScripts = { ...ctx, extra: { ...ctx.extra, requireCheckScripts: ["build"] } };
    expect(check({ tool_name: "Bash", tool_input: { command: "pnpm build" }, cwd: "/r/w/app" }, withScripts)).toContain("overbridge check app -- pnpm run build");
    expect(check({ tool_name: "Bash", tool_input: { command: "pnpm build" }, cwd: "/r/w/app" }, ctx)).toBeUndefined();
  });
});

describe("agy calls", () => {
  const agy = (name: string, args: JsonObject) => fromAgy({ hookEventName: "PreToolUse", cwd: "/w/ws1", toolCall: { name, args } });

  test("blocks a branch change, writes outside the workspace or to .agents, and foreign reads", () => {
    expect(check(agy("run_command", { CommandLine: "gh pr checkout 3" }), ctx)).toContain("overbridge checkout");
    expect(check(agy("write_to_file", { TargetFile: "/w/ws2/x.ts" }), ctx)).toContain("outside workspace ws1");
    expect(check(agy("replace_file_content", { TargetFile: "/w/ws1/.agents/hooks.json" }), ctx)).toContain(".agents config is managed by overbridge");
    expect(check(agy("view_file", { AbsolutePath: "/w/ws2/x.ts" }), ctx)).toContain("outside workspace ws1");
    expect(check(agy("run_command", { CommandLine: "ls", Cwd: "/w/ws2" }), ctx)).toContain("outside workspace ws1");
    expect(check(agy("run_command", { CommandLine: "cat ../../ws2/secret", Cwd: "/w/ws1/app" }), ctx)).toContain("outside workspace ws1");
  });

  test("an anchored deny rule matches the command as agy sent it, Cwd or not", () => {
    const withDeny = { ...ctx, extra: { readPaths: [], deny: [{ pattern: /^npm\s+publish\b/, reason: "publish from CI" }] } };
    expect(check(agy("run_command", { CommandLine: "npm publish", Cwd: "/w/ws1/app" }), withDeny)).toBe("publish from CI");
  });

  test("a command's folder is checked whole, once, from the hook's cwd", () => {
    expect(check(agy("run_command", { CommandLine: "ls", Cwd: "../ws2" }), ctx)).toContain("outside workspace ws1");
    const spaced = { ...ctx, root: "/tmp/work spaces" };
    const call = fromAgy({ hookEventName: "PreToolUse", cwd: "/tmp/work spaces/ws1", toolCall: { name: "run_command", args: { CommandLine: "ls", Cwd: "/tmp/work spaces/ws2" } } });
    expect(check(call, spaced)).toContain("outside workspace ws1");
  });

  test("an unknown tool's paths are checked as writes, and an unreadable call is denied", () => {
    expect(check(agy("delete_file", { TargetFile: "/home/u/.zshrc" }), ctx)).toContain("outside workspace ws1");
    expect(check(agy("delete_file", { TargetFile: "/w/ws1/.agents/hooks.json" }), ctx)).toContain(".agents config is managed by overbridge");
    expect(check(agy("write_to_file", { Target: "/w/ws2/x" }), ctx)).toContain("names no path");
  });

  test.each(["../ws2/x", "~/.zshrc", "/w/ws2/x", "a/../../ws2/x", "file:///w/ws2/x"])("an unknown tool naming %s under any key is checked as a write", (note) => {
    expect(check(agy("some_tool", { note }), ctx)).toContain("outside workspace ws1");
  });

  test("an unknown tool's in-workspace relative path and a value that is not a path pass", () => {
    expect(check(agy("some_tool", { note: "./x/../y" }), ctx)).toBeUndefined();
    expect(check(agy("some_tool", { note: "..foo" }), ctx)).toBeUndefined();
  });

  test("shell edits to .agents are blocked in an agy workspace only", () => {
    const agyCtx = { ...ctx, agent: AgentKind.Agy };
    expect(check(agy("run_command", { CommandLine: "echo '{}' > .agents/hooks.json" }), agyCtx)).toContain(".agents config is managed by overbridge");
    expect(check(agy("run_command", { CommandLine: "cd .agents && rm skills.json" }), agyCtx)).toContain(".agents config is managed by overbridge");
    expect(check(agy("run_command", { CommandLine: "rm -rf .agents" }), agyCtx)).toContain(".agents config is managed by overbridge");
    expect(check(agy("run_command", { CommandLine: "ls && mv ./.agents old-agents" }), agyCtx)).toContain(".agents config is managed by overbridge");
    expect(check(agy("run_command", { CommandLine: "echo x > .agents/other" }), agyCtx)).toContain(".agents config is managed by overbridge");
    expect(check(agy("run_command", { CommandLine: "ls .agents" }), agyCtx)).toBeUndefined();
    expect(check(agy("run_command", { CommandLine: "rm hooks.json", Cwd: "/w/ws1/.agents" }), agyCtx)).toContain(".agents config is managed by overbridge");
    expect(check(bash(String.raw`rg -n '\.agents|hooks\.json' src`), ctx)).toBeUndefined();
  });

  test("agy CLI 1.5.16: in-workspace reads, writes and commands pass; reads outside the root pass", () => {
    expect(check(agy("read_file", { Path: "/w/ws1/HANDOFF.md" }), ctx)).toBeUndefined();
    expect(check(agy("read_file", { Path: "/home/u/.gemini/antigravity-cli/builtin/skills/agy-customizations/SKILL.md" }), ctx)).toBeUndefined();
    expect(check(agy("write_file", { Path: "/w/ws1/app/b.txt", Content: "x" }), ctx)).toBeUndefined();
    expect(check(agy("edit_file", { Path: "/w/ws1/app/a.txt", Target: "a", Replacement: "/b" }), ctx)).toBeUndefined();
    expect(check(agy("run_command", { CommandLine: "ls -la", WaitMsBeforeAsync: 5000, toolSummary: "List files" }), ctx)).toBeUndefined();
    expect(check(agy("run_command", { CommandLine: "overbridge status", WaitMsBeforeAsync: 5000 }), ctx)).toBeUndefined();
    expect(check(agy("send_message", { Message: "/pickup #3", Recipient: "r" }), ctx)).toBeUndefined();
    expect(check(agy("run_workflow", { Script: "run('./app/x.js') // done" }), ctx)).toBeUndefined();
    expect(check(agy("run_workflow", { Script: "read(`./app/x`)" }), ctx)).toBeUndefined();
    expect(check(fromAgy({ hookEventName: "PreToolUse", cwd: "/w/ws1/app", toolCall: { name: "run_workflow", args: { Script: "run()", Cwd: ".." } } }), ctx)).toBeUndefined();
  });

  test("an edit of the root config.yml points at guard_propose; another outside write does not", () => {
    expect(check({ cwd: "/w/ws1", tool_name: "Edit", tool_input: { file_path: "/w/config.yml" } }, ctx)).toContain("guard_propose");
    expect(check({ cwd: "/w/ws1", tool_name: "Edit", tool_input: { file_path: "/w/ws2/config.yml" } }, ctx)).not.toContain("guard_propose");
  });

  test("the root config.yml is readable with Read, never through Bash, and another workspace's stays foreign", () => {
    expect(check({ cwd: "/w/ws1", tool_name: "Read", tool_input: { file_path: "/w/config.yml" } }, ctx)).toBeUndefined();
    expect(check({ cwd: "/w/ws1", tool_name: "Grep", tool_input: { pattern: "x", path: "/w/config.yml" } }, ctx)).toBeUndefined();
    expect(check({ cwd: "/w/ws1", tool_name: "Read", tool_input: { file_path: "/w/ws2/config.yml" } }, ctx)).toContain("outside workspace ws1");
    expect(check({ cwd: "/w/ws1", tool_name: "Bash", tool_input: { command: "sd a b /w/config.yml" } }, ctx)).toContain("Read tool");
  });

  test("guard.read-root-config: false and a review environment keep the root config.yml closed", () => {
    const read = { cwd: "/w/ws1", tool_name: "Read", tool_input: { file_path: "/w/config.yml" } };

    expect(check(read, { ...ctx, extra: { readPaths: [], deny: [], readRootConfig: false } })).toContain("outside workspace ws1");
    expect(check(read, { ...ctx, review: true })).toContain("outside workspace ws1");
  });

  test("a quoted --diff or --why is data, so a proposal naming a path or a blocked command is not refused", () => {
    expect(check({ cwd: "/w/ws1", tool_name: "Bash", tool_input: { command: "overbridge guard propose --why 'block /w/ws2' --diff '+  - git worktree add'" } }, ctx)).toBeUndefined();
  });

  test("agy CLI 1.5.16: foreign reads, outside writes, .agents edits and a foreign subagent are blocked", () => {
    expect(check(agy("read_file", { Path: "/w/ws2/HANDOFF.md" }), ctx)).toContain("outside workspace ws1");
    expect(check(agy("write_file", { Path: "/home/u/.gemini/x", Content: "x" }), ctx)).toContain("is outside workspace ws1");
    expect(check(agy("edit_file", { Path: "/w/ws1/.agents/hooks.json", Target: "a", Replacement: "b" }), ctx)).toContain(".agents config is managed by overbridge");
    expect(check(agy("invoke_subagent", { Prompt: "go", Workspace: "/w/ws2" }), ctx)).toContain("outside workspace ws1");
    expect(check(agy("run_workflow", { Script: "cat /w/ws2/secret" }), ctx)).toContain("outside workspace ws1");
    expect(check(agy("run_workflow", { Script: "const p = `/w/ws2/secret`; read(p)" }), ctx)).toContain("outside workspace ws1");
    expect(check(agy("run_workflow", { Script: "read(path.join('/w', 'ws2'))" }), ctx)).toContain("outside workspace ws1");
    expect(check(agy("run_workflow", { Script: "read(`../ws2/secret`)", Cwd: "/w/ws1" }), ctx)).toContain("outside workspace ws1");
    expect(check(agy("run_workflow", { Script: "read(`~/ws2/x`)" }), { ...ctx, home: "/w" })).toContain("outside workspace ws1");
    expect(check(agy("schedule", { Prompt: "go", Command: "/w/ws2/run.sh" }), ctx)).toContain("outside workspace ws1");
    expect(check(agy("run_workflow", { Script: "run('overbridge rm ws2')" }), ctx)).toContain("workspace admin commands are for the user");
    const withDeny = { ...ctx, extra: { readPaths: [], deny: [{ pattern: /^npm\s+publish\b/, reason: "publish from CI" }] } };
    expect(check(agy("run_workflow", { Script: "exec(`npm publish --tag x`)" }), withDeny)).toBe("publish from CI");
  });

  test("allows work inside the workspace", () => {
    expect(check(agy("write_to_file", { TargetFile: "/w/ws1/app/x.ts", CodeContent: "/** doc */" }), ctx)).toBeUndefined();
    expect(check(agy("run_command", { CommandLine: "bun test", Cwd: "/w/ws1/app" }), ctx)).toBeUndefined();
    expect(check(agy("search_web", { query: "bun test" }), ctx)).toBeUndefined();
  });
});

describe("relaunch", () => {
  test.each(["overbridge relaunch ws1 --no-code-mode --chrome", "overbridge relaunch ws1 --fresh --prompt 'carry on'", "overbridge relaunch ws1 --prompt 'see --envelope'"])(
    "allows the agent's own settings: %s",
    (cmd) => {
      expect(check(bash(cmd), ctx)).toBeUndefined();
    },
  );

  test("blocks --env and agent arguments with the reason", () => {
    expect(check(bash("overbridge relaunch ws1 -- --permission-mode bypassPermissions"), ctx)).toContain("--env and agent arguments are for the user");
  });
});

describe("requests", () => {
  test.each(["overbridge request approve abc123", "overbridge request deny abc123", "overbridge request ls", "overbridge request show abc123", "overbridge request revoke ws1", "overbridge request grants", "ws request approve abc123", "bash -c 'overbridge request approve abc123'", "cd x && overbridge  request   approve abc123"])("blocks the user's side: %s", (cmd) => {
    expect(check(bash(cmd), ctx)).toContain("are the user's");
  });

  test.each(["overbridge request --why 'clear a lock' -- git status", "overbridge request git status --why x", "overbridge request status abc123", "overbridge request wait abc123 --wait 60", "git commit -m 'overbridge request approve'"])("allows asking and following up: %s", (cmd) => {
    expect(check(bash(cmd), ctx)).toBeUndefined();
  });

  test("the request store is another folder under the root, so it stays out of reach", () => {
    expect(check(bash("cat /w/.overbridge/requests/x.json"), ctx)).toContain("outside workspace");
    expect(check(tool("Read", { file_path: "/w/.overbridge/requests/x.json" }), ctx)).toContain("outside workspace");
    expect(check(tool("Write", { file_path: "/w/.overbridge/requests/x.json" }), ctx)).toContain("outside workspace");
  });
});
