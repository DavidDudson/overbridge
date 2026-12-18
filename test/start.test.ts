import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { AgentKind } from "../src/agent-kind";
import { checkout, createWorkspace, removeWorkspace } from "../src/commands";
import { registerRepo } from "./helpers/register-repo";
import { scaffold } from "../src/scaffold";
import { localStacks } from "../src/stack";
import { agentFor, showTab, startStack, startTask } from "../src/start";
import { readState, withState } from "../src/state";
import { tmuxMux } from "../src/mux";
import { openTab, requireTab, TabFocus, tabRetry } from "../src/tab";
import type { RunResult } from "../src/util";
import { fakeProvider } from "./helpers/fake-provider";

let tmp: string;

tabRetry.sleep = () => {};

const saved = { ...process.env };

const sh = (cmd: string[], cwd: string) => {
  const p = Bun.spawnSync({ cmd, cwd, env: process.env, stdout: "pipe", stderr: "pipe" });

  if (p.exitCode !== 0) throw new Error(`${cmd.join(" ")}: ${p.stderr}`);
};

beforeAll(() => {
  tmp = mkdtempSync(join(tmpdir(), "overbridge-start-"));
  Object.assign(process.env, {
    OVERBRIDGE_ROOT: join(tmp, "workspaces"),
    OVERBRIDGE_NAME: "",
    GIT_AUTHOR_NAME: "t",
    GIT_AUTHOR_EMAIL: "t@t",
    GIT_COMMITTER_NAME: "t",
    GIT_COMMITTER_EMAIL: "t@t",
    GIT_CONFIG_GLOBAL: "/dev/null",
  });
  const src = join(tmp, "src");
  sh(["git", "init", "-q", "-b", "main", src], tmp);
  sh(["git", "commit", "-q", "--allow-empty", "-m", "init"], src);
  sh(["git", "clone", "-q", "--bare", src, join(tmp, "remote.git")], tmp);
  registerRepo("app", join(tmp, "remote.git"));
});

afterAll(() => {
  for (const k of Object.keys(process.env)) if (!(k in saved)) delete process.env[k];
  Object.assign(process.env, saved);
  rmSync(tmp, { recursive: true, force: true });
});

const noProblems = () => ({ errors: [], warnings: [] });

describe("start --stack", () => {
  const items = [
    { id: "31", title: "Base layer", url: "" },
    { id: "32", title: "Middle layer", url: "" },
    { id: "33", title: "Top layer", url: "" },
  ];

  const stackProvider = () => fakeProvider(items);
  const BRANCHES = ["feat/31-base-layer", "feat/32-middle-layer", "feat/33-top-layer"];
  const wtOf = (ws: string) => join(tmp, "workspaces", ws, "app");

  const git = (cwd: string, ...args: string[]) => {
    const p = Bun.spawnSync({ cmd: ["git", ...args], cwd, env: process.env, stdout: "pipe" });

    return p.stdout.toString().trim();
  };

  const ghStack = () => Bun.spawnSync({ cmd: ["gh", "stack", "--version"], stdout: "pipe", stderr: "pipe" }).exitCode === 0;
  const stackTest = ghStack() ? test : test.skip;

  stackTest("one workspace, a layer per item bottom first, claim and HEAD on the bottom", () => {
    startStack("app", ["31", "32", "33"], {}, { provider: stackProvider(), plugins: noProblems });
    const w = readState().workspaces["gh-app-31-stack"]!;
    expect(w.repos.app?.branch).toBe(BRANCHES[0]);
    expect(git(wtOf("gh-app-31-stack"), "branch", "--show-current")).toBe(BRANCHES[0]!);
    const stack = localStacks("app").find((s) => s.layers.some((l) => l.branch === BRANCHES[0]))!;
    expect(stack.layers.map((l) => l.branch)).toEqual(BRANCHES);

    // each layer sits on the one below it
    const isAncestor = (a: string, b: string) =>
      Bun.spawnSync({ cmd: ["git", "merge-base", "--is-ancestor", a, b], cwd: wtOf("gh-app-31-stack") }).exitCode === 0;

    expect(isAncestor(BRANCHES[0]!, BRANCHES[1]!)).toBe(true);
    expect(isAncestor(BRANCHES[1]!, BRANCHES[2]!)).toBe(true);
  });

  stackTest("the claim covers every layer: another workspace cannot take a middle or top one", () => {
    createWorkspace("rival", ["app"]);

    for (const b of BRANCHES.slice(1)) {
      expect(() => checkout(["app", b], "rival")).toThrow("claimed by workspace gh-app-31-stack");
    }
  });

  stackTest("an existing stack workspace is not started twice", () => {
    startStack("app", ["31", "32", "33"], {}, { provider: stackProvider(), plugins: noProblems });
    expect(Object.keys(readState().workspaces).filter((n) => n.endsWith("-stack"))).toEqual(["gh-app-31-stack"]);
  });

  stackTest("a layer claimed elsewhere refuses the whole start and leaves nothing behind", () => {
    const p = fakeProvider([
      { id: "41", title: "A", url: "" },
      { id: "42", title: "B", url: "" },
    ]);

    checkout(["app", "feat/42-b"], "rival");
    expect(() => startStack("app", ["41", "42"], {}, { provider: p, plugins: noProblems })).toThrow("claimed by workspace rival");
    expect(readState().workspaces["gh-app-41-stack"]).toBeUndefined();
    expect(git(join(tmp, "remote.git"), "branch", "--list", "feat/41-a")).toBe("");
  });

  stackTest("--name sets the workspace name", () => {
    const p = fakeProvider([
      { id: "51", title: "A", url: "" },
      { id: "52", title: "B", url: "" },
    ]);

    startStack("app", ["51", "52"], { name: "perf-one" }, { provider: p, plugins: noProblems });
    expect(readState().workspaces["perf-one"]?.repos.app?.branch).toBe("feat/51-a");
  });

  test("fewer than two items, a repeated id, a missing item or a bad name is an error and creates nothing", () => {
    const run = (ids: string[], name?: string) => startStack("app", ids, { name }, { provider: stackProvider(), plugins: noProblems, ghStack: () => true });
    expect(() => run(["31"])).toThrow("at least two items");
    expect(() => run(["31", "31"])).toThrow("listed twice");
    expect(() => run(["31", "99"])).toThrow("99: not found");
    expect(() => run(["31", "32"], "../x")).toThrow("invalid workspace name");
    expect(Object.keys(readState().workspaces)).not.toContain("../x");
  });

  test("missing gh-stack stops before anything is created", () => {
    expect(() =>
      startStack("app", ["61", "62"], {}, { provider: fakeProvider(), plugins: noProblems, ghStack: () => false }),
    ).toThrow("gh-stack is not installed");
    expect(readState().workspaces["gh-app-61-stack"]).toBeUndefined();
  });
});

/**
 * A fake tmux: `display-message` names `current` (or fails when undefined), `new-window` succeeds when `opens`,
 * and `list-windows` lists `tabs`.
 */
/** A chained tmux call (`a ; b`) as the separate commands tmux runs, each with the `tmux` word back in front. */
const unchain = (cmd: string[]): string[][] => {
  const out: string[][] = [["tmux"]];

  for (const w of cmd.slice(1)) w === ";" ? out.push(["tmux"]) : out.at(-1)!.push(w);

  return out;
};

const fakeTmux = (current: string | undefined, opens = true, tabs: string[] = []) => {
  const calls: string[][] = [];

  const one = (cmd: string[]): RunResult => {
    calls.push(cmd);
    const action = cmd[1];

    if (action === "list-windows") {
      return { ok: true, code: 0, stdout: tabs.map((n, i) => `@${i + 1}|||${n}`).join("\n"), stderr: "" };
    }

    if (action === "display-message") {
      return { ok: current !== undefined, code: current === undefined ? 1 : 0, stdout: current ?? "", stderr: "" };
    }

    if (action === "new-window") {
      return { ok: opens, code: opens ? 0 : 1, stdout: opens ? "@9" : "", stderr: opens ? "" : "no server running" };
    }

    return { ok: true, code: 0, stdout: "", stderr: "" };
  };

  const exec = (cmd: string[]): RunResult => unchain(cmd).reduce<RunResult>((_, c) => one(c), { ok: true, code: 0, stdout: "", stderr: "" });

  return {
    calls,
    exec,
    mux: tmuxMux(exec, { session: "s", env: { TMUX: "1" } }),
    /** The tmux commands that matter to a tab opening or switching, in order; the pane layout calls are left out. */
    actions: () => calls.flatMap((c) => (["list-windows", "display-message", "new-window", "select-window"].includes(c[1]!) ? [c[1]!] : [])),
    /** The `new-window` call's whole command line, which carries the tab's name and its agent's command. */
    newWindow: () => calls.find((c) => c[1] === "new-window")?.join(" ") ?? "",
  };
};

describe("start inside tmux", () => {
  test("a tab that never opens is tried three times and does not move focus", () => {
    const z = fakeTmux("mine", false);
    const r = openTab("ws-b", undefined, TabFocus.Background, z.mux);
    expect(r.ok).toBe(false);
    expect(z.actions().filter((a) => a === "new-window")).toHaveLength(3);
    expect(z.actions()).not.toContain("select-window");
  });
});

describe("a tab that fails to open", () => {
  const delays = [...tabRetry.delaysMs];
  const sleep = tabRetry.sleep;
  const sleeps: number[] = [];
  beforeAll(() => {
    tabRetry.sleep = (ms) => void sleeps.push(ms);
  });
  beforeEach(() => {
    sleeps.length = 0;
  });
  afterAll(() => {
    tabRetry.delaysMs = delays;
    tabRetry.sleep = sleep;
  });

  /** A tmux whose `new-window` fails for the first `failures` calls, as when the server is busy. */
  const flaky = (failures: number, tabsAfterFailure: string[] = []) => {
    let opens = 0;
    const calls: string[][] = [];

    const exec = (cmd: string[]): RunResult => {
      calls.push(cmd);
      const action = cmd[1];

      if (action === "new-window" && opens++ < failures) return { ok: false, code: 1, stdout: "", stderr: "no server running" };

      if (action === "list-windows") return { ok: true, code: 0, stdout: (opens > 0 ? tabsAfterFailure : []).map((n, i) => `@${i + 1}|||${n}`).join("\n"), stderr: "" };

      return { ok: true, code: 0, stdout: action === "display-message" ? "mine" : action === "new-window" ? "@9" : "", stderr: "" };
    };

    return { calls, mux: tmuxMux(exec, { session: "s", env: { TMUX: "1" } }), newTabs: () => calls.filter((c) => c[1] === "new-window").length };
  };

  test("is retried and opens once the session answers", () => {
    const z = flaky(1);
    expect(openTab("ws-a", undefined, TabFocus.Background, z.mux).ok).toBe(true);
    expect(z.newTabs()).toBe(2);
    expect(sleeps).toEqual([250]);
  });

  test("is not opened twice when the failed call had made the tab", () => {
    const z = flaky(1, ["mine", "ws-a"]);
    expect(openTab("ws-a", undefined, TabFocus.Background, z.mux).ok).toBe(true);
    expect(z.newTabs()).toBe(1);
  });

  test("a start fails after the last retry, keeps the workspace and names the command that opens its tab", () => {
    const z = flaky(99);
    expect(() => startTask("app", "bg-task", "do it", { mux: z.mux, plugins: noProblems })).toThrow(/bg-task exists but its tab did not open.*overbridge tab bg-task --prompt 'do it'/s);
    expect(z.newTabs()).toBe(3);
    expect(readState().workspaces["bg-task"]).toBeDefined();
  });

  test("a thawed workspace's recovery command carries the handoff prompt, since the workspace is no longer iceboxed", () => {
    const z = flaky(99);
    expect(() => requireTab("ws-a", "/read-handoff", TabFocus.Foreground, z.mux, true)).toThrow(/Open it with: overbridge tab ws-a --prompt \/read-handoff$/);
  });
});

describe("start --task", () => {
  test("creates a workspace named for the task, on a claimed task/<slug> branch", () => {
    startTask("app", "file-ticket", "file a ticket for X", { plugins: noProblems });
    const w = readState().workspaces["file-ticket"]!;
    expect(w.repos.app?.branch).toBe("task/file-ticket");
    expect(existsSync(join(tmp, "workspaces", "file-ticket", ".claude", "settings.json"))).toBe(true);
  });

  test("a task that already has a workspace is not started twice", () => {
    const before = Object.keys(readState().workspaces).length;
    startTask("app", "file-ticket", "file a ticket for X", { plugins: noProblems });
    expect(Object.keys(readState().workspaces).length).toBe(before);
  });

  test("an invalid slug is an error and creates nothing", () => {
    expect(() => startTask("app", "../escape", "x", { plugins: noProblems })).toThrow("invalid task name");
    expect(() => startTask("app", "@root", "x", { plugins: noProblems })).toThrow("invalid task name");
  });

  test("an empty prompt is an error", () => {
    expect(() => startTask("app", "no-prompt", "  ", { plugins: noProblems })).toThrow("needs --prompt");
    expect(readState().workspaces["no-prompt"]).toBeUndefined();
  });

  test("a task stops before any workspace exists when the plugins are missing", () => {
    const plugins = () => ({ errors: ["marketplace.json is missing"], warnings: [] });
    expect(() => startTask("app", "no-plugins", "x", { plugins })).toThrow("would not have the overbridge skills");
    expect(readState().workspaces["no-plugins"]).toBeUndefined();
  });

  test("a refused claim leaves no workspace behind", () => {
    createWorkspace("holder", ["app"]);
    checkout(["app", "task/taken"], "holder");
    expect(() => startTask("app", "taken", "x", { plugins: noProblems })).toThrow("claimed by workspace holder");
    expect(readState().workspaces["taken"]).toBeUndefined();
  });
});

describe("tabs", () => {
  test("showTab refuses a workspace being removed and opens nothing", () => {
    const z = fakeTmux("mine", true, ["mine"]);
    withState((s) => {
      s.workspaces.leaving = { created: "now", repos: {}, removing: { since: "now", pid: process.pid } };
    });
    expect(() => showTab("leaving", {}, z.mux)).toThrow("is being removed");
    expect(z.actions()).toEqual([]);
  });

  test("showTab reopens a closed tab in front with the prompt", () => {
    const z = fakeTmux("mine", true, ["mine"]);
    showTab("fresh", { prompt: "carry on" }, z.mux);
    expect(z.actions()).toEqual(["list-windows", "new-window", "select-window"]);
    expect(z.newWindow()).toContain("carry on");
  });
});

describe("start --agent", () => {
  const rootConfig = () => join(tmp, "workspaces", "config.yml");
  const agyTrusted = (): string[] => JSON.parse(readFileSync(process.env.OVERBRIDGE_AGY_SETTINGS!, "utf8")).trustedWorkspaces;

  afterEach(() => rmSync(rootConfig(), { force: true }));

  test("--agent agy stores the agent and writes the agy files in the workspace folder", () => {
    process.env.OVERBRIDGE_HOOK_BIN = "/bin/ob-hook";

    try {
      startTask("app", "agy-a", "x", { plugins: noProblems, agent: AgentKind.Agy });
    } finally {
      delete process.env.OVERBRIDGE_HOOK_BIN;
    }

    const dir = join(tmp, "workspaces", "agy-a");

    expect(readState().workspaces["agy-a"]?.agent).toBe(AgentKind.Agy);
    const agents = readFileSync(join(dir, "AGENTS.md"), "utf8");
    expect(agents.startsWith(readFileSync(join(dir, "CLAUDE.md"), "utf8"))).toBe(true);
    expect(agents).toContain("## Working directory");
    const hooks = JSON.parse(readFileSync(join(dir, ".agents", "hooks.json"), "utf8"));
    expect(Object.keys(hooks.overbridge)).toEqual(["PreToolUse", "PostToolUse", "SessionStart", "PreInvocation", "Stop"]);
    expect(existsSync(join(dir, ".agents", "skills", "read-handoff", "SKILL.md"))).toBe(true);
    expect(existsSync(join(dir, ".agents", "skills.json"))).toBe(false);
    expect(agyTrusted()).toContain(realpathSync(dir));
  });

  test("the root config's agent is the default, and a Claude workspace records none", () => {
    writeFileSync(rootConfig(), "agent: agy\n");
    startTask("app", "agy-d", "x", { plugins: noProblems });
    expect(readState().workspaces["agy-d"]?.agent).toBe(AgentKind.Agy);

    startTask("app", "agy-c", "x", { plugins: noProblems, agent: AgentKind.Claude });
    expect(readState().workspaces["agy-c"]?.agent).toBeUndefined();
    expect(existsSync(join(tmp, "workspaces", "agy-c", "AGENTS.md"))).toBe(false);
  });

  test("an existing workspace keeps its agent whatever --agent or the root config says", () => {
    expect(agentFor("agy-a", AgentKind.Claude)).toBe(AgentKind.Agy);
    expect(agentFor("agy-c", AgentKind.Agy)).toBe(AgentKind.Claude);
    expect(agentFor("not-yet", AgentKind.Agy)).toBe(AgentKind.Agy);
  });

  test("removing an agy workspace drops its trust, and a Claude removal leaves agy's settings alone", () => {
    const dir = realpathSync(join(tmp, "workspaces", "agy-a"));
    removeWorkspace("agy-a", true);
    expect(agyTrusted()).not.toContain(dir);

    const before = readFileSync(process.env.OVERBRIDGE_AGY_SETTINGS!, "utf8");
    removeWorkspace("agy-c", true);
    expect(readFileSync(process.env.OVERBRIDGE_AGY_SETTINGS!, "utf8")).toBe(before);
  });

  test("a broken agy settings file does not stop an agy workspace's removal", () => {
    writeFileSync(process.env.OVERBRIDGE_AGY_SETTINGS!, "{");
    removeWorkspace("agy-d", true);
    expect(readState().workspaces["agy-d"]).toBeUndefined();
  });
});

describe("agent-rules", () => {
  const rootConfig = () => join(tmp, "workspaces", "config.yml");
  const RULES = "agent-rules:\n  - { agent: agy, priority: [Low, Lowest], labels: [tech-debt] }\n  - { agent: agy, parent: [DEBT-1] }\n";

  const ruleItems = () =>
    fakeProvider(
      [
        { id: "DEBT-1", title: "Debt epic", url: "" },
        { id: "90", title: "Low debt", url: "" },
        { id: "91", title: "High debt", url: "" },
        { id: "92", title: "Under the debt epic", url: "" },
        { id: "93", title: "Low debt forced claude", url: "" },
        { id: "94", title: "Spike on claude", url: "" },
        { id: "95", title: "Low debt without agy skills", url: "" },
        { id: "96", title: "Low debt stack base", url: "" },
        { id: "97", title: "Plain stack top", url: "" },
      ],
      "github",
      [],
      { "92": "DEBT-1" },
      {
        "90": { priority: "low", labels: ["Tech-Debt"] },
        "91": { priority: "High", labels: ["tech-debt"] },
        "93": { priority: "Low", labels: ["tech-debt"] },
        "94": { labels: ["spike"] },
        "95": { priority: "Low", labels: ["tech-debt"] },
        "96": { priority: "Low", labels: ["tech-debt"] },
      },
    );

  afterEach(() => rmSync(rootConfig(), { force: true }));

  test("an existing workspace keeps its agent, and no rules means the item is never read", () => {
    writeFileSync(rootConfig(), RULES);
    const p = ruleItems();
    createWorkspace("rule-kept", ["app"]);
    expect(agentFor("rule-kept", undefined, { provider: p, id: "90" })).toBe(AgentKind.Claude);
    rmSync(rootConfig());
    expect(agentFor("not-yet", undefined, { provider: p, id: "90" })).toBe(AgentKind.Claude);
    expect(p.factCalls).toBe(0);
  });

  test("an item it can't read runs the default agent", () => {
    writeFileSync(rootConfig(), `agent: claude\n${RULES}`);
    expect(agentFor("not-yet", undefined, { provider: ruleItems(), id: "404" })).toBe(AgentKind.Claude);
  });

  test("a stack picks its agent from the bottom item", () => {
    writeFileSync(rootConfig(), RULES);
    const plugins = () => ({ errors: ["no skills"], warnings: [] });
    const run = () => startStack("app", ["96", "97"], { name: "debt-stack" }, { provider: ruleItems(), plugins, ghStack: () => true });

    expect(run).toThrow("the new tab's agy would not have the overbridge skills");
    expect(readState().workspaces["debt-stack"]).toBeUndefined();
  });

  const hasGhStack = Bun.spawnSync({ cmd: ["gh", "stack", "--version"], stdout: "pipe", stderr: "pipe" }).exitCode === 0;

  (hasGhStack ? test : test.skip)("a stack workspace stores the bottom item's agent", () => {
    writeFileSync(rootConfig(), RULES);
    startStack("app", ["96", "97"], { name: "debt-stack" }, { provider: ruleItems(), plugins: noProblems });
    expect(readState().workspaces["debt-stack"]?.agent).toBe(AgentKind.Agy);
  });
});

describe("start --zero-comments", () => {
  const rootConfig = () => join(tmp, "workspaces", "config.yml");
  const claudeMd = (ws: string) => readFileSync(join(tmp, "workspaces", ws, "CLAUDE.md"), "utf8");
  const SECTION = "## Zero-comments mode";

  afterEach(() => rmSync(rootConfig(), { force: true }));

  test("--zero-comments stores the mode and the brief states it", () => {
    startTask("app", "zc-on", "x", { plugins: noProblems, zeroComments: true });
    expect(readState().workspaces["zc-on"]?.zeroComments).toBe(true);
    expect(claudeMd("zc-on")).toContain(SECTION);
  });

  test("with no flag nothing is stored and the brief is unchanged", () => {
    startTask("app", "zc-unset", "x", { plugins: noProblems });
    expect("zeroComments" in readState().workspaces["zc-unset"]!).toBe(false);
    expect(claudeMd("zc-unset")).not.toContain(SECTION);
  });

  test("the brief names the folder the session starts in and asks for paths, not cd", () => {
    startTask("app", "cwd-brief", "x", { plugins: noProblems });
    const md = claudeMd("cwd-brief");
    expect(md).toContain(`Your session starts in \`${join(tmp, "workspaces", "cwd-brief", "app")}\``);
    expect(md).toContain("overbridge check <repo> --dir <path>");
    expect(md).not.toContain("`cd` before the call");
  });

  test("the brief asks for the narrowest check first and reruns of only what failed", () => {
    startTask("app", "narrow-brief", "x", { plugins: noProblems });
    const md = claudeMd("narrow-brief");
    expect(md).toContain("Narrowest check first: run the one spec file or project you changed");
    expect(md).toContain("rerun only what failed");
  });

  test("the brief tells the agent to end its turn, not Poll in a loop, and to keep results small", () => {
    startTask("app", "wait-brief", "x", { plugins: noProblems });
    const md = claudeMd("wait-brief");
    expect(md).toContain("let that result wake you instead of calling `Poll` in a loop");
    expect(md).not.toContain("ScheduleWakeup");
    expect(md).toContain("`preview(out, 2000)`");
  });

  test("the root defaults turn it on, and --no-zero-comments turns it off for one workspace", () => {
    writeFileSync(rootConfig(), "version: 1\ndefaults:\n  agent:\n    zero-comments: true\n");
    startTask("app", "zc-default", "x", { plugins: noProblems });
    startTask("app", "zc-off", "x", { plugins: noProblems, zeroComments: false });
    expect(claudeMd("zc-default")).toContain(SECTION);
    expect(readState().workspaces["zc-off"]?.zeroComments).toBe(false);
    expect(claudeMd("zc-off")).not.toContain(SECTION);
  });

  test("the generated brief is idempotent", () => {
    startTask("app", "zc-idem", "x", { plugins: noProblems, zeroComments: true });
    const before = claudeMd("zc-idem");
    scaffold("zc-idem");
    expect(claudeMd("zc-idem")).toBe(before);
  });

  test("a flag on an existing workspace changes nothing", () => {
    startTask("app", "zc-keep", "x", { plugins: noProblems, zeroComments: true });
    startTask("app", "zc-keep", "x", { plugins: noProblems, zeroComments: false });
    expect(readState().workspaces["zc-keep"]?.zeroComments).toBe(true);
  });
});
