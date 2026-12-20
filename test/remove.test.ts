import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { agentStateFile, EndReason } from "../src/agent-state";
import { CleanupCause } from "../src/cleanup-log";
import { tmuxMux } from "../src/mux";
import { beginRemoval, Landing, type RemovalDeps } from "../src/remove";
import { cleanable, taskWithoutCommits } from "../src/top";
import { isRemoving, REMOVING_GRACE_MS, watchState, withState, type WorkspaceState } from "../src/state";
import type { RunResult } from "../src/util";
import { checkout } from "../src/commands";
import { initRoot, registerRepo } from "./helpers/register-repo";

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

/** What `overbridge new <ws> -r app` leaves (the Rust CLI owns it now): a detached worktree of app and a state record claiming it. */
function newWorkspace(ws: string) {
  sh(["git", "-C", join(root, ".bare", "app.git"), "worktree", "add", "-q", "--detach", join(root, ws, "app"), "main"], tmp);
  withState((s) => {
    s.workspaces[ws] = { created: new Date().toISOString(), repos: { app: {} } };
  });
}

const ok = (stdout = ""): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });

/** `id|||name` rows as `tmux list-windows` prints them. */
const windows = (...tabs: [string, string][]) => tabs.map(([id, name]) => `${id}|||${name}`).join("\n");

/** Deps that record every tmux call and every begin sent to obd (answering `refusal`); `focused` is the tab tmux reports as current. */
function fakeDeps(listTabs: string, focused = "", refusal?: string) {
  const calls: string[][] = [];
  const began: { ws: string; cause: string }[] = [];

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
    begin: (ws, cause) => {
      began.push({ ws, cause });

      return refusal;
    },
  };

  return { deps, calls, began };
}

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
  test("asks obd to begin, lands on the neighbour and closes the tab by id", () => {
    newWorkspace("b1");
    newWorkspace("b2");
    const { deps, calls, began } = fakeDeps(windows(["@0", "@root"], ["@3", "b1"], ["@5", "b2"]));

    expect(beginRemoval("b1", { deps })).toBeUndefined();

    expect(began).toEqual([{ ws: "b1", cause: "cleanup" }]);
    expect(calls.find((c) => c[1] === "select-window")).toEqual(["tmux", "select-window", "-t", "@5"]);
    expect(calls.at(-1)).toEqual(["tmux", "kill-window", "-t", "@3"]);
  });

  test("lands on the tab the user came from when it is given", () => {
    newWorkspace("c1");
    const { deps, calls } = fakeDeps(windows(["@0", "@root"], ["@5", "b2"], ["@6", "c1"]));
    beginRemoval("c1", { deps, previous: "b2" });
    expect(calls.find((c) => c[1] === "select-window")).toEqual(["tmux", "select-window", "-t", "@5"]);
  });

  test("sends what started the removal, for the cleanup log", () => {
    const { deps, began } = fakeDeps("");
    expect(beginRemoval("m1", { deps, cause: CleanupCause.Kill })).toBeUndefined();
    expect(began).toEqual([{ ws: "m1", cause: "kill" }]);
  });

  test("keeps the tab open and says why when obd refuses", () => {
    const { deps, calls } = fakeDeps(windows(["@0", "@root"], ["@3", "d1"]), "", "d1 has uncommitted changes or unpushed commits; not removing");
    expect(beginRemoval("d1", { deps })).toBe("d1 has uncommitted changes or unpushed commits; not removing");
    expect(calls.some((c) => c[1] === "select-window" || c[1] === "kill-window")).toBe(false);
  });

  test.each(["@work", "@root"])("refuses the orchestration tab %s without asking obd or touching tmux", (tab) => {
    const { deps, calls, began } = fakeDeps("");
    expect(beginRemoval(tab, { deps })).toContain("orchestration tab");
    expect(began).toEqual([]);
    expect(calls).toEqual([]);
  });

  test("Landing.IfFocused closes another tab without pulling the user off theirs", () => {
    const { deps, calls } = fakeDeps(windows(["@0", "@root"], ["@7", "g1"]), "@root");
    expect(beginRemoval("g1", { deps, landing: Landing.IfFocused })).toBeUndefined();
    expect(calls.some((c) => c[1] === "select-window")).toBe(false);
    expect(calls.at(-1)).toEqual(["tmux", "kill-window", "-t", "@7"]);
  });

  test("Landing.IfFocused still lands elsewhere when the removed tab has focus", () => {
    const { deps, calls } = fakeDeps(windows(["@0", "@root"], ["@8", "g2"], ["@9", "g3"]), "g2");
    expect(beginRemoval("g2", { deps, landing: Landing.IfFocused })).toBeUndefined();
    expect(calls.some((c) => c[1] === "select-window")).toBe(true);
    expect(calls.at(-1)).toEqual(["tmux", "kill-window", "-t", "@8"]);
  });
});

describe("beginRemoval through ob", () => {
  const withOb = (script: string, run: () => void) => {
    const fake = join(tmp, "fake-ob.sh");
    writeFileSync(fake, script, { mode: 0o755 });
    const before = process.env.OVERBRIDGE_OB;
    process.env.OVERBRIDGE_OB = fake;

    try {
      run();
    } finally {
      if (before === undefined) delete process.env.OVERBRIDGE_OB;
      else process.env.OVERBRIDGE_OB = before;
    }
  };

  test("runs `ob rm <ws> --begin --cause <cause>`", () => {
    const argsFile = join(tmp, "begin-args");
    withOb(`#!/bin/sh\necho "$@" > "${argsFile}"\n`, () => {
      expect(beginRemoval("s1", { cause: CleanupCause.Kill })).toBeUndefined();
    });
    expect(readFileSync(argsFile, "utf8").trim()).toBe("rm s1 --begin --cause kill");
  });

  test("a refusal is the words after the overbridge prefix", () => {
    withOb('#!/bin/sh\necho "overbridge: s2 has uncommitted changes or unpushed commits; not removing" >&2\nexit 1\n', () => {
      expect(beginRemoval("s2")).toBe("s2 has uncommitted changes or unpushed commits; not removing");
    });
  });

  test("a removal another frontend already began is not a refusal", () => {
    withOb('#!/bin/sh\necho "overbridge: s4 is already being removed" >&2\nexit 1\n', () => {
      expect(beginRemoval("s4")).toBeUndefined();
    });
  });

  test("a program that cannot start is said, not thrown", () => {
    const before = process.env.OVERBRIDGE_OB;
    process.env.OVERBRIDGE_OB = join(tmp, "no-such-ob");

    try {
      expect(beginRemoval("s3")).toContain("could not start the removal of s3");
    } finally {
      if (before === undefined) delete process.env.OVERBRIDGE_OB;
      else process.env.OVERBRIDGE_OB = before;
    }
  });
});

describe("a task workspace with a running session", () => {
  const busy = (ws: string) => {
    mkdirSync(join(root, ".overbridge", "agent"), { recursive: true });
    writeFileSync(agentStateFile(ws), JSON.stringify({ state: "busy", at: Date.now() }));
  };

  test("is cleanable while it has no commits, no PR and a clean tree", () => {
    newWorkspace("t1");
    busy("t1");
    expect(cleanable("t1")).toBe(false);
    checkout(["app", "task/t1"], "t1");
    expect(taskWithoutCommits("t1")).toBe(true);
    expect(cleanable("t1")).toBe(true);
    writeFileSync(join(root, "t1", "app", "dirty.txt"), "x");
    expect(cleanable("t1")).toBe(false);
  });

  test("a commit keeps it, even once pushed", () => {
    newWorkspace("t2");
    checkout(["app", "task/t2"], "t2");
    busy("t2");
    const wt = join(root, "t2", "app");
    sh(["git", "commit", "-q", "--allow-empty", "-m", "spike"], wt);
    sh(["git", "push", "-q", "origin", "task/t2"], wt);
    expect(taskWithoutCommits("t2")).toBe(false);
    expect(cleanable("t2")).toBe(false);
  });

  test("an item branch with no PR is not a task", () => {
    newWorkspace("t3");
    checkout(["app", "feat/9-thing"], "t3");
    busy("t3");
    expect(taskWithoutCommits("t3")).toBe(false);
    expect(cleanable("t3")).toBe(false);
  });

  test("a task branch that has a PR waits for the PR", () => {
    newWorkspace("t4");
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
    newWorkspace("h1");
    expect(cleanable("h1")).toBe(false);
    endSession("h1", EndReason.PromptInputExit);
    expect(cleanable("h1")).toBe(true);
  });

  test("any other end leaves it alone", () => {
    newWorkspace("h2");
    endSession("h2", EndReason.Other);
    expect(cleanable("h2")).toBe(false);
  });

  test("unsaved work keeps it, until the work is gone", () => {
    newWorkspace("h3");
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
});