import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { agentStateFile, EndReason, sessionEndedForGood } from "../src/agent-state";
import { createReaper } from "../src/auto-remove";
import { CleanupCause, CleanupOutcome } from "../src/cleanup-log";
import { Stage } from "../src/progress";
import { stageFile } from "../src/stage-track";
import { tmuxMux } from "../src/mux";
import { beginRemoval, finishRemoval, FINISH_FLAG, Landing, type RemovalDeps } from "../src/remove";
import { cleanable, gitClean, taskWithoutCommits } from "../src/top";
import { entries, entryLines } from "../src/sidebar";
import { isRemoving, readState, REMOVING_GRACE_MS, watchState, withState, type WorkspaceState } from "../src/state";
import type { RunResult } from "../src/util";
import { checkout, createWorkspace } from "../src/commands";
import { initRoot, registerRepo } from "./helpers/register-repo";
import { tsCli } from "./helpers/new-workspace";

const CLI = join(import.meta.dir, "..", "src", "cli.ts");
const ENV_KEYS = ["OVERBRIDGE_ROOT", "OVERBRIDGE_SELF", "OVERBRIDGE_NAME", "TMUX", "XDG_CACHE_HOME", "GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL", "GIT_COMMITTER_NAME", "GIT_COMMITTER_EMAIL", "GIT_CONFIG_GLOBAL"] as const;
const saved = Object.fromEntries(ENV_KEYS.map((k) => [k, process.env[k]]));
let tmp: string;
let root: string;

function sh(cmd: string[], cwd: string) {
  const p = Bun.spawnSync({ cmd, cwd, env: process.env, stdout: "pipe", stderr: "pipe" });

  if (p.exitCode !== 0) {
    throw new Error(`${cmd.join(" ")}: ${p.stderr}`);
  }

  return p.stdout.toString().trim();
}

<<<<<<< HEAD
||||||| f80781c69
const ob = (args: string[]) => sh([process.execPath, CLI, ...args], tmp);

=======
const ob = (args: string[]) => sh(tsCli(args), tmp);

>>>>>>> origin/main
const ok = (stdout = ""): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });

/** `id|||name` rows as `tmux list-windows` prints them. */
const windows = (...tabs: [string, string][]) => tabs.map(([id, name]) => `${id}|||${name}`).join("\n");

/** Deps that record every tmux call and pretend to start a worker; `focused` is the tab tmux reports as current. */
function fakeDeps(listTabs: string, focused = "") {
  const calls: string[][] = [];
  const spawned: string[] = [];

  const deps: RemovalDeps = {
    mux: tmuxMux(
      (cmd) => {
        calls.push(cmd);

        if (cmd[1] === "list-windows") {
          return ok(listTabs);
        }

        return cmd[1] === "display-message" && focused ? ok(`${focused}\n`) : ok();
      },
      { session: "s", env: { TMUX: "0" } },
    ),
    spawnWorker: (ws) => {
      spawned.push(ws);

      return process.pid;
    },
  };

  return { deps, calls, spawned };
}

const markEmpty = (ws: string) => {
  mkdirSync(join(root, ".overbridge", "agent"), { recursive: true });
  writeFileSync(agentStateFile(ws), JSON.stringify({ state: "empty", at: Date.now() }));
};

async function until(check: () => boolean, timeoutMs = 20_000) {
  const deadline = Date.now() + timeoutMs;

  while (!check() && Date.now() < deadline) {
    await Bun.sleep(100);
  }

  return check();
}

beforeAll(() => {
  tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-remove-")));
  root = join(tmp, "workspaces");
  Object.assign(process.env, {
    OVERBRIDGE_ROOT: root,
    OVERBRIDGE_SELF: `${process.execPath} ${CLI}`,
    OVERBRIDGE_NAME: "",
    TMUX: "",
    XDG_CACHE_HOME: join(tmp, "cache"),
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
  initRoot(root);
  registerRepo("app", join(tmp, "remote.git"), undefined, root);
});

afterAll(() => {
  ENV_KEYS.forEach((k) => {
    if (saved[k] === undefined) {
      delete process.env[k];
    } else {
      process.env[k] = saved[k];
    }
  });
  rmSync(tmp, { recursive: true, force: true });
});

describe("isRemoving", () => {
  const w = (removing?: WorkspaceState["removing"]): WorkspaceState => {
    const state: WorkspaceState = { created: "", repos: {} };

    if (removing) state.removing = removing;

    return state;
  };

  const now = Date.parse("2026-01-01T00:00:00Z");
  test("unmarked is not removing", () => {
    expect(isRemoving(w(), now)).toBe(false);
  });
  test("a mark without a pid counts only within the grace period", () => {
    expect(isRemoving(w({ since: new Date(now - 1_000).toISOString() }), now)).toBe(true);
    expect(isRemoving(w({ since: new Date(now - REMOVING_GRACE_MS - 1).toISOString() }), now)).toBe(false);
  });
  test("a mark with a pid counts while that worker lives", () => {
    const old = new Date(now - 3_600_000).toISOString();
    expect(isRemoving(w({ since: old, pid: 7 }), now, () => true)).toBe(true);
    expect(isRemoving(w({ since: old, pid: 7 }), now, () => false)).toBe(false);
  });
});

describe("watchState", () => {
  test("fires soon after any state write, so every sidebar redraws together", async () => {
    let fired = 0;
    const stop = watchState(() => fired++, 10);

    try {
      // the OS watcher can take a moment to arm (macOS), and a write before that is never reported, so keep writing until one is seen
      expect(
        await until(() => {
          withState(() => undefined);

          return fired > 0;
        }, 10_000),
      ).toBe(true);
    } finally {
      stop();
    }
  });
});

describe("beginRemoval", () => {
  test("marks the workspace, starts the worker, lands on the neighbour and closes the tab by id", () => {
    createWorkspace("b1", ["app"]);
    createWorkspace("b2", ["app"]);
    const { deps, calls, spawned } = fakeDeps(windows(["@0", "@root"], ["@3", "b1"], ["@5", "b2"]));

    expect(beginRemoval("b1", { deps })).toBeUndefined();

    expect(spawned).toEqual(["b1"]);
    expect(readState().workspaces.b1!.removing?.pid).toBe(process.pid);
    expect(entries().map((e) => e.tab)).not.toContain("b1");
    expect(calls.find((c) => c[1] === "select-window")).toEqual(["tmux", "select-window", "-t", "@5"]);
    expect(calls.at(-1)).toEqual(["tmux", "kill-window", "-t", "@3"]);
    expect(beginRemoval("b1", { deps })).toBe("b1 is already being removed");
  });

  test("lands on the tab the user came from when it is given", () => {
    createWorkspace("c1", ["app"]);
    const { deps, calls } = fakeDeps(windows(["@0", "@root"], ["@5", "b2"], ["@6", "c1"]));
    beginRemoval("c1", { deps, previous: "b2" });
    expect(calls.find((c) => c[1] === "select-window")).toEqual(["tmux", "select-window", "-t", "@5"]);
  });

  test("records what started the removal, for the cleanup log", () => {
    createWorkspace("m1", ["app"]);
    markEmpty("m1");
    const { deps } = fakeDeps("");
    expect(beginRemoval("m1", { deps, cause: CleanupCause.Merged })).toBeUndefined();
    expect(readState().workspaces.m1!.removing?.cause).toBe(CleanupCause.Merged);
  });

  test("refuses every orchestration tab, the work list included", async () => {
    const { deps, calls, spawned } = fakeDeps("");
    expect(beginRemoval("@work", { deps })).toContain("orchestration tab");
    await expect(finishRemoval("@work")).rejects.toThrow("orchestration tab");
    expect(spawned).toEqual([]);
    expect(calls).toEqual([]);
    expect(readState().cleanups ?? []).toEqual([]);
  });

  test("refuses an orchestration tab without touching tmux", () => {
    const { deps, calls, spawned } = fakeDeps("");
    expect(beginRemoval("@root", { deps })).toContain("orchestration tab");
    expect(spawned).toEqual([]);
    expect(calls).toEqual([]);
  });

  test("refuses at once, without hiding anything, when a repo has uncommitted changes", () => {
    createWorkspace("d1", ["app"]);
    writeFileSync(join(root, "d1", "app", "dirty.txt"), "x");
    const { deps, calls, spawned } = fakeDeps("");
    expect(beginRemoval("d1", { deps })).toContain("uncommitted changes or unpushed commits");
    expect(readState().workspaces.d1!.removing).toBeUndefined();
    expect(spawned).toEqual([]);
    expect(calls).toEqual([]);
  });

  test("Landing.IfFocused closes another tab without pulling the user off theirs", () => {
    createWorkspace("g1", ["app"]);
    const { deps, calls } = fakeDeps(windows(["@0", "@root"], ["@7", "g1"]), "@root");
    expect(beginRemoval("g1", { deps, landing: Landing.IfFocused })).toBeUndefined();
    expect(calls.some((c) => c[1] === "select-window")).toBe(false);
    expect(calls.at(-1)).toEqual(["tmux", "kill-window", "-t", "@7"]);
  });

  test("Landing.IfFocused still lands elsewhere when the removed tab has focus", () => {
    createWorkspace("g2", ["app"]);
    const { deps, calls } = fakeDeps(windows(["@0", "@root"], ["@8", "g2"], ...entries().map((e, i): [string, string] => [`@${20 + i}`, e.tab])), "g2");
    expect(beginRemoval("g2", { deps, landing: Landing.IfFocused })).toBeUndefined();
    expect(calls.some((c) => c[1] === "select-window")).toBe(true);
    expect(calls.at(-1)).toEqual(["tmux", "kill-window", "-t", "@8"]);
  });
});

describe("a task workspace with a running session", () => {
  const busy = (ws: string) => {
    mkdirSync(join(root, ".overbridge", "agent"), { recursive: true });
    writeFileSync(agentStateFile(ws), JSON.stringify({ state: "busy", at: Date.now() }));
  };

  test("is cleanable while it has no commits, no PR and a clean tree", () => {
    createWorkspace("t1", ["app"]);
    busy("t1");
    expect(cleanable("t1")).toBe(false);
    checkout(["app", "task/t1"], "t1");
    expect(taskWithoutCommits("t1")).toBe(true);
    expect(cleanable("t1")).toBe(true);
    writeFileSync(join(root, "t1", "app", "dirty.txt"), "x");
    expect(cleanable("t1")).toBe(false);
  });

  test("a commit keeps it, even once pushed", () => {
    createWorkspace("t2", ["app"]);
    checkout(["app", "task/t2"], "t2");
    busy("t2");
    const wt = join(root, "t2", "app");
    sh(["git", "commit", "-q", "--allow-empty", "-m", "spike"], wt);
    sh(["git", "push", "-q", "origin", "task/t2"], wt);
    expect(taskWithoutCommits("t2")).toBe(false);
    expect(cleanable("t2")).toBe(false);
  });

  test("an item branch with no PR is not a task", () => {
    createWorkspace("t3", ["app"]);
    checkout(["app", "feat/9-thing"], "t3");
    busy("t3");
    expect(taskWithoutCommits("t3")).toBe(false);
    expect(cleanable("t3")).toBe(false);
  });

  test("a task branch that has a PR waits for the PR", () => {
    createWorkspace("t4", ["app"]);
    checkout(["app", "task/t4"], "t4");
    busy("t4");
    withState((s) => {
      s.workspaces.t4!.repos.app = { branch: "task/t4", pr: 7 };
    });
    expect(taskWithoutCommits("t4")).toBe(false);
  });

  test("a repo whose default branch cannot be read keeps it", () => {
    busy("t5");
    withState((s) => {
      s.workspaces.t5 = { created: "now", repos: { ghost: { branch: "task/t5" } } };
    });
    expect(taskWithoutCommits("t5")).toBe(false);
    withState((s) => {
      delete s.workspaces.t5;
    });
  });
});

describe("a session closed on purpose", () => {
  const endSession = (ws: string, reason: string) => {
    mkdirSync(join(root, ".overbridge", "agent"), { recursive: true });
    writeFileSync(agentStateFile(ws), JSON.stringify({ state: "end", at: Date.now(), reason }));
  };

  test("makes a clean workspace cleanable, without a PR", () => {
    createWorkspace("h1", ["app"]);
    expect(cleanable("h1")).toBe(false);
    endSession("h1", EndReason.PromptInputExit);
    expect(cleanable("h1")).toBe(true);
  });

  test("any other end leaves it alone", () => {
    createWorkspace("h2", ["app"]);
    endSession("h2", EndReason.Other);
    expect(cleanable("h2")).toBe(false);
  });

  test("unsaved work keeps it, until the work is gone", () => {
    createWorkspace("h3", ["app"]);
    endSession("h3", EndReason.PromptInputExit);
    const wt = join(root, "h3", "app");
    writeFileSync(join(wt, "dirty.txt"), "x");
    expect(cleanable("h3")).toBe(false);
    sh(["git", "add", "dirty.txt"], wt);
    sh(["git", "commit", "-q", "-m", "wip"], wt);
    expect(cleanable("h3")).toBe(false);
    sh(["git", "reset", "-q", "--hard", "HEAD~1"], wt);
    expect(cleanable("h3")).toBe(true);
  });

  test("never makes an orchestration tab cleanable", () => {
    endSession("@root", EndReason.PromptInputExit);
    expect(cleanable("@root")).toBe(false);
  });

  test("the sidebar reaper removes it in the background and marks a dirty one", async () => {
    createWorkspace("i1", ["app"]);
    createWorkspace("i2", ["app"]);
    endSession("i1", EndReason.PromptInputExit);
    endSession("i2", EndReason.PromptInputExit);
    writeFileSync(join(root, "i2", "app", "dirty.txt"), "x");

    const realSpawn = (ws: string) => {
      const proc = Bun.spawn({ cmd: [process.execPath, CLI, "rm", ws, `--${FINISH_FLAG}`], cwd: tmp, env: process.env, stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });
      proc.unref();

      return proc.pid;
    };

    const deps: RemovalDeps = { mux: tmuxMux(() => ok(), { session: "s", env: {} }), spawnWorker: realSpawn };
    const reap = createReaper({ endedForGood: sessionEndedForGood, gitClean, remove: (ws) => beginRemoval(ws, { landing: Landing.IfFocused, deps }), now: Date.now, openProposals: () => 0 });

    const { unsaved, faults } = reap(entries().filter((e) => e.tab === "i1" || e.tab === "i2"));

    expect([...unsaved]).toEqual(["i2"]);
    expect(faults.size).toBe(0);
    expect(entries().map((e) => e.tab)).not.toContain("i1");
    expect(await until(() => !readState().workspaces.i1)).toBe(true);
    expect(existsSync(join(root, "i1"))).toBe(false);
    expect(readState().workspaces.i2!.removing).toBeUndefined();
    expect(entryLines({ ...entries().find((e) => e.tab === "i2")!, unsaved: true }, 1, false, 80).at(-1)).toContain("ended · unsaved work");
  });
});

describe("the background worker", () => {
  /** The real worker: the CLI, detached, so it outlives this call like it outlives the closed tab. */
  const realSpawn = (ws: string) => {
    const proc = Bun.spawn({ cmd: [process.execPath, CLI, "rm", ws, `--${FINISH_FLAG}`], cwd: tmp, env: process.env, stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true });
    proc.unref();

    return proc.pid;
  };

  const noTmux = (): RemovalDeps => ({ mux: tmuxMux(() => ok(), { session: "s", env: {} }), spawnWorker: realSpawn });

  test("finishes the removal after the caller returns", async () => {
    createWorkspace("e1", ["app"]);
    markEmpty("e1");
    mkdirSync(dirname(stageFile("e1")), { recursive: true });
    writeFileSync(stageFile("e1"), JSON.stringify({ stage: Stage.Ci, at: Date.now() }));
    expect(beginRemoval("e1", { deps: noTmux() })).toBeUndefined();
    expect(existsSync(join(root, "e1"))).toBe(true);
    expect(await until(() => !readState().workspaces.e1)).toBe(true);
    expect(existsSync(join(root, "e1"))).toBe(false);
    // the worker drops the workspace from state first and appends the cleanup record in a second write
    expect(await until(() => readState().cleanups?.some((c) => c.ws === "e1") === true)).toBe(true);
    expect(readState().cleanups?.filter((c) => c.ws === "e1").map((c) => [c.outcome, c.cause, c.stage])).toEqual([[CleanupOutcome.Removed, CleanupCause.Cleanup, Stage.Ci]]);
  });

  test("a failure brings the workspace back with the error on its card and nothing removed", async () => {
    createWorkspace("f1", ["app"]);
    markEmpty("f1");
    writeFileSync(join(root, "config.yml"), "defaults:\n  hooks:\n    pre-remove: 'exit 1'\n");

    try {
      expect(beginRemoval("f1", { deps: noTmux() })).toBeUndefined();
      expect(await until(() => readState().workspaces.f1?.removeError !== undefined)).toBe(true);
    } finally {
      rmSync(join(root, "config.yml"));
    }

    const w = readState().workspaces.f1!;
    expect(w.removing).toBeUndefined();
    expect(w.removeError).toContain("pre-remove hook for f1/app failed");
    expect(Number.isNaN(Date.parse(w.removeErrorAt!))).toBe(false);
    expect(w.removeFailures).toBe(1);
    expect(existsSync(join(root, "f1", "app", ".git"))).toBe(true);
    const card = entries().find((e) => e.tab === "f1")!;
    expect(card.error).toContain("pre-remove");
    expect(entryLines(card, 1, false, 80).at(-1)).toContain("cleanup failed: a pre-remove hook");
    expect(readState().cleanups?.filter((c) => c.ws === "f1").map((c) => c.outcome)).toEqual([CleanupOutcome.Failed]);
  });

  test("a kill removes a workspace with uncommitted changes, unpushed commits and no PR", async () => {
    createWorkspace("k1", ["app"]);
    checkout(["app", "feat/77-kill"], "k1");
    const wt = join(root, "k1", "app");
    sh(["git", "commit", "-q", "--allow-empty", "-m", "unpushed"], wt);
    writeFileSync(join(wt, "dirty.txt"), "x");
    expect(beginRemoval("k1", { deps: noTmux() })).toContain("uncommitted changes or unpushed commits");
    expect(beginRemoval("k1", { deps: noTmux(), cause: CleanupCause.Kill })).toBeUndefined();
    expect(await until(() => readState().cleanups?.some((c) => c.ws === "k1") === true)).toBe(true);
    expect(readState().workspaces.k1).toBeUndefined();
    expect(existsSync(join(root, "k1"))).toBe(false);
    expect(readState().cleanups?.filter((c) => c.ws === "k1").map((c) => [c.outcome, c.cause])).toEqual([[CleanupOutcome.Removed, CleanupCause.Kill]]);
  });

  test("a new Cleanup clears the old error", () => {
    const { deps } = fakeDeps("");
    withState((s) => {
      s.workspaces.f1 = { ...s.workspaces.f1!, removeError: "old", removeErrorAt: new Date().toISOString(), removeFailures: 2 };
    });
    beginRemoval("f1", { deps });
    expect(readState().workspaces.f1!.removeError).toBeUndefined();
    expect(readState().workspaces.f1!.removeErrorAt).toBeUndefined();
    expect(readState().workspaces.f1!.removeFailures).toBe(2);
    withState((s) => {
      const { removing: _, ...rest } = s.workspaces.f1!;
      s.workspaces.f1 = rest;
    });
  });
});
