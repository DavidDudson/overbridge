import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { AgentState } from "../src/agent-state";
import { agentStateFile } from "../src/agent-state";
import { everyClaimHasPr, REMOVE_RETRY_MAX_MS, REMOVE_RETRY_MS, type SweepDeps, sweepMerged, Verdict, type VerdictInput, verdictFor } from "../src/merge-sweep";
import { barePath } from "../src/paths";
import { entries, entryLines } from "../src/sidebar";
import { readState, RemovalBlock, withState, type WorkspaceState } from "../src/state";
import { claimSweep, MERGE_SWEEP_MS } from "../src/sweep-trigger";
import { refreshTop } from "../src/top";
import { initRoot, registerRepo } from "./helpers/register-repo";
<<<<<<< HEAD
import { createWorkspace } from "../src/commands";
||||||| f80781c69
=======
import { tsCli } from "./helpers/new-workspace";
>>>>>>> origin/main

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

const ob = (args: string[]) => sh(tsCli(args), tmp);

/** A workspace whose `app` repo sits on a branch with one commit, claimed with PR 1. Returns that commit. */
function mergedWorkspace(ws: string): string {
  createWorkspace(ws, ["app"]);
  const wt = join(root, ws, "app");
  sh(["git", "switch", "-q", "-c", `feat/${ws}`], wt);
  sh(["git", "commit", "-q", "--allow-empty", "-m", "work"], wt);
  withState((s) => {
    s.workspaces[ws]!.repos.app = { branch: `feat/${ws}`, pr: 1 };
  });

  return sh(["git", "rev-parse", "HEAD"], wt);
}

/** Cache what `refreshTop` records once every PR merged at `head`. */
function cacheMerged(ws: string, head: string, at = Date.now()) {
  mkdirSync(join(root, ".overbridge", "top"), { recursive: true });
  writeFileSync(join(root, ".overbridge", "top", `${ws}.json`), JSON.stringify({ links: [], merged: { app: head }, branches: { app: `feat/${ws}` }, at }));
}

/** Record `state` as the agent hook last wrote it `agoMs` ago. */
/** Record that the agent's current turn made `edits` edits (`<meta>/agent/<ws>.turn.json`). */
function setTurn(ws: string, edits: number) {
  mkdirSync(join(root, ".overbridge", "agent"), { recursive: true });
  writeFileSync(join(root, ".overbridge", "agent", `${ws}.turn.json`), JSON.stringify({ startedAt: Date.now() - 60_000, edits }));
}

function setAgent(ws: string, state: AgentState, agoMs = 60 * 60_000) {
  mkdirSync(join(root, ".overbridge", "agent"), { recursive: true });
  writeFileSync(agentStateFile(ws), JSON.stringify({ state, at: Date.now() - agoMs }));
}

/** Sweep deps that record refreshes and removals instead of calling `gh` or tmux. */
function recordingDeps(now = Date.now()) {
  const refreshed: string[] = [];
  const removed: string[] = [];
  const causes: Record<string, string | undefined> = {};

  const deps: SweepDeps = {
    refresh: (ws) => {
      refreshed.push(ws);
    },
    remove: (ws, cause) => {
      removed.push(ws);
      causes[ws] = cause;

      return undefined;
    },
    now,
  };

  return { deps, refreshed, removed, causes };
}

beforeAll(() => {
  tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-merge-sweep-")));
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

describe("verdictFor", () => {
  const workspace = (over: Partial<WorkspaceState> = {}): WorkspaceState => ({ created: "now", repos: { app: { branch: "feat/1", pr: 1 } }, ...over });
  const input = (over: Partial<VerdictInput> = {}): VerdictInput => ({ ws: "w1", workspace: workspace(), cache: { merged: { app: "abc" } }, clean: () => true, ...over });

  test("removes a merged, clean workspace", () => {
    expect(verdictFor(input())).toBe(Verdict.Remove);
  });

  test("keeps a workspace whose PRs have not all merged", () => {
    expect(verdictFor(input({ cache: {} }))).toBe(Verdict.Keep);
  });

  test("marks a merged workspace with unsaved work", () => {
    expect(verdictFor(input({ clean: () => false }))).toBe(Verdict.MergedUnsaved);
  });

  test("a released repo with no branch does not count as a second claim; no claim at all is kept", () => {
    expect(verdictFor(input({ workspace: workspace({ repos: { app: { branch: "feat/1", pr: 1 }, lib: {} } }) }))).toBe(Verdict.Remove);
    expect(verdictFor(input({ workspace: workspace({ repos: {} }) }))).toBe(Verdict.Keep);
  });

  test("keeps a merged, clean workspace whose agent is building something, and frees it otherwise", () => {
    expect(verdictFor(input({ agent: { working: true } }))).toBe(Verdict.Keep);
    expect(verdictFor(input({ agent: { working: false } }))).toBe(Verdict.Remove);
    expect(verdictFor(input())).toBe(Verdict.Remove);
  });

  test("keeps a workspace that holds more than one claim", () => {
    const two = workspace({ repos: { app: { branch: "feat/1", pr: 1 }, lib: { branch: "feat/2", pr: 2 } } });
    expect(verdictFor(input({ workspace: two }))).toBe(Verdict.Keep);
  });

  test("keeps a merged workspace whose proposals still wait on the user", () => {
    expect(verdictFor(input({ openProposals: 1 }))).toBe(Verdict.Keep);
  });

  test("never removes an orchestration tab", () => {
    expect(verdictFor(input({ ws: "@root" }))).toBe(Verdict.Keep);
  });

  test("keeps a workspace already being removed, or whose last removal failed", () => {
    expect(verdictFor(input({ workspace: workspace({ removing: { since: new Date().toISOString() } }) }))).toBe(Verdict.Keep);
    const now = Date.now();
    const failed = (agoMs: number, failures = 1) => workspace({ removeError: "boom", removeErrorAt: new Date(now - agoMs).toISOString(), removeFailures: failures });
    expect(verdictFor(input({ now, workspace: failed(1000) }))).toBe(Verdict.Keep);
  });

  test("a failed removal holds for exactly the retry window, doubling per failure up to the cap", () => {
    const now = Date.now();
    const failed = (agoMs: number, failures: number) => workspace({ removeError: "boom", removeErrorAt: new Date(now - agoMs).toISOString(), removeFailures: failures });
    expect(verdictFor(input({ now, workspace: failed(REMOVE_RETRY_MS - 1, 1) }))).toBe(Verdict.Keep);
    expect(verdictFor(input({ now, workspace: failed(REMOVE_RETRY_MS, 1) }))).toBe(Verdict.Remove);
    expect(verdictFor(input({ now, workspace: failed(REMOVE_RETRY_MS, 2) }))).toBe(Verdict.Keep);
    expect(verdictFor(input({ now, workspace: failed(2 * REMOVE_RETRY_MS, 2) }))).toBe(Verdict.Remove);
    expect(verdictFor(input({ now, workspace: failed(REMOVE_RETRY_MAX_MS - 1, 50) }))).toBe(Verdict.Keep);
    expect(verdictFor(input({ now, workspace: failed(REMOVE_RETRY_MAX_MS, 50) }))).toBe(Verdict.Remove);
  });

  test("retries a failed removal once the error is old, and one recorded without a time", () => {
    const now = Date.now();
    const old = workspace({ removeError: "boom", removeErrorAt: new Date(now - REMOVE_RETRY_MS - 1).toISOString() });
    expect(verdictFor(input({ now, workspace: old }))).toBe(Verdict.Remove);
    expect(verdictFor(input({ now, workspace: workspace({ removeError: "boom" }) }))).toBe(Verdict.Remove);
  });
});

describe("everyClaimHasPr", () => {
  const w = (repos: WorkspaceState["repos"]): WorkspaceState => ({ created: "now", repos });

  test("needs at least one claimed branch, each with a PR", () => {
    expect(everyClaimHasPr(w({}))).toBe(false);
    expect(everyClaimHasPr(w({ a: { branch: "x" } }))).toBe(false);
    expect(everyClaimHasPr(w({ a: { branch: "x", pr: 1 }, b: { branch: "y" } }))).toBe(false);
    expect(everyClaimHasPr(w({ a: { branch: "x", pr: 1 } }))).toBe(true);
  });

  test("ignores released repos, which hold no branch", () => {
    expect(everyClaimHasPr(w({ a: { branch: "x", pr: 1 }, b: {} }))).toBe(true);
  });
});

describe("sweepMerged", () => {
  test("removes a merged, clean workspace with an idle agent, using the fresh cache without a refresh", () => {
    cacheMerged("m1", mergedWorkspace("m1"));
    setAgent("m1", "idle");
    const { deps, refreshed, removed } = recordingDeps();
    expect(sweepMerged(deps).m1).toBe(Verdict.Remove);
    expect(refreshed).not.toContain("m1");
    expect(removed).toEqual(["m1"]);
  });

  test("refreshes a cache older than the sweep interval first", () => {
    const now = Date.now();
    cacheMerged("m2", mergedWorkspace("m2"), now - MERGE_SWEEP_MS);
    const { deps, refreshed } = recordingDeps(now);
    sweepMerged(deps);
    expect(refreshed).toContain("m2");
  });

  test("keeps a merged workspace with unsaved work, marks its card, and clears the mark once the work is gone", () => {
    const head = mergedWorkspace("m3");
    cacheMerged("m3", head);
    const wt = join(root, "m3", "app");
    writeFileSync(join(wt, "scratch.txt"), "x");
    const first = recordingDeps();
    expect(sweepMerged(first.deps).m3).toBe(Verdict.MergedUnsaved);
    expect(first.removed).not.toContain("m3");
    expect(readState().workspaces.m3!.removalBlocked).toBe(RemovalBlock.MergedUnsaved);
    const card = entries().find((e) => e.tab === "m3")!;
    expect(entryLines(card, 1, false, 80).at(-1)).toContain("merged · unsaved work");

    rmSync(join(wt, "scratch.txt"));
    const second = recordingDeps();
    expect(sweepMerged(second.deps).m3).toBe(Verdict.Remove);
    expect(readState().workspaces.m3!.removalBlocked).toBeUndefined();
  });

  test("a commit past the merged PR's head counts as unsaved work", () => {
    cacheMerged("m4", mergedWorkspace("m4"));
    sh(["git", "commit", "-q", "--allow-empty", "-m", "after merge"], join(root, "m4", "app"));
    expect(sweepMerged(recordingDeps().deps).m4).toBe(Verdict.MergedUnsaved);
  });

  test("a stash on the claimed branch counts as unsaved work, even with a busy agent", () => {
    cacheMerged("m8", mergedWorkspace("m8"));
    setAgent("m8", "idle");
    const wt = join(root, "m8", "app");
    writeFileSync(join(wt, "scratch.txt"), "x");
    sh(["git", "add", "scratch.txt"], wt);
    sh(["git", "stash", "push", "-m", "keep"], wt);
    const { deps, removed } = recordingDeps();
    expect(sweepMerged(deps).m8).toBe(Verdict.MergedUnsaved);
    expect(removed).not.toContain("m8");
  });

  test("skips a workspace with two claims, even when both PRs merged", () => {
    cacheMerged("m9", mergedWorkspace("m9"));
    withState((s) => {
      s.workspaces.m9!.repos.lib = { branch: "feat/m9-lib", pr: 2 };
    });
    const { deps, removed } = recordingDeps();
    expect(sweepMerged(deps).m9).toBeUndefined();
    expect(removed).not.toContain("m9");
  });

  test("skips a workspace with a claim that has no PR", () => {
    const head = mergedWorkspace("m6");
    cacheMerged("m6", head);
    withState((s) => {
      s.workspaces.m6!.repos.app = { branch: "feat/m6" };
    });
    const { deps, refreshed, removed } = recordingDeps();
    expect(sweepMerged(deps).m6).toBeUndefined();
    expect(refreshed).not.toContain("m6");
    expect(removed).not.toContain("m6");
  });

  test("a workspace re-bound onto a follow-up PR is kept while its cache still describes the merged one", () => {
    const head = mergedWorkspace("m7");
    cacheMerged("m7", head, Date.now());
    const file = join(root, ".overbridge", "top", "m7.json");
    writeFileSync(file, JSON.stringify({ links: [], merged: { app: head }, branches: { app: "feat/m7" }, at: Date.now() }));
    setAgent("m7", "idle");
    withState((s) => {
      s.workspaces.m7!.repos.app = { branch: "feat/m7-next", pr: 2, reboundFrom: { branch: "feat/m7", pr: 1 } };
    });
    const { deps, removed } = recordingDeps();
    expect(sweepMerged(deps).m7).toBe(Verdict.Keep);
    expect(removed).not.toContain("m7");
  });
});

describe("sweepMerged keeps live agents and unfinished stacks", () => {
  test.each(["busy", "bg", "waiting"] as const)("keeps a merged workspace whose %p agent has edited files this turn", (state) => {
    const ws = `busy-${state}`;
    cacheMerged(ws, mergedWorkspace(ws));
    // a busy record goes stale after 10 minutes (the agent died mid-turn), so it is written a minute ago; the others last a day
    setAgent(ws, state, state === "busy" ? 60_000 : 60 * 60_000);
    setTurn(ws, 3);
    const { deps, removed } = recordingDeps();
    expect(sweepMerged(deps)[ws]).toBe(Verdict.Keep);
    expect(removed).not.toContain(ws);
  });

  test.each(["busy", "bg", "waiting"] as const)("sweeps a merged workspace whose %p agent edited nothing this turn (watching, post-merge cleanup)", (state) => {
    const ws = `watch-${state}`;
    cacheMerged(ws, mergedWorkspace(ws));
    setAgent(ws, state, 60_000);
    setTurn(ws, 0);
    const { deps, removed } = recordingDeps();
    expect(sweepMerged(deps)[ws]).toBe(Verdict.Remove);
    expect(removed).toContain(ws);
  });

  test("sweeps a merged workspace whose finished turn made edits, once the agent is at rest", () => {
    cacheMerged("rest", mergedWorkspace("rest"));
    setAgent("rest", "done", 60_000);
    setTurn("rest", 5);
    const { deps, removed } = recordingDeps();
    expect(sweepMerged(deps).rest).toBe(Verdict.Remove);
    expect(removed).toContain("rest");
  });

  test("a merged first layer survives while the stack's next layer has no PR, and goes once every layer merged", () => {
    const head = mergedWorkspace("stk");
    const stackFile = join(barePath("app"), "gh-stack");
    const layer = (branch: string, pr?: number) => (pr === undefined ? { branch } : { branch, pullRequest: { number: pr } });

    const stack = (...layers: ReturnType<typeof layer>[]) =>
      writeFileSync(stackFile, JSON.stringify({ schemaVersion: 1, stacks: [{ trunk: { branch: "main" }, branches: layers }] }));

    const sweepWith = (state2: string) => {
      const recorded = recordingDeps(Date.now() + MERGE_SWEEP_MS);
      recorded.deps.refresh = (ws) => {
        refreshTop(ws, { exec: (cmd) => (cmd[1] === "pr" ? JSON.stringify({ url: `https://h/o/r/pull/${cmd[3]}`, title: "t", state: cmd[3] === "2" ? state2 : "MERGED", headRefOid: head, mergeable: "MERGEABLE", mergeStateStatus: "CLEAN", statusCheckRollup: [] }) : undefined) });
      };

      return recorded;
    };

    stack(layer("feat/stk", 1), layer("feat/stk-2"));
    const planned = sweepWith("MERGED");
    expect(sweepMerged(planned.deps).stk).toBe(Verdict.Keep);
    expect(planned.removed).not.toContain("stk");
    stack(layer("feat/stk", 1), layer("feat/stk-2", 2));
    const open = sweepWith("OPEN");
    expect(sweepMerged(open.deps).stk).toBe(Verdict.Keep);
    expect(open.removed).not.toContain("stk");
    const done = sweepWith("MERGED");
    expect(sweepMerged(done.deps).stk).toBe(Verdict.Remove);
    expect(done.removed).toContain("stk");
  });
});

describe("sweepMerged with a cleanup mark", () => {
  /** A task workspace with no PR whose agent marked it ready for cleanup at its current HEAD. */
  function markedWorkspace(ws: string) {
    createWorkspace(ws, ["app"]);
    const wt = join(root, ws, "app");
    sh(["git", "switch", "-q", "-c", `task/${ws}`], wt);
    withState((s) => {
      s.workspaces[ws]!.repos.app = { branch: `task/${ws}` };
      s.workspaces[ws]!.cleanup = { reason: "tickets filed", at: new Date().toISOString(), heads: { app: sh(["git", "rev-parse", "HEAD"], wt) } };
    });

    return wt;
  }

  test("removes a clean marked workspace with no PR", () => {
    markedWorkspace("k1");
    const { deps, removed, causes } = recordingDeps();
    expect(sweepMerged(deps).k1).toBe(Verdict.Remove);
    expect(removed).toContain("k1");
    expect(causes.k1).toBe("cleanup");
  });

  test("keeps a marked workspace that is admin, a review environment, in a removal backoff or holds a PR", () => {
    for (const ws of ["k4", "k5", "k6", "k7"]) markedWorkspace(ws);
    withState((s) => {
      s.workspaces.k4!.admin = { since: new Date().toISOString() };
      // SAFETY: only `review`'s presence is read by the sweep, not its fields
      s.workspaces.k5!.review = { repo: "app", pr: 1 } as never;
      s.workspaces.k6!.removeError = "boom";
      s.workspaces.k6!.removeErrorAt = new Date().toISOString();
      s.workspaces.k7!.repos.app!.pr = 9;
    });
    const { deps, removed } = recordingDeps();

    sweepMerged(deps);

    for (const ws of ["k4", "k5", "k6", "k7"]) expect(removed).not.toContain(ws);
  });

  test("keeps one with unsaved work, and one whose mark a later commit made stale", () => {
    writeFileSync(join(markedWorkspace("k2"), "scratch.txt"), "x");
    sh(["git", "commit", "-q", "--allow-empty", "-m", "later"], markedWorkspace("k3"));
    const { deps, removed } = recordingDeps();
    const verdicts = sweepMerged(deps);
    expect(verdicts.k2).toBe(Verdict.Keep);
    expect(verdicts.k3).toBe(Verdict.Keep);
    expect(removed).not.toContain("k2");
    expect(removed).not.toContain("k3");
  });
});

describe("sweepMerged while GraphQL is rate limited", () => {
  const isRest = (cmd: string[]) => cmd[1] === "api" && cmd[2]?.startsWith("repos/") === true;

  /** Deps whose refresh runs the real `refreshTop` with GraphQL failing and REST answering `rest`. */
  function graphQlDown(rest: (head: string) => string | undefined, head: string) {
    const recorded = recordingDeps(Date.now() + MERGE_SWEEP_MS);
    recorded.deps.refresh = (ws) => {
      refreshTop(ws, { exec: (cmd) => (isRest(cmd) ? rest(head) : undefined), paused: "GitHub rate limit reached" });
    };

    return recorded;
  }

  test("removes a workspace whose PR merged, read through REST", () => {
    const head = mergedWorkspace("r1");
    setAgent("r1", "idle");
    const { deps, removed } = graphQlDown((h) => JSON.stringify({ merged_at: "2026-11-01T00:00:00Z", head: h }), head);
    expect(sweepMerged(deps).r1).toBe(Verdict.Remove);
    expect(removed).toContain("r1");
  });

  test("keeps the workspace when the REST read fails", () => {
    const head = mergedWorkspace("r2");
    setAgent("r2", "idle");
    const { deps, removed } = graphQlDown(() => undefined, head);
    expect(sweepMerged(deps).r2).toBe(Verdict.Keep);
    expect(removed).not.toContain("r2");
  });
});

describe("rm of a squash-merged workspace", () => {
  test("removes it when HEAD is contained in the merged PR head", () => {
    cacheMerged("rm1", mergedWorkspace("rm1"));
    ob(["rm", "rm1"]);
    expect(existsSync(join(root, "rm1"))).toBe(false);
  });

  test("refuses it when a commit sits past the merged PR head", () => {
    const head = mergedWorkspace("rm2");
    cacheMerged("rm2", head);
    sh(["git", "commit", "-q", "--allow-empty", "-m", "late"], join(root, "rm2", "app"));
    expect(() => ob(["rm", "rm2"])).toThrow("unpushed or unmerged commits");
    expect(existsSync(join(root, "rm2"))).toBe(true);
  });
});

describe("claimSweep", () => {
  test("one sidebar takes each interval; the others skip until it passes", () => {
    const start = 4_000_000_000_000;
    expect(claimSweep(start)).toBe(true);
    expect(claimSweep(start + 1)).toBe(false);
    expect(claimSweep(start + MERGE_SWEEP_MS - 1)).toBe(false);
    expect(claimSweep(start + MERGE_SWEEP_MS)).toBe(true);
  });

  test("a stamp from a clock that ran ahead expires, so the sweep still runs", () => {
    const now = 1_800_000_000_000;
    withState((s) => {
      s.mergeSweepAt = now + 9 * 3_600_000;
    });
    expect(claimSweep(now)).toBe(true);
    expect(readState().mergeSweepAt).toBe(now);
    expect(claimSweep(now + 1)).toBe(false);
  });
});
