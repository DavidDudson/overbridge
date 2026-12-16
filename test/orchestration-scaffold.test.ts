import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { firstSessionArgs, orchestrationArgs } from "../src/commands";
import { mcpConfig, orchestratorLaunchPrompt, orchestratorPrompt, rustHookBin, rustMcpBin, scaffoldOrchestration } from "../src/scaffold";

let tmp: string;
const savedRoot = process.env.OVERBRIDGE_ROOT;

beforeAll(() => {
  tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-orch-")));
  process.env.OVERBRIDGE_ROOT = tmp;
});

afterAll(() => {
  if (savedRoot === undefined) {
    delete process.env.OVERBRIDGE_ROOT;
  } else {
    process.env.OVERBRIDGE_ROOT = savedRoot;
  }

  rmSync(tmp, { recursive: true, force: true });
});

describe("the Rust hook binary", () => {
  test.each([
    { name: "on and installed", env: { OVERBRIDGE_HOOK_BIN: "/bin/ob-hook" }, mode: "on", want: "/bin/ob-hook" },
    { name: "shadow no longer exists for the hook, so it runs the binary", env: { OVERBRIDGE_HOOK_BIN: "/bin/ob-hook" }, mode: "shadow", want: "/bin/ob-hook" },
    { name: "off means no hooks", env: { OVERBRIDGE_HOOK_BIN: "/bin/ob-hook" }, mode: "off", want: undefined },
    { name: "the kill switch still installs them: the binary honours it when it runs", env: { OVERBRIDGE_HOOK_BIN: "/bin/ob-hook", OVERBRIDGE_NO_RUST: "1" }, mode: "on", want: "/bin/ob-hook" },
    { name: "not installed means no hooks", env: { PATH: "/nonexistent" }, mode: "on", want: undefined },
  ])("$name", ({ env, mode, want }) => {
    expect(rustHookBin(env, () => mode)).toBe(want);
  });

  test("an unreadable root config means no hooks", () => {
    expect(rustHookBin({ OVERBRIDGE_HOOK_BIN: "/bin/ob-hook" }, () => { throw new Error("bad config"); })).toBeUndefined();
  });

  test("with no binary the settings carry no hooks", () => {
    const saved = process.env.PATH;
    process.env.PATH = "/nonexistent";

    try {
      expect(JSON.parse(readFileSync(scaffoldOrchestration("@none"), "utf8")).hooks).toEqual({});
    } finally {
      process.env.PATH = saved;
    }
  });

  test("the settings run it directly, with no shell wrapper", () => {
    process.env.OVERBRIDGE_HOOK_BIN = "/bin/ob-hook";

    try {
      const hooks = JSON.parse(readFileSync(scaffoldOrchestration("@rust"), "utf8")).hooks;

      expect(hooks.PreToolUse[0].hooks[0].command).toBe("/bin/ob-hook guard --record");
      expect(hooks.PreToolUse[1].hooks[0].command).toBe("/bin/ob-hook agent-gate --wait-seconds 600");
      expect(hooks.PostToolUse[0].hooks[0].command).toBe("/bin/ob-hook");
      expect(hooks.Stop[0].hooks[0].command).toBe("/bin/ob-hook");
    } finally {
      delete process.env.OVERBRIDGE_HOOK_BIN;
    }
  });
});

describe("the Rust MCP server", () => {
  test.each([
    { name: "on and installed", env: { OVERBRIDGE_OB: "/bin/ob" }, mode: "on", want: "/bin/ob" },
    { name: "shadow keeps TypeScript", env: { OVERBRIDGE_OB: "/bin/ob" }, mode: "shadow", want: undefined },
    { name: "off keeps TypeScript", env: { OVERBRIDGE_OB: "/bin/ob" }, mode: "off", want: undefined },
    { name: "the kill switch keeps TypeScript", env: { OVERBRIDGE_OB: "/bin/ob", OVERBRIDGE_NO_RUST: "1" }, mode: "on", want: undefined },
    { name: "not installed keeps TypeScript", env: { PATH: "/nonexistent" }, mode: "on", want: undefined },
  ])("$name", ({ env, mode, want }) => {
    expect(rustMcpBin(env, () => mode)).toBe(want);
  });

  test("an unreadable root config keeps TypeScript", () => {
    expect(rustMcpBin({ OVERBRIDGE_OB: "/bin/ob" }, () => { throw new Error("bad config"); })).toBeUndefined();
  });

  test("the MCP config starts the binary's mcp command, and is the TypeScript server's when it is off", () => {
    process.env.OVERBRIDGE_OB = "/bin/ob";

    try {
      expect(JSON.parse(mcpConfig()).mcpServers.overbridge).toEqual({ type: "stdio", command: "/bin/ob", args: ["mcp"] });
      writeFileSync(join(tmp, "config.yml"), "version: 1\nrust:\n  mcp: off\n");
      expect(JSON.parse(mcpConfig()).mcpServers.overbridge.command).not.toBe("/bin/ob");
    } finally {
      delete process.env.OVERBRIDGE_OB;
      rmSync(join(tmp, "config.yml"), { force: true });
    }
  });
});

describe("orchestration tab scaffolding", () => {
  beforeAll(() => {
    process.env.OVERBRIDGE_HOOK_BIN = "/bin/ob-hook";
  });

  afterAll(() => {
    delete process.env.OVERBRIDGE_HOOK_BIN;
  });

  test("its settings install the guard and name the tab, with no workspace", () => {
    const settings = JSON.parse(readFileSync(scaffoldOrchestration("@root"), "utf8"));
    expect(settings.env).toMatchObject({ OVERBRIDGE_TAB: "@root", OVERBRIDGE_NAME: "", OVERBRIDGE_ROOT: tmp });
    const preToolUse = settings.hooks.PreToolUse;
    expect(preToolUse).toHaveLength(2);
    expect(preToolUse[0].matcher).toBe("*");
    // one process decides and records the call
    expect(preToolUse[0].hooks).toHaveLength(1);
    expect(preToolUse[0].hooks[0].command).toMatch(/ guard --record$/);
    // subagents wait at the agent gate, past whose longest wait the hook may run
    expect(preToolUse[1]).toMatchObject({ matcher: "Agent|Task", hooks: [{ timeout: 630 }] });
    expect(preToolUse[1].hooks[0].command).toMatch(/ agent-gate --wait-seconds 600$/);
  });

  test("its plans are written to the meta dir, which exists and is stable across runs", () => {
    const first = readFileSync(scaffoldOrchestration("@root"), "utf8");
    const settings = JSON.parse(first);
    expect(settings.plansDirectory).toBe(join(tmp, ".overbridge", "orchestration", "plans"));
    expect(existsSync(settings.plansDirectory)).toBe(true);
    expect(readFileSync(scaffoldOrchestration("@root"), "utf8")).toBe(first);
  });

  test("its brief tells it to start a workspace with the user's request for every task", () => {
    const brief = orchestratorPrompt();
    expect(brief).toContain("never do the work yourself");
    expect(brief).toContain("overbridge start <repo> <id>`");
    expect(brief).toContain("/loop-item <id>");
    expect(brief).toContain("--no-pr");
    expect(brief).not.toContain("start-item");
    expect(brief).toContain("overbridge start <repo> --task");
    expect(brief).toContain("/pickup #<pr>");
  });

  test("its brief routes a PR to the workspace that already claims its branch before starting a new one", () => {
    const brief = orchestratorPrompt();
    expect(brief).toContain("overbridge status --all");
    expect(brief).toMatch(/do not start a\s+duplicate/);
    expect(brief).toContain("notify_when_idle: true");
    expect(brief).toContain("Only when no workspace claims the branch");
    expect(brief.indexOf("SendMessage")).toBeLessThan(brief.indexOf("overbridge item from-branch"));
  });

  test("its brief thaws an iceboxed workspace that claims the PR's branch instead of starting another", () => {
    const brief = orchestratorPrompt();
    expect(brief).toContain('overbridge thaw <workspace> --prompt "/pickup <pr-url>');
    expect(brief).toContain("never start a second workspace for a branch an iceboxed one claims");
    expect(brief.indexOf("overbridge thaw <workspace>")).toBeLessThan(brief.indexOf("overbridge item from-branch"));
  });

  test("its brief writes file references as links through the root defaults' ide, else $OVERBRIDGE_IDE", () => {
    const savedIde = process.env.OVERBRIDGE_IDE;

    try {
      delete process.env.OVERBRIDGE_IDE;
      expect(orchestratorPrompt()).not.toContain("## File references");
      process.env.OVERBRIDGE_IDE = "vscode";
      expect(orchestratorPrompt()).toContain("(vscode://file/abs/path/to/repo/AGENTS.md:268)");
      writeFileSync(join(tmp, "config.yml"), "defaults:\n  ide: zed\n");
      expect(orchestratorPrompt()).toContain("[AGENTS.md:268](zed://file/abs/path/to/repo/AGENTS.md:268) [↗](https://github.com/");
      // a root config that does not load still leaves a brief
      writeFileSync(join(tmp, "config.yml"), "defaults:\n  ide: emacs\n");
      expect(orchestratorPrompt()).toContain("(vscode://file/");
    } finally {
      rmSync(join(tmp, "config.yml"), { force: true });

      if (savedIde === undefined) {
        delete process.env.OVERBRIDGE_IDE;
      } else {
        process.env.OVERBRIDGE_IDE = savedIde;
      }
    }
  });

  test("claude starts with the settings and the brief appended to the system prompt", () => {
    const args = orchestrationArgs("/s.json", ["--resume"]);
    expect(args).toEqual(["claude", "--settings", "/s.json", "--mcp-config", mcpConfig(), "--append-system-prompt", orchestratorPrompt(), "--resume"]);
  });

  test("the orchestrator's first session triages every open PR, also when it resumes, unless given a prompt", () => {
    expect(firstSessionArgs({ tab: "@root" }, [])).toEqual(["--", orchestratorLaunchPrompt()]);
    expect(firstSessionArgs({ tab: "@root" }, ["--continue"])).toEqual(["--continue", "--", orchestratorLaunchPrompt()]);
    expect(firstSessionArgs({ tab: "@root" }, ["--", "hi"])).toEqual(["--", "hi"]);
    // `overbridge claude @root -- hi` reaches here with its `--` already stripped
    expect(firstSessionArgs({ tab: "@root" }, ["hi"])).toEqual(["hi"]);
    expect(firstSessionArgs({ tab: "@other" }, [])).toEqual([]);
    expect(orchestratorLaunchPrompt()).toContain("overbridge prs triage");
  });
});
