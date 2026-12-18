import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { AgentKind } from "../src/agent-kind";
import { createWorkspace, removeWorkspace } from "../src/commands";
import { registerRepo } from "./helpers/register-repo";
import { scaffold } from "../src/scaffold";
import { showTab } from "../src/start";
import { readState, withState } from "../src/state";
import { tmuxMux } from "../src/mux";
import { openTab, requireTab, TabFocus, tabRetry } from "../src/tab";
import type { RunResult } from "../src/util";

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
    createWorkspace("bg-task", ["app"]);
    expect(() => requireTab("bg-task", "do it", TabFocus.Background, z.mux)).toThrow(/bg-task exists but its tab did not open.*overbridge tab bg-task --prompt 'do it'/s);
    expect(z.newTabs()).toBe(3);
    expect(readState().workspaces["bg-task"]).toBeDefined();
  });

  test("a thawed workspace's recovery command carries the handoff prompt, since the workspace is no longer iceboxed", () => {
    const z = flaky(99);
    expect(() => requireTab("ws-a", "/read-handoff", TabFocus.Foreground, z.mux, true)).toThrow(/Open it with: overbridge tab ws-a --prompt \/read-handoff$/);
  });
});

/** A workspace as a start leaves it: created with the flags, then scaffolded. */
function workspaceWith(name: string, agent?: AgentKind, zeroComments?: boolean) {
  createWorkspace(name, ["app"], agent, zeroComments);
  scaffold(name);
}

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
      workspaceWith("agy-a", AgentKind.Agy);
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
    workspaceWith("agy-d");
    expect(readState().workspaces["agy-d"]?.agent).toBe(AgentKind.Agy);

    workspaceWith("agy-c", AgentKind.Claude);
    expect(readState().workspaces["agy-c"]?.agent).toBeUndefined();
    expect(existsSync(join(tmp, "workspaces", "agy-c", "AGENTS.md"))).toBe(false);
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

describe("start --zero-comments", () => {
  const rootConfig = () => join(tmp, "workspaces", "config.yml");
  const claudeMd = (ws: string) => readFileSync(join(tmp, "workspaces", ws, "CLAUDE.md"), "utf8");
  const SECTION = "## Zero-comments mode";

  afterEach(() => rmSync(rootConfig(), { force: true }));

  test("--zero-comments stores the mode and the brief states it", () => {
    workspaceWith("zc-on", undefined, true);
    expect(readState().workspaces["zc-on"]?.zeroComments).toBe(true);
    expect(claudeMd("zc-on")).toContain(SECTION);
  });

  test("with no flag nothing is stored and the brief is unchanged", () => {
    workspaceWith("zc-unset");
    expect("zeroComments" in readState().workspaces["zc-unset"]!).toBe(false);
    expect(claudeMd("zc-unset")).not.toContain(SECTION);
  });

  test("the brief names the folder the session starts in and asks for paths, not cd", () => {
    workspaceWith("cwd-brief");
    const md = claudeMd("cwd-brief");
    expect(md).toContain(`Your session starts in \`${join(tmp, "workspaces", "cwd-brief", "app")}\``);
    expect(md).toContain("overbridge check <repo> --dir <path>");
    expect(md).not.toContain("`cd` before the call");
  });

  test("the brief asks for the narrowest check first and reruns of only what failed", () => {
    workspaceWith("narrow-brief");
    const md = claudeMd("narrow-brief");
    expect(md).toContain("Narrowest check first: run the one spec file or project you changed");
    expect(md).toContain("rerun only what failed");
  });

  test("the brief tells the agent to end its turn, not Poll in a loop, and to keep results small", () => {
    workspaceWith("wait-brief");
    const md = claudeMd("wait-brief");
    expect(md).toContain("let that result wake you instead of calling `Poll` in a loop");
    expect(md).not.toContain("ScheduleWakeup");
    expect(md).toContain("`preview(out, 2000)`");
  });

  test("the root defaults turn it on, and --no-zero-comments turns it off for one workspace", () => {
    writeFileSync(rootConfig(), "version: 1\ndefaults:\n  agent:\n    zero-comments: true\n");
    workspaceWith("zc-default");
    workspaceWith("zc-off", undefined, false);
    expect(claudeMd("zc-default")).toContain(SECTION);
    expect(readState().workspaces["zc-off"]?.zeroComments).toBe(false);
    expect(claudeMd("zc-off")).not.toContain(SECTION);
  });

  test("the generated brief is idempotent", () => {
    workspaceWith("zc-idem", undefined, true);
    const before = claudeMd("zc-idem");
    scaffold("zc-idem");
    expect(claudeMd("zc-idem")).toBe(before);
  });

});
