import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { queueDir, stopChecksFor, ticketName, type Ticket } from "../src/check-queue";
import { groupAlive } from "../src/proc";
import { handoffStamp, HandoffReason, renderHandoff } from "../src/handoff";
import { tmuxMux } from "../src/mux";
import { icebox, type IceboxDeps, prunable, thaw } from "../src/icebox";
import { THAW_PROMPT, thawFirstMessage } from "../src/handoff";
import { entries } from "../src/sidebar";
import { isJsonObject, parseJson } from "../src/json";
import { IceboxReason, isIceboxed, readState, ReviewStatus, withState } from "../src/state";
import { localReviewRows } from "../src/local-review";
import { shipAskFor } from "../src/guard";
import { rootConfigPath } from "../src/project-config";
import { FINISH_ASK_ONLY, FINISH_LOCAL_REVIEW, scaffold } from "../src/scaffold";
import { workspaceTabSpec } from "../src/layout";
import { showTab } from "../src/start";
import type { RunResult } from "../src/util";
import { mkdirSync } from "node:fs";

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

const ob = (args: string[]) => sh([process.execPath, CLI, ...args], tmp);
const ok = (stdout = ""): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });

/** Deps that record tmux calls and counts of what was stopped; `focused` is the tab tmux reports as current. */
interface Stopped {
  apps: string[];
  checks: string[];
}

function fakeDeps(listTabs: string, focused = "") {
  const calls: string[][] = [];
  const stopped: Stopped = { apps: [], checks: [] };

  const deps: IceboxDeps = {
    mux: tmuxMux(
      (cmd) => {
        calls.push(cmd);

        if (cmd[1] === "list-windows") return ok(listTabs);

        return cmd[1] === "display-message" && focused ? ok(`${focused}\n`) : ok();
      },
      { session: "s", env: { TMUX: "0" } },
    ),
    stopApps: async (ws) => void stopped.apps.push(ws),
    stopChecks: async (ws) => (stopped.checks.push(ws), 0),
  };

  return { deps, calls, stopped };
}

beforeAll(() => {
  tmp = realpathSync(mkdtempSync(join(tmpdir(), "overbridge-icebox-")));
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
  ob(["init"]);
  ob(["repo", "add", "app", join(tmp, "remote.git")]);
});

afterAll(() => {
  ENV_KEYS.forEach((k) => {
    if (saved[k] === undefined) delete process.env[k];
    else process.env[k] = saved[k];
  });
  rmSync(tmp, { recursive: true, force: true });
});

describe("renderHandoff", () => {
  test("names the reason, workspace and a State row per repo", () => {
    const text = renderHandoff({ ws: "w", reason: HandoffReason.Icebox, next: "thaw it", rows: [{ repo: "app", branch: "feat/x", head: "abc1234", pr: 7 }] });
    expect(text).toContain("Next: thaw it\nReason: icebox\nWorkspace: w");
    expect(text).toContain("| app | feat/x | abc1234 | none |");
    expect(text).toContain("PR #7");
  });
  test("stamps UTC time so file names sort", () => {
    expect(handoffStamp(new Date("2026-03-04T05:06:07Z"))).toBe("20260304-0506");
  });
});

describe("icebox and thaw", () => {
  test("refuses a workspace with uncommitted changes and changes nothing", async () => {
    ob(["new", "dirty", "-r", "app"]);
    writeFileSync(join(root, "dirty", "app", "scratch.txt"), "wip");
    const { deps, calls, stopped } = fakeDeps("");
    await expect(icebox("dirty", {}, deps)).rejects.toThrow("uncommitted");
    expect(isIceboxed(readState().workspaces.dirty)).toBe(false);
    expect(calls).toEqual([]);
    expect(stopped.apps).toEqual([]);
  });

  test("a check wait keeps unsaved work and queued checks, and refuses to prune", async () => {
    ob(["new", "waiting", "-r", "app"]);
    writeFileSync(join(root, "waiting", "app", "scratch.txt"), "wip");
    const { deps, stopped } = fakeDeps("");
    await expect(icebox("waiting", { reason: IceboxReason.CheckWait, prune: true }, deps)).rejects.toThrow("keeps its worktrees");
    await icebox("waiting", { reason: IceboxReason.CheckWait }, deps);
    const w = readState().workspaces.waiting;
    expect(w?.iceboxed?.reason).toBe(IceboxReason.CheckWait);
    expect(stopped.apps).toEqual(["waiting"]);
    expect(stopped.checks).toEqual([]);
    expect(readFileSync(join(root, "waiting", "app", "scratch.txt"), "utf8")).toBe("wip");
  });

  test("refuses an orchestration tab", async () => {
    await expect(icebox("@work", {}, fakeDeps("").deps)).rejects.toThrow("orchestration");
    await expect(icebox("@root", {}, fakeDeps("").deps)).rejects.toThrow("orchestration");
  });

  test("pauses a clean workspace: stops work, writes a handoff, keeps claims, closes the tab", async () => {
    ob(["new", "calm", "-r", "app"]);
    const before = readState().workspaces.calm!.repos;
    const { deps, calls, stopped } = fakeDeps("@5|||calm");
    const handoff = await icebox("calm", {}, deps);
    expect(stopped).toEqual({ apps: ["calm"], checks: ["calm"] });
    expect(existsSync(handoff)).toBe(true);
    expect(readFileSync(handoff, "utf8")).toContain("Reason: icebox");
    const w = readState().workspaces.calm!;
    expect(w.iceboxed?.handoff).toBe(handoff);
    expect(w.iceboxed?.reason).toBe("frozen");
    expect(w.repos).toEqual(before);
    expect(calls.some((c) => c[1] === "kill-window" && c[3] === "@5")).toBe(true);
    await expect(icebox("calm", {}, fakeDeps("").deps)).rejects.toThrow("already iceboxed");
  });

  test("an iceboxed workspace has no sidebar card and shows in status --json", () => {
    expect(entries([]).map((e) => e.tab)).not.toContain("calm");
    const parsed = parseJson(ob(["status", "--all", "--json"]));
    const rows = Array.isArray(parsed) ? parsed.filter(isJsonObject) : [];
    expect(rows.find((r) => r.ws === "calm")?.iceboxed).toBe(true);
    expect(rows.find((r) => r.ws === "dirty")?.iceboxed).toBe(false);
  });

  test("the generated layout skips an iceboxed workspace", () => {
    expect(ob(["layout"])).not.toContain('tab name="calm"');
  });

  test("thaw clears the mark and opens the tab with the handoff prompt", () => {
    const opened: [string, string][] = [];
    thaw("calm", {}, { open: (ws, prompt) => void opened.push([ws, prompt]) });
    expect(isIceboxed(readState().workspaces.calm)).toBe(false);
    expect(opened).toEqual([["calm", THAW_PROMPT]]);
    expect(() => thaw("calm", {}, { open: () => {} })).toThrow("not iceboxed");
  });

  test("thaw with a prompt asks the agent to read the handoff, then carry out the prompt", () => {
    withState((st) => {
      st.workspaces.calm!.iceboxed = { since: new Date().toISOString() };
    });
    const opened: [string, string][] = [];
    thaw("calm", { prompt: "/pickup #3653" }, { open: (ws, prompt) => void opened.push([ws, prompt]) });
    expect(opened).toEqual([["calm", "/read-handoff --then /pickup #3653"]]);
    expect(isIceboxed(readState().workspaces.calm)).toBe(false);
  });

  test("thawFirstMessage is the bare handoff prompt without a request", () => {
    expect(thawFirstMessage()).toBe(THAW_PROMPT);
    expect(thawFirstMessage("")).toBe(THAW_PROMPT);
  });

  test("a thawed tab continues the conversation and reads the handoff", () => {
    expect(workspaceTabSpec("calm", ["ob"], { resume: true, prompt: THAW_PROMPT }).main.command).toEqual(["ob", "claude", "calm", "--", "--continue", "--", "/read-handoff"]);
  });
});

describe("opt-in reclaim", () => {
  /** A workspace with a committed `keep/tracked.txt`, an ignored `node_modules` and an `overbridge.yml` listing both. */
  function seeded(ws: string, branch: string): string {
    ob(["new", ws, "-r", "app"]);
    ob(["checkout", "app", branch, "--ws", ws]);
    const wt = join(root, ws, "app");
    mkdirSync(join(wt, "keep"), { recursive: true });
    writeFileSync(join(wt, "keep", "tracked.txt"), "t");
    writeFileSync(join(wt, ".gitignore"), "node_modules/\n*.env\n");
    writeFileSync(join(wt, "overbridge.yml"), "version: 1\nicebox:\n  prune: [node_modules, keep, missing]\n");
    sh(["git", "add", "-A"], wt);
    sh(["git", "commit", "-q", "-m", "seed"], wt);
    sh(["git", "push", "-q", "origin", branch], wt);
    mkdirSync(join(wt, "node_modules", "dep"), { recursive: true });
    writeFileSync(join(wt, "node_modules", "dep", "i.js"), "x");

    return wt;
  }

  test("prune is off unless the flag is passed", async () => {
    const wt = seeded("lazy", "feat/lazy");
    await icebox("lazy", {}, fakeDeps("").deps);
    expect(existsSync(join(wt, "node_modules"))).toBe(true);
    expect(existsSync(join(root, "lazy", "app"))).toBe(true);
    expect(readState().workspaces.lazy!.iceboxed?.dropped).toBeUndefined();
  });

  test("--prune deletes configured untracked paths and keeps tracked files", async () => {
    const wt = seeded("tidy", "feat/tidy");
    await icebox("tidy", { prune: true }, fakeDeps("").deps);
    expect(existsSync(join(wt, "node_modules"))).toBe(false);
    expect(readFileSync(join(wt, "keep", "tracked.txt"), "utf8")).toBe("t");
  });

  test("prunable refuses tracked paths and symlinks out of the repo", () => {
    const wt = join(root, "tidy", "app");
    expect(prunable(wt, "keep")).toEqual({ ok: false, why: "not ignored by git" });
    expect(prunable(wt, "missing")).toEqual({ ok: false, why: "not there" });
    mkdirSync(join(tmp, "sub"), { recursive: true });
    symlinkSync(tmp, join(wt, "out"));
    expect(prunable(wt, "out/sub")).toEqual({ ok: false, why: "outside the repo" });
  });

  test("--drop-worktree removes the worktree, keeps the claim and branch, and thaw recreates it", async () => {
    const wt = seeded("drop", "feat/drop");
    rmSync(join(wt, "node_modules"), { recursive: true });
    await icebox("drop", { dropWorktree: true }, fakeDeps("").deps);
    expect(existsSync(wt)).toBe(false);
    const w = readState().workspaces.drop!;
    expect(w.iceboxed?.dropped).toEqual([{ repo: "app", branch: "feat/drop" }]);
    expect(w.repos.app?.branch).toBe("feat/drop");
    const opened: string[] = [];
    thaw("drop", {}, { open: (ws) => void opened.push(ws) });
    expect(sh(["git", "branch", "--show-current"], wt)).toBe("feat/drop");
    expect(readFileSync(join(wt, "keep", "tracked.txt"), "utf8")).toBe("t");
    expect(isIceboxed(readState().workspaces.drop)).toBe(false);
    expect(opened).toEqual(["drop"]);
  });

  test("--drop-worktree refuses unpushed work and removes nothing", async () => {
    const wt = seeded("risky", "feat/risky");
    rmSync(join(wt, "node_modules"), { recursive: true });
    sh(["git", "commit", "-q", "--allow-empty", "-m", "local only"], wt);
    await expect(icebox("risky", { dropWorktree: true }, fakeDeps("").deps)).rejects.toThrow("unpushed");
    expect(existsSync(wt)).toBe(true);
    expect(isIceboxed(readState().workspaces.risky)).toBe(false);
  });

  test("a local review icebox keeps unpushed commits but still refuses uncommitted changes", async () => {
    const wt = seeded("review", "feat/review");
    sh(["git", "commit", "-q", "--allow-empty", "-m", "local only"], wt);
    expect(() => ob(["local-review", "ready", "--ws", "review"])).toThrow("--summary");
    expect(() => ob(["local-review", "ready", "--summary", "two\nlines", "--ws", "review"])).toThrow("one line");
    ob(["local-review", "ready", "--summary", "adds the thing", "--ws", "review"]);
    expect(readState().workspaces.review?.localReview?.summary).toBe("adds the thing");
    writeFileSync(join(wt, "wip.txt"), "x");
    await expect(icebox("review", { reason: IceboxReason.LocalReview }, fakeDeps("").deps)).rejects.toThrow("uncommitted changes in app; commit first");
    rmSync(join(wt, "wip.txt"));
    await icebox("review", { reason: IceboxReason.LocalReview }, fakeDeps("").deps);
    expect(localReviewRows(readState()).map((r) => [r.ws, r.summary])).toEqual([["review", "adds the thing"]]);
  });

  test("the guard asks about shipping only until the work is marked, and again after a new commit", () => {
    const wt = seeded("asker", "feat/asker");
    sh(["git", "commit", "-q", "--allow-empty", "-m", "work"], wt);
    expect(shipAskFor("asker")).toBe(true);
    writeFileSync(join(wt, "wip.txt"), "x");
    expect(() => ob(["local-review", "ready", "--summary", "s", "--ws", "asker"])).toThrow("uncommitted changes in app");
    rmSync(join(wt, "wip.txt"));
    ob(["local-review", "ready", "--summary", "s", "--ws", "asker"]);
    expect(shipAskFor("asker")).toBe(false);
    sh(["git", "commit", "-q", "--allow-empty", "-m", "more"], wt);
    expect(shipAskFor("asker")).toBe(true);
  });

  test("checking out another branch clears the mark", () => {
    const wt = seeded("switcher", "feat/switcher");
    sh(["git", "commit", "-q", "--allow-empty", "-m", "work"], wt);
    ob(["local-review", "ready", "--summary", "s", "--ws", "switcher"]);
    expect(readState().workspaces.switcher?.localReview).toBeDefined();
    ob(["checkout", "app", "feat/switcher-2", "--ws", "switcher"]);
    expect(readState().workspaces.switcher?.localReview).toBeUndefined();
  });

  test("a workspace with a PR, an admin workspace or a review environment is never asked to mark local review", () => {
    const wt = seeded("withpr", "feat/withpr");
    sh(["git", "commit", "-q", "--allow-empty", "-m", "work"], wt);
    expect(shipAskFor("withpr")).toBe(true);
    withState((s) => {
      s.workspaces.withpr!.repos.app!.pr = 7;
    });
    expect(shipAskFor("withpr")).toBe(false);
    expect(() => ob(["local-review", "ready", "--summary", "s", "--ws", "withpr"])).toThrow("already has a PR");
    expect(readState().workspaces.withpr?.localReview).toBeUndefined();
    withState((s) => {
      delete s.workspaces.withpr!.repos.app!.pr;
      s.workspaces.withpr!.admin = { since: "2026-12-01T00:00:00Z" };
    });
    expect(shipAskFor("withpr")).toBe(false);
    withState((s) => {
      delete s.workspaces.withpr!.admin;
      s.workspaces.withpr!.review = { slug: "o/r", pr: 1, status: ReviewStatus.Ready, since: "2026-12-01T00:00:00Z" };
    });
    expect(shipAskFor("withpr")).toBe(false);
  });

  test("the workspace brief tells the agent to mark finished work, or to ask as before when local review is off", () => {
    const brief = () => readFileSync(join(root, "switcher", "CLAUDE.md"), "utf8");
    scaffold("switcher");
    expect(brief()).toContain(FINISH_LOCAL_REVIEW);
    const config = rootConfigPath();
    const saved = existsSync(config) ? readFileSync(config, "utf8") : undefined;
    writeFileSync(config, `${saved ?? "version: 1\n"}watch:\n  local-review: false\n`);

    try {
      scaffold("switcher");
      expect(brief()).toContain(FINISH_ASK_ONLY);
      expect(brief()).not.toContain("local_review_ready");
    } finally {
      if (saved === undefined) rmSync(config);
      else writeFileSync(config, saved);
      scaffold("switcher");
    }
  });

  test("local-review clear drops the mark and turns a local review icebox into a plain one", () => {
    ob(["local-review", "clear", "--ws", "review"]);
    const w = readState().workspaces.review!;
    expect(w.localReview).toBeUndefined();
    expect(w.iceboxed?.reason).toBe(IceboxReason.Frozen);
    expect(localReviewRows(readState())).toEqual([]);
  });

  test("--drop-worktree refuses ignored files that --prune does not cover, and removes nothing", async () => {
    const wt = seeded("secret", "feat/secret");
    writeFileSync(join(wt, "local.env"), "TOKEN=1");
    await expect(icebox("secret", { dropWorktree: true }, fakeDeps("").deps)).rejects.toThrow("ignored files");
    await expect(icebox("secret", { prune: true, dropWorktree: true }, fakeDeps("").deps)).rejects.toThrow("local.env");
    expect(existsSync(join(wt, "local.env"))).toBe(true);
    expect(existsSync(join(wt, "node_modules"))).toBe(true);
    expect(isIceboxed(readState().workspaces.secret)).toBe(false);
  });

  test("--prune with --drop-worktree prunes the covered artifacts, then drops", async () => {
    const wt = seeded("both", "feat/both");
    await icebox("both", { prune: true, dropWorktree: true }, fakeDeps("").deps);
    expect(existsSync(wt)).toBe(false);
    expect(readState().workspaces.both!.iceboxed?.dropped).toEqual([{ repo: "app", branch: "feat/both" }]);
  });

  test("a bad icebox config refuses before anything is stopped or deleted", async () => {
    ob(["new", "badcfg", "-r", "app"]);
    ob(["checkout", "app", "feat/badcfg", "--ws", "badcfg"]);
    const wt = join(root, "badcfg", "app");
    writeFileSync(join(wt, "overbridge.yml"), 'version: 1\nicebox:\n  prune: ["../x"]\n');
    sh(["git", "add", "-A"], wt);
    sh(["git", "commit", "-q", "-m", "bad"], wt);
    sh(["git", "push", "-q", "origin", "feat/badcfg"], wt);
    const { deps, stopped } = fakeDeps("");
    await expect(icebox("badcfg", { prune: true }, deps)).rejects.toThrow("icebox.prune");
    expect(stopped).toEqual({ apps: [], checks: [] });
    expect(isIceboxed(readState().workspaces.badcfg)).toBe(false);
  });

  test("thaw undoes the worktrees it made when a later repo fails, and stays iceboxed", async () => {
    ob(["repo", "add", "lib", join(tmp, "remote.git")]);
    ob(["new", "duo", "-r", "app", "-r", "lib"]);

    for (const [repo, branch] of [["app", "feat/duo-a"], ["lib", "feat/duo-b"]] as const) {
      ob(["checkout", repo, branch, "--ws", "duo"]);
      sh(["git", "commit", "-q", "--allow-empty", "-m", branch], join(root, "duo", repo));
      sh(["git", "push", "-q", "origin", branch], join(root, "duo", repo));
    }

    await icebox("duo", { dropWorktree: true }, fakeDeps("").deps);
    expect(readState().workspaces.duo!.iceboxed?.dropped).toEqual([
      { repo: "app", branch: "feat/duo-a" },
      { repo: "lib", branch: "feat/duo-b" },
    ]);
    // hold lib's branch in another worktree so checking it out fails after app's worktree was made
    const bare = join(root, ".bare", "lib.git");
    const holder = join(tmp, "holder");
    sh(["git", "-C", bare, "worktree", "add", "--quiet", holder, "feat/duo-b"], tmp);
    expect(() => thaw("duo", {}, { open: () => {} })).toThrow("cannot thaw");
    expect(existsSync(join(root, "duo", "app"))).toBe(false);
    expect(isIceboxed(readState().workspaces.duo)).toBe(true);
    sh(["git", "-C", bare, "worktree", "remove", "--force", holder], tmp);
    thaw("duo", {}, { open: () => {} });
    expect(sh(["git", "branch", "--show-current"], join(root, "duo", "app"))).toBe("feat/duo-a");
    expect(sh(["git", "branch", "--show-current"], join(root, "duo", "lib"))).toBe("feat/duo-b");
  });

  test("the CLI flags reach icebox: --prune deletes only the artifacts and keeps the worktree", () => {
    const wt = seeded("viacli", "feat/viacli");
    ob(["icebox", "viacli", "--prune"]);
    expect(existsSync(join(wt, "node_modules"))).toBe(false);
    expect(existsSync(wt)).toBe(true);
    expect(readState().workspaces.viacli!.iceboxed?.dropped).toBeUndefined();
  });

  test("thaw refuses, staying iceboxed, when a dropped worktree's folder is taken", async () => {
    const wt = seeded("taken", "feat/taken");
    rmSync(join(wt, "node_modules"), { recursive: true });
    await icebox("taken", { dropWorktree: true }, fakeDeps("").deps);
    mkdirSync(wt, { recursive: true });
    expect(() => thaw("taken", {}, { open: () => {} })).toThrow("already exists");
    expect(isIceboxed(readState().workspaces.taken)).toBe(true);
  });
});

describe("asking for an iceboxed workspace's tab", () => {
  test("thaws it instead of opening a tab beside the mark", () => {
    withState((st) => {
      st.workspaces.calm!.iceboxed = { since: new Date().toISOString() };
    });
    showTab("calm");
    expect(isIceboxed(readState().workspaces.calm)).toBe(false);
  });

  test("passes the caller's prompt on to the thawed agent", () => {
    withState((st) => {
      st.workspaces.calm!.iceboxed = { since: new Date().toISOString() };
    });
    const { deps, calls } = fakeDeps("");
    showTab("calm", { prompt: "/pickup #3653", defaultPrompt: "/loop-item 1" }, deps.mux);
    expect(isIceboxed(readState().workspaces.calm)).toBe(false);
    const layout = (calls.find((c) => c[1] === "new-window") ?? []).join(" ");
    expect(layout).toContain(thawFirstMessage("/pickup #3653"));
    expect(layout).not.toContain("/loop-item 1");
  });
});

describe("stopChecksFor", () => {
  test("kills the running command's group and drops only that workspace's tickets", async () => {
    const dir = join(tmp, "queue");
    mkdirSync(dir, { recursive: true });
    // SAFETY: Bun honours `detached` when spawning, but its SpawnOptions typing does not list it.
    const child = Bun.spawn(["sleep", "60"], { detached: true } as never);
    const ticket = (ws: string, extra: Partial<Ticket> = {}): Ticket => ({ pid: 999_999, ws, repo: "app", command: "x", queuedAtMs: Date.now(), ...extra });
    const mine = ticket("calm", { runPid: child.pid });
    const other = ticket("other", { queuedAtMs: Date.now() + 1 });
    writeFileSync(join(dir, ticketName(mine)), JSON.stringify(mine));
    writeFileSync(join(dir, ticketName(other)), JSON.stringify(other));
    expect(await stopChecksFor("calm", dir)).toBe(1);
    expect(groupAlive(child.pid)).toBe(false);
    await child.exited;
    expect(existsSync(join(dir, ticketName(mine)))).toBe(false);
    expect(existsSync(join(dir, ticketName(other)))).toBe(true);
    expect(queueDir()).toContain("check-queue");
  });
});
